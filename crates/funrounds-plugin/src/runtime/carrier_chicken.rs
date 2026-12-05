// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{
    EngineAction, Runtime,
    leases::{Lease, Resource},
    map_geometry::{GROUND_MASK, trace},
};
use crate::{
    bombs,
    chicken_entities::C4_BACK_OFFSET,
    fault::{Fault, Mechanism},
    game::LivePlayer,
    imomoe_native_base, s2sdk,
};
use funrounds_core::{CarrierDeathOutcome, CarrierDeathPolicy, Phase, PlayerTask};
use plugify::Vec3;

#[derive(Clone, Copy)]
struct Carrier {
    task: PlayerTask,
    bomb: i32,
    planted_origin: Vec3,
    policy: CarrierDeathPolicy,
    stage: Stage,
}

#[derive(Clone, Copy)]
enum Stage {
    Offered { held: bool },
    Active,
    Died(CarrierDeathOutcome, Vec3),
    Retiring { origin: Vec3, tick: i32 },
    Spent,
}

#[derive(Default)]
pub(super) struct CarrierChicken(Option<Carrier>);

enum Action {
    Activate(Carrier, LivePlayer, f32),
    Follow(Carrier, LivePlayer),
    Release(Carrier),
    Drop(Carrier, Vec3, bool),
    Retire(Carrier, Vec3),
    Blast(Carrier, Vec3),
}

fn runtime<T>(work: impl FnOnce(&mut Runtime) -> T) -> Option<T> {
    let mut guard = crate::RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
    guard.as_mut().map(work)
}

fn live(r: &Runtime, c: Carrier) -> Option<LivePlayer> {
    let player = LivePlayer::resolve(c.task.player.slot)?;
    (s2sdk::GetClientTeam(player.slot) as i32 == 2 && r.players.validates(c.task, r.controller.generation(), player.pawn_handle as u32))
        .then_some(player)
}

impl Runtime {
    pub(super) fn record_carrier_chicken_death(&mut self, slot: i32) {
        let Some(c) = self.carrier_chicken.0.as_mut() else { return };
        if !matches!(c.stage, Stage::Active)
            || c.task.player.slot != slot
            || self.controller.generation() != c.task.round
            || self.players.identity(slot) != Some(c.task.player)
            || bombs::carrier_fuse(c.bomb).is_none()
        {
            return;
        }
        let pawn = c.task.player.pawn_handle as i32;
        if !s2sdk::IsValidEntHandle(pawn) {
            return;
        }
        c.stage = Stage::Died(c.policy.sample(&mut self.rng), s2sdk::GetEntityAbsOrigin(pawn));
    }

