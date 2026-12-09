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
use funrounds_core::{CarrierDeathOutcome, Phase, PlayerTask, RoundGeneration, v2::world::CarrierChickenSettingsV2};
use plugify::Vec3;
use std::collections::HashSet;

#[derive(Clone, Copy)]
struct Carrier {
    task: PlayerTask,
    bomb: i32,
    planted_origin: Vec3,
    settings: CarrierChickenSettingsV2,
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
pub(super) struct CarrierChicken {
    current: Option<Carrier>,
    round: Option<RoundGeneration>,
    spent_bombs: HashSet<i32>,
}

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
    pub(super) fn arm_instant_carrier_drop(&mut self, round: RoundGeneration, bomb: i32) {
        let result = self.bombs.arm_carrier_drop(round, bomb);
        crate::quick_defuse_hud::close_bomb(bomb);
        for slot in self.bombs.take_closed_plant_slots() {
            crate::quick_defuse_hud::close_plant_for_slot(slot);
        }
        if let Err(error) = result {
            self.handle_fault(error);
        }
    }

    pub(super) fn record_carrier_chicken_death(&mut self, slot: i32) {
        let Some(c) = self.carrier_chicken.current.as_mut() else { return };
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
        c.stage = Stage::Died(c.settings.on_carrier_death.sample(&mut self.rng), s2sdk::GetEntityAbsOrigin(pawn));
    }