    fn next_carrier_chicken(&mut self) -> Option<Action> {
        let round = self.controller.generation();
        let policy = self.controller.current_mode()?.bomb.as_ref()?.carrier_chicken?.on_carrier_death;
        if self.carrier_chicken.0.is_some_and(|c| c.task.round != round) {
            self.carrier_chicken.0 = None;
        }
        if let Some(c) = self.carrier_chicken.0.as_mut()
            && let Stage::Retiring { origin, tick } = c.stage
        {
            if !s2sdk::IsValidEntHandle(c.bomb) {
                c.stage = Stage::Spent;
                return Some(Action::Blast(*c, origin));
            }
            if s2sdk::GetGameTickCount() > tick + 1 {
                c.stage = Stage::Spent;
                let carrier = *c;
                self.handle_fault(fault(carrier, "native bomb removal did not complete"));
            }
            return None;
        }
        let caps = self.controller.capabilities();
        let current = (self.controller.enabled()
            && self.controller.phase() == Phase::Running
            && caps.bomb_timing
            && caps.chicken_pose
            && caps.recipe_inspect
            && caps.target_attack_hold)
            .then(|| self.bombs.player_carrier_bomb(round))
            .flatten();
        if let Some(c) = self.carrier_chicken.0
            && current != Some((c.bomb, c.task))
        {
            self.carrier_chicken.0 = None;
            return matches!(c.stage, Stage::Active).then_some(Action::Release(c));
        }
        let (bomb, task) = current?;
        let deadline = bombs::carrier_fuse(bomb)?;
        let c = match self.carrier_chicken.0 {
            Some(c) => c,
            None => {
                let pawn = LivePlayer::resolve(task.player.slot)?;
                let state = imomoe_native_base::GetLookAtWeaponButtonState(pawn.pawn_handle);
                if !matches!(state, 0 | 1) {
                    return None;
                }
                self.carrier_chicken.0 = Some(Carrier {
                    task,
                    bomb,
                    policy,
                    planted_origin: s2sdk::GetEntityAbsOrigin(bomb),
                    stage: Stage::Offered { held: state == 1 },
                });
                return None;
            }
        };
        match c.stage {
            Stage::Offered { held } => {
                let player = live(self, c)?;
                let button = imomoe_native_base::GetLookAtWeaponButtonState(player.pawn_handle);
                if !matches!(button, 0 | 1) {
                    return None;
                }
                self.carrier_chicken.0.as_mut()?.stage = Stage::Offered { held: button == 1 };
                (button == 1 && !held && !bombs::carrier_being_defused(bomb)).then_some(Action::Activate(c, player, deadline))
            }
            Stage::Active => match live(self, c) {
                Some(player) => Some(Action::Follow(c, player)),
                None => {
                    self.carrier_chicken.0.as_mut()?.stage = Stage::Spent;
                    Some(Action::Drop(c, s2sdk::GetEntityAbsOrigin(bomb), false))
                }
            },
            Stage::Died(outcome, origin) => {
                self.carrier_chicken.0.as_mut()?.stage = Stage::Spent;
                Some(match outcome {
                    CarrierDeathOutcome::Blast => Action::Retire(c, origin),
                    CarrierDeathOutcome::DropInstantDefuse => Action::Drop(c, origin, true),
                })
            }
            Stage::Retiring { .. } | Stage::Spent => None,
        }
    }
}

fn fault(c: Carrier, detail: impl Into<String>) -> Fault {
    Fault::operation_for_slot("carrier_chicken", c.task.player.slot, detail).context(format!("pawn={} bomb={}", c.task.player.pawn_handle, c.bomb))
}

fn with_effect(
    c: Carrier,
    player: LivePlayer,
    apply: impl FnOnce(&mut crate::effects::Effect, &funrounds_core::Mode) -> Result<(), Fault>,
) -> Result<(), Fault> {
    let action = EngineAction::Presentation(c.task, player);
    let prepared = runtime(|r| r.take_equipment_effect(&action))
        .transpose()
        .map_err(|error| error.into_fault(c.task.player))?
        .flatten()
        .ok_or_else(|| fault(c, "player effect unavailable"))?;
    let super::PreparedEquipmentEffect {
        map_epoch, mut effect, mode, ..
    } = prepared;
    let result = apply(&mut effect, &mode);
    let _ = runtime(|r| r.finish_equipment_effect(map_epoch, &action, effect, Ok(Ok(()))));
    result
}

fn activate(c: Carrier, player: LivePlayer, deadline: f32) -> Result<(), Fault> {
    with_effect(c, player, |effect, mode| {
        if !effect.can_become_timed_chicken(mode) {
            return Err(fault(c, "player presentation already owned"));
        }
        let fire = Lease {
            task: c.task,
            resource: Resource::FireGate,
            owner: Mechanism::ChickenPose,
        };
        if !effect.claim_recipe_resource(fire) {
            return Err(fault(c, "cannot reserve carrier fire gate"));
        }
        let current = || runtime(|r| live(r, c) == Some(player)).unwrap_or(false);
        let result = (|| {
            if !effect.request_timed_chicken(deadline) {
                return Err(fault(c, "chicken presentation already requested"));
            }
            effect.update_presentation(mode, current)?;
            if !effect.is_chicken() {
                return Err(fault(c, "chicken presentation was not applied"));
            }
            effect.grant_attack_hold(deadline, mode.no_scope);
            follow(c, player)
        })();
        if result.is_err() {
            effect.cancel_timed_chicken();
            let restore = effect.update_presentation(mode, current);
            effect.release_recipe_attack();
            effect.release_recipe_resource(fire);
            restore?;
        }
        result
    })?;
    runtime(|r| {
        if let Some(current) = r.carrier_chicken.0.as_mut()
            && current.bomb == c.bomb
            && current.task == c.task
        {
            current.stage = Stage::Active;
        }
        if r.diagnostics() {
            crate::logging::emit!(
                Debug,
                "chicken",
                "carrier_chicken activated slot={} pawn={} bomb={} deadline={deadline}",
                player.slot,
                player.pawn_handle,
                c.bomb
            );
        }
    });
    Ok(())
}