    fn next_carrier_chicken(&mut self) -> Option<Action> {
        let round = self.controller.generation();
        if self.carrier_chicken.round != Some(round) {
            self.carrier_chicken = CarrierChicken {
                round: Some(round),
                ..CarrierChicken::default()
            };
        }
        if let Some(c) = self.carrier_chicken.current.filter(|c| matches!(c.stage, Stage::Spent)) {
            self.carrier_chicken.spent_bombs.insert(c.bomb);
            self.carrier_chicken.current = None;
        }
        let settings = self.controller.current_mode()?.world.bomb.as_ref()?.carrier_chicken?;
        if let Some(c) = self.carrier_chicken.current.as_mut()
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
            .then(|| {
                self.bombs
                    .player_carrier_bomb(round, self.carrier_chicken.current.map(|c| c.bomb), &self.carrier_chicken.spent_bombs)
            })
            .flatten();
        if let Some(c) = self.carrier_chicken.current
            && current != Some((c.bomb, c.task))
        {
            self.carrier_chicken.current = None;
            return matches!(c.stage, Stage::Active).then_some(Action::Release(c));
        }
        let (bomb, task) = current?;
        let deadline = bombs::carrier_fuse(bomb)?;
        let c = match self.carrier_chicken.current {
            Some(c) => c,
            None => {
                let pawn = LivePlayer::resolve(task.player.slot)?;
                let state = imomoe_native_base::GetLookAtWeaponButtonState(pawn.pawn_handle);
                if !matches!(state, 0 | 1) {
                    return None;
                }
                self.carrier_chicken.current = Some(Carrier {
                    task,
                    bomb,
                    settings,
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
                self.carrier_chicken.current.as_mut()?.stage = Stage::Offered { held: button == 1 };
                (button == 1 && !held && !bombs::carrier_being_defused(bomb)).then_some(Action::Activate(c, player, deadline))
            }
            Stage::Active => match live(self, c) {
                Some(player) => Some(Action::Follow(c, player)),
                None => {
                    self.carrier_chicken.current.as_mut()?.stage = Stage::Spent;
                    Some(Action::Drop(c, s2sdk::GetEntityAbsOrigin(bomb), false))
                }
            },
            Stage::Died(outcome, origin) => {
                self.carrier_chicken.current.as_mut()?.stage = Stage::Spent;
                Some(match outcome {
                    CarrierDeathOutcome::Blast => Action::Retire(c, origin),
                    CarrierDeathOutcome::DropInstantDefuse => Action::Drop(c, origin, true),
                })
            }
            Stage::Retiring { .. } | Stage::Spent => None,
        }
    }
}

#[cfg(test)]
impl Runtime {
    pub(super) fn assert_carrier_handoff_after_instant_drop(&mut self, first: (i32, i32), second: (i32, i32)) {
        assert!(self.next_carrier_chicken().is_none());
        let carrier = self.carrier_chicken.current.as_mut().expect("first offer");
        assert_eq!((carrier.bomb, carrier.task.player.slot), first);
        assert!(matches!(carrier.stage, Stage::Offered { .. }));
        carrier.stage = Stage::Active; // The presentation was already activated.
        self.record_carrier_chicken_death(first.1);
        let Some(Action::Drop(carrier, _, true)) = self.next_carrier_chicken() else {
            panic!("first carrier must take the configured instant drop");
        };
        self.arm_instant_carrier_drop(carrier.task.round, carrier.bomb);
        assert!(self.next_carrier_chicken().is_none());
        let next = self.carrier_chicken.current.expect("second offer");
        assert_eq!((next.bomb, next.task.player.slot), second);
        assert!(matches!(next.stage, Stage::Offered { .. }));
        assert!(self.carrier_chicken.spent_bombs.contains(&first.0));
        assert!(self.bombs.is_live_planted(first.0));
    }
}

fn fault(c: Carrier, detail: impl Into<String>) -> Fault {
    Fault::operation_for_slot("carrier_chicken", c.task.player.slot, detail).context(format!("pawn={} bomb={}", c.task.player.pawn_handle, c.bomb))
}

fn with_effect(c: Carrier, player: LivePlayer, apply: impl FnOnce(&mut crate::effects::Effect) -> Result<(), Fault>) -> Result<(), Fault> {
    let action = EngineAction::Presentation(c.task, player);
    let prepared = runtime(|r| r.take_equipment_effect(&action))
        .transpose()
        .map_err(|error| error.into_fault(c.task.player))?
        .flatten()
        .ok_or_else(|| fault(c, "player effect unavailable"))?;
    let super::PreparedEquipmentEffect { map_epoch, mut effect, .. } = prepared;
    let result = apply(&mut effect);
    let _ = runtime(|r| r.finish_equipment_effect(map_epoch, &action, effect, Ok(Ok(()))));
    result
}

fn activate(c: Carrier, player: LivePlayer, deadline: f32) -> Result<(), Fault> {
    with_effect(c, player, |effect| {
        if !effect.can_become_timed_chicken(false) {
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
            effect.update_presentation(current)?;
            if !effect.is_chicken() {
                return Err(fault(c, "chicken presentation was not applied"));
            }
            if !effect.grant_attack_hold(deadline, Mechanism::ChickenPose) {
                return Err(fault(c, "carrier fire gate changed before hold"));
            }
            follow(c, player)
        })();
        if result.is_err() {
            effect.cancel_timed_chicken();
            let restore = effect.update_presentation(current);
            effect.release_recipe_attack();
            effect.release_recipe_resource(fire);
            restore?;
        }
        result
    })?;
    runtime(|r| {
        if let Some(current) = r.carrier_chicken.current.as_mut()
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
        if instant {
            r.arm_instant_carrier_drop(c.task.round, c.bomb);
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
    runtime(|r| r.bombs.abort_defuse_for_bomb(c.bomb)).transpose()?;
    crate::quick_defuse_hud::close_bomb(c.bomb);
    if let Some(deadline) = bombs::carrier_fuse(c.bomb) {
        runtime(|r| {
            if let Some(current) = r.carrier_chicken.current.as_mut()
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
                with_effect(c, player, |effect| {
                    effect.cancel_timed_chicken();
                    let presentation = effect.update_presentation(|| runtime(|r| live(r, c) == Some(player)).unwrap_or(false));
                    effect.release_recipe_attack();
                    presentation
                })?;
            }
            Ok(())
        }
        Action::Drop(c, at, instant) => drop_at(c, at, instant),
        Action::Retire(c, at) => retire(c, at),
        Action::Blast(c, at) => {
            bombs::carrier_death_blast(at, c.settings.blast_damage, c.settings.blast_radius).map_err(|detail| fault(c, detail))?;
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