fn follow(c: Carrier, player: LivePlayer) -> Result<(), Fault> {
    let origin = s2sdk::GetEntityAbsOrigin(player.pawn_handle);
    let angles = Vec3 {
        y: s2sdk::GetClientEyeAngles(player.slot).y,
        ..Vec3::default()
    };
    let position = Vec3 {
        x: origin.x + C4_BACK_OFFSET.x,
        y: origin.y + C4_BACK_OFFSET.y,
        z: origin.z + C4_BACK_OFFSET.z,
    };
    if s2sdk::GetEntityAbsOrigin(c.bomb) != position || s2sdk::GetEntityAngRotation(c.bomb) != angles {
        bombs::sync_carry_origin(c.bomb, position, angles).map_err(|detail| fault(c, detail))?;
    }
    Ok(())
}

fn drop_at(c: Carrier, origin: Vec3, instant: bool) -> Result<(), Fault> {
    let top = Vec3 {
        z: origin.z + 16.0,
        ..origin
    };
    let bottom = Vec3 {
        z: origin.z - 256.0,
        ..origin
    };
    let floor = match trace(top, bottom, GROUND_MASK, c.task.player.pawn_handle as i32).map_err(|detail| fault(c, detail))? {
        (Some(ground), false) => ground,
        _ => c.planted_origin,
    };
    bombs::sync_carry_origin(c.bomb, floor, Vec3::default()).map_err(|detail| fault(c, detail))?;
    runtime(|r| {
        if instant && r.bombs.player_carrier_bomb(c.task.round) == Some((c.bomb, c.task)) {
            r.bombs.arm_carrier_drop(c.task.round, c.bomb);
        }
        if r.diagnostics() {
            crate::logging::emit!(
                Debug,
                "chicken",
                "carrier_chicken dropped bomb={} instant={instant} origin={},{},{}",
                c.bomb,
                floor.x,
                floor.y,
                floor.z
            );
        }
    });
    Ok(())
}

fn retire(c: Carrier, origin: Vec3) -> Result<(), Fault> {
    // Drop any plugin timing lease before native entity teardown.
    runtime(|r| r.bombs.abort_defuse()).transpose().map_err(|detail| fault(c, detail))?;
    if let Some(deadline) = bombs::carrier_fuse(c.bomb) {
        runtime(|r| {
            if let Some(current) = r.carrier_chicken.0.as_mut()
                && current.bomb == c.bomb
                && current.task == c.task
            {
                current.stage = Stage::Retiring {
                    origin,
                    tick: s2sdk::GetGameTickCount(),
                };
            }
        });
        s2sdk::RemoveEntity(c.bomb);
        crate::logging::emit!(Debug, "chicken", "carrier_chicken retiring bomb={} deadline={deadline}", c.bomb);
    }
    Ok(())
}

fn execute(action: Action) -> Result<(), Fault> {
    match action {
        Action::Activate(c, player, deadline) => activate(c, player, deadline),
        Action::Follow(c, player) => follow(c, player),
        Action::Release(c) => {
            if let Some(player) = runtime(|r| live(r, c)).flatten() {
                with_effect(c, player, |effect, mode| {
                    effect.cancel_timed_chicken();
                    let presentation = effect.update_presentation(mode, || runtime(|r| live(r, c) == Some(player)).unwrap_or(false));
                    effect.release_recipe_attack();
                    presentation
                })?;
            }
            Ok(())
        }
        Action::Drop(c, at, instant) => drop_at(c, at, instant),
        Action::Retire(c, at) => retire(c, at),
        Action::Blast(c, at) => {
            bombs::carrier_death_blast(at).map_err(|detail| fault(c, detail))?;
            crate::logging::emit!(
                Debug,
                "chicken",
                "carrier_chicken death blast bomb={} origin={},{},{}",
                c.bomb,
                at.x,
                at.y,
                at.z
            );
            Ok(())
        }
    }
}

pub(crate) fn update() {
    if let Some(action) = runtime(Runtime::next_carrier_chicken).flatten()
        && let Err(error) = execute(action)
    {
        runtime(|r| r.handle_fault(error));
    }
}
