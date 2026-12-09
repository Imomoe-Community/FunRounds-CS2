// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{
    EngineAction, Runtime,
    map_geometry::{GROUND_MASK, trace},
    set_target_attack_callback, target_attack_support,
};
use crate::{
    RUNTIME, callbacks_active,
    effects::disguise::{self, Bounds, pawn_bounds},
    engine_action_current,
    fault::{Fault, Mechanism},
    game::{LivePlayer, live_entity_pointer},
    imomoe_native_base as native, s2sdk, suicide,
};
use funrounds_core::v2::PotatoMineSettings;
use funrounds_core::{Phase, PlayerTask};
use plugify::{Str, Vec3};
use std::collections::HashMap;

pub(crate) const SCALE: f32 = 0.23;
pub(crate) const PROP_HEIGHT: f32 = 8.0;
const PROP_BOUNDS: Bounds = [[-8.0, -8.0, 0.0], [8.0, 8.0, 16.0]];
// Do not treat a discontinuous teleport as a path through a mine.
const MAX_SWEEP_UNITS: f32 = 64.0;

pub(crate) const MODEL: &str = "models/cs_italy/italy_food_potato/italy_food_potato.vmdl";
// The stock mesh is centered on its origin and spans about 3.7 x 5.6 x 3.3
// units. Render it at roughly 10 x 16 x 9 with its bottom at the pawn's feet.
pub(crate) const VISUAL_SCALE: f32 = 2.8;
pub(crate) const VISUAL_CENTER_Z: f32 = 5.0;

pub(crate) fn precache() {
    s2sdk::Precache(&Str::from_str(MODEL));
}

pub(super) fn probe() -> crate::capability::Probe {
    let mut probe = disguise::probe();
    probe.include(crate::effects::disguise_camera_probe());
    probe.include(suicide::resource_probe());
    probe.include(crate::effects::weapon_rules::attack_hold_probe());
    probe.require(target_attack_support(), "native:RunPlayerCommand attack input");
    probe.require(
        unsafe { native::__imomoe_native_base_GetLookAtWeaponButtonState }.is_some(),
        "native:knife inspect",
    );
    probe.require(super::shooting::teammates_are_friendly().is_ok(), "convar:mp_teammates_are_enemies");
    probe.require(crate::parameters::has_convar("mp_friendlyfire"), "convar:mp_friendlyfire");
    probe.schema("CBaseEntity", "m_pCollision");
    probe.schema("CBaseEntity", "m_fFlags");
    probe.schema("CCollisionProperty", "m_vecMins");
    probe.schema("CCollisionProperty", "m_vecMaxs");
    crate::capability::imports!(probe;
        __s2sdk_TraceLine, __s2sdk_GetGameTickCount, __s2sdk_GetEntityModelScale, __s2sdk_SetEntityModelScale,
        __s2sdk_GetClientActiveWeapon, __s2sdk_GetEntityClassname, __s2sdk_GetEntityOwner,
        __s2sdk_GetEntityMoveType, __s2sdk_SetEntityMoveType, __s2sdk_SetEntityAbsVelocity,
    );
    probe
}

pub(crate) fn ensure_fire_gate() -> Result<(), Fault> {
    if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
        runtime.target_attack_callback_attempted = true;
    }
    if set_target_attack_callback(true) {
        Ok(())
    } else {
        Err(Fault::mechanism(Mechanism::PotatoMine, "could not register the mine fire gate"))
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Fuse {
    Requested,
    Arming(f32),
    Armed(f32),
    Spent,
}

impl Fuse {
    pub(crate) fn rooted(self) -> bool {
        !matches!(self, Self::Requested)
    }

    fn armed_at(self) -> Option<f32> {
        match self {
            Self::Arming(at) | Self::Armed(at) => Some(at),
            _ => None,
        }
    }

    pub(crate) fn rooted_at(now: f32, delay: f32) -> Self {
        Self::Arming(now + delay)
    }

    fn claim(&mut self) {
        *self = Self::Spent;
    }
}

#[derive(Default)]
pub(crate) struct Movement(Option<i32>);

impl Movement {
    pub(crate) fn freeze(&mut self, pawn: i32) -> Result<(), Fault> {
        self.0 = Some(pawn);
        s2sdk::SetEntityMoveType(pawn, s2sdk::MoveType::None);
        if s2sdk::GetEntityMoveType(pawn) != s2sdk::MoveType::None {
            self.0 = None;
            return Err(Fault::operation("potato_mine.freeze", format!("could not immobilize mine pawn={pawn}")));
        }
        s2sdk::SetEntityAbsVelocity(pawn, &Vec3::default());
        Ok(())
    }

    pub(crate) fn restore(&mut self) -> Result<(), String> {
        if let Some(pawn) = self.0
            && live_entity_pointer(pawn).is_some()
            && s2sdk::GetEntityMoveType(pawn) == s2sdk::MoveType::None
        {
            s2sdk::SetEntityMoveType(pawn, s2sdk::MoveType::Walk);
            if s2sdk::GetEntityMoveType(pawn) != s2sdk::MoveType::Walk {
                return Err(format!("could not release mine movement pawn={pawn}"));
            }
        }
        self.0 = None;
        Ok(())
    }

    pub(crate) fn is_clean(&self) -> bool {
        self.0.is_none()
    }
}

#[derive(Clone, Copy)]
struct Sample {
    task: PlayerTask,
    origin: [f32; 3],
    bounds: Bounds,
}

#[derive(Default)]
pub(super) struct State {
    tick: Option<i32>,
    time: f32,
    by_slot: HashMap<i32, Sample>,
    next_blast: u64,
    // A claimed blast can finish after its pawn dies, but not after its grant is revoked.
    pending_blasts: HashMap<i32, (PlayerTask, u64)>,
}

impl State {
    pub(super) fn cancel_blast(&mut self, task: PlayerTask) {
        if self.pending_blasts.get(&task.player.slot).is_some_and(|(owner, _)| *owner == task) {
            self.pending_blasts.remove(&task.player.slot);
        }
    }

    fn blast_current(&self, blast: Blast) -> bool {
        self.pending_blasts.get(&blast.source.slot) == Some(&(blast.task, blast.instance))
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Blast {
    pub(super) source: LivePlayer,
    task: PlayerTask,
    instance: u64,
    origin: Vec3,
    settings: PotatoMineSettings,
}

impl Blast {
    fn damage_for(self, target: LivePlayer) -> Option<f32> {
        let at = s2sdk::GetEntityAbsOrigin(target.pawn_handle);
        let amount = self.settings.damage * (1.0 - distance(self.origin.into(), at.into()) / self.settings.radius);
        let at = Vec3 { z: at.z + PROP_HEIGHT, ..at };
        (amount > 0.0 && clear_path(self.origin, at, self.source.pawn_handle)).then_some(amount)
    }
}

impl Runtime {
    pub(super) fn update_potato_mines(&mut self, tick: i32, now: f32) -> Vec<EngineAction> {
        if !self.demands("potato_mine") {
            return Vec::new();
        }
        let phase = self.controller.phase();
        if tick < 0 || self.potato_mines.tick == Some(tick) || !self.classic_round() || !matches!(phase, Phase::Preparing | Phase::Running) {
            return Vec::new();
        }
        let mut actions = Vec::new();
        let mut has_armed = false;
        let mut has_active_press = false;
        let mut live = Vec::new();
        for slot in 0..s2sdk::GetMaxClients() {
            let Some(player) = LivePlayer::resolve(slot).filter(|player| player.pawn_controller() == Some(player.controller_handle)) else {
                continue;
            };
            let Some(task) = self.combat_task(player) else { continue };
            let mut settings = self.player_state(player).and_then(|state| state.mechanisms.potato_mine);
            let mut mine = false;
            let mut active_press = false;
            if let Some(effect) = self
                .effects
                .get_mut(&slot)
                .filter(|effect| effect.identity == task.player && effect.round == task.round && !effect.has_pending_loadout())
            {
                mine = effect.mine_rooted();
                if effect.mine_retiring() {
                    settings = None;
                }
                let armed_at = settings.and(effect.potato_mine).and_then(Fuse::armed_at);
                let armed_now = armed_at.is_some_and(|at| now >= at);
                has_armed |= armed_now;
                if armed_at.is_some() || (effect.potato_mine.is_none() && settings.is_some()) {
                    let input = native::GetLookAtWeaponButtonState(player.pawn_handle);
                    if effect.sample_mine_inspect(input) && phase == Phase::Running {
                        if mine {
                            active_press = armed_now;
                            has_active_press |= active_press;
                        } else if !self.public_properties.scale_lease_active(player.pawn_handle) && effect.request_mine() {
                            actions.push(EngineAction::Presentation(task, player));
                        }
                    }
                }
            }
            if phase != Phase::Running {
                continue;
            }
            let Some(bounds) = (if mine { Some(PROP_BOUNDS) } else { pawn_bounds(player.pawn_handle) }) else {
                continue;
            };
            live.push((
                player,
                Sample {
                    task,
                    origin: s2sdk::GetEntityAbsOrigin(player.pawn_handle).into(),
                    bounds,
                },
                mine,
                active_press,
                settings,
            ));
        }
        if phase != Phase::Running {
            return actions;
        }
        let teammates_friendly = if has_active_press || has_armed {
            match super::shooting::teammates_are_friendly() {
                Ok(value) => value,
                Err(error) => {
                    self.handle_fault(Fault::mechanism(Mechanism::PotatoMine, error));
                    return Vec::new();
                }
            }
        } else {
            false
        };
        let active_hits_teammates = if has_active_press && teammates_friendly {
            let friendly_fire = friendly_fire_enabled();
            if friendly_fire.is_none() {
                self.handle_fault(Fault::operation("potato_mine.inspect", "mp_friendlyfire is unavailable or not boolean"));
            }
            friendly_fire
        } else {
            Some(!teammates_friendly)
        };
        let diagnostics = self.diagnostics();
        let previous = &mut self.potato_mines;
        let mut armed = Vec::new();
        for &(player, sample, mine, active_press, settings) in &live {
            let Some(settings) = settings.filter(|_| mine) else { continue };
            let fuse = self
                .effects
                .get_mut(&player.slot)
                .and_then(|effect| effect.potato_mine.as_mut())
                .expect("sampled mine");
            let Some(armed_since) = fuse.armed_at().filter(|&at| now >= at) else {
                continue;
            };
            if matches!(fuse, Fuse::Arming(_)) {
                *fuse = Fuse::Armed(armed_since);
                armed.push(player.slot);
            }
            let source_team = s2sdk::GetClientTeam(player.slot) as i32;
            let can_sweep = previous.tick == Some(tick - 1) && previous.time >= armed_since;
            let start = segment_start(sample, can_sweep.then(|| previous.by_slot.get(&player.slot)).flatten());
            let teammates = |other: LivePlayer| teammates_friendly && source_team == s2sdk::GetClientTeam(other.slot) as i32;
            let contact = live.iter().find_map(|&(other, target, ..)| {
                if other.pawn_handle == player.pawn_handle || (!settings.trigger_teammates && teammates(other)) {
                    return None;
                }
                let target_start = segment_start(target, can_sweep.then(|| previous.by_slot.get(&other.slot)).flatten());
                let t = swept_contact(start, sample, target_start, target)?;
                let at = mix(start, sample.origin, t);
                let mut from = mix(target_start, target.origin, t);
                let mut to = at;
                from[2] += PROP_HEIGHT;
                to[2] += PROP_HEIGHT;
                clear_path(from.into(), to.into(), player.pawn_handle).then_some((other, to.into()))
            });
            // A simultaneous contact keeps the original swept blast position.
            let mut origin: Vec3 = sample.origin.into();
            origin.z += PROP_HEIGHT;
            let mut blast = Blast {
                source: player,
                task: sample.task,
                instance: previous.next_blast,
                origin,
                settings,
            };
            let trigger = if let Some((other, origin)) = contact {
                blast.origin = origin;
                Some(("contact", other))
            } else if let Some(hit_teammates) = active_hits_teammates.filter(|_| active_press) {
                (0..s2sdk::GetMaxClients())
                    .filter_map(LivePlayer::resolve)
                    .find(|&other| {
                        other.pawn_handle != player.pawn_handle
                            && other.pawn_controller() == Some(other.controller_handle)
                            && (hit_teammates || !teammates(other))
                            && blast.damage_for(other).is_some()
                    })
                    .map(|other| ("inspect", other))
            } else {
                None
            };
            if let Some((kind, other)) = trigger {
                fuse.claim();
                previous.next_blast = previous.next_blast.wrapping_add(1);
                previous.pending_blasts.insert(player.slot, (blast.task, blast.instance));
                actions.push(EngineAction::PotatoMine(blast));
                if diagnostics {
                    crate::logging::emit!(
                        Debug,
                        "combat",
                        "potato_mine=claimed slot={} pawn={} {kind}={}",
                        player.slot,
                        player.pawn_handle,
                        other.pawn_handle
                    );
                }
            }
        }
        previous.tick = Some(tick);
        previous.time = now;
        previous.by_slot = live.into_iter().map(|(player, sample, ..)| (player.slot, sample)).collect();
        for slot in armed {
            self.say(slot, "potato_mine.armed", &[]);
        }
        actions
    }

    pub(super) fn potato_blast_current(&self, blast: Blast) -> bool {
        let source = blast.source;
        self.classic_round()
            && self.potato_mines.blast_current(blast)
            && self.controller.phase() == Phase::Running
            && self.controller.generation() == blast.task.round
            && self.players.validates_connection(blast.task.player)
            && self.controllers.get(&source.slot) == Some(&source.controller_handle)
            && LivePlayer::resolve_present(source.slot) == Some(source)
            && source.pawn_controller() == Some(source.controller_handle)
            && (self.combat_task(source) == Some(blast.task) || !s2sdk::IsClientAlive(source.slot))
    }
}

fn friendly_fire_enabled() -> Option<bool> {
    let handle = s2sdk::FindConVar(&Str::from_str("mp_friendlyfire"));
    if !crate::parameters::valid_handle(handle) {
        return None;
    }
    match crate::parameters::parsed_value(s2sdk::GetConVarValue(handle).as_str()) {
        Some(0.0) => Some(false),
        Some(1.0) => Some(true),
        _ => None,
    }
}

fn segment_start(current: Sample, previous: Option<&Sample>) -> [f32; 3] {
    previous
        .filter(|previous| previous.task == current.task && distance(previous.origin, current.origin) <= MAX_SWEEP_UNITS)
        .map_or(current.origin, |previous| previous.origin)
}

fn mix(start: [f32; 3], end: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|axis| start[axis] + (end[axis] - start[axis]) * t)
}

fn distance(left: [f32; 3], right: [f32; 3]) -> f32 {
    (0..3).map(|axis| (left[axis] - right[axis]).powi(2)).sum::<f32>().sqrt()
}

// Expand the mine by the other pawn's hull and clip its relative movement
// segment against the resulting box. Endpoints alone miss crossing under NoBlock.
fn swept_contact(start: [f32; 3], mine: Sample, other_start: [f32; 3], other: Sample) -> Option<f32> {
    let mut enter = 0.0_f32;
    let mut exit = 1.0_f32;
    for axis in 0..3 {
        let min = mine.bounds[0][axis] - other.bounds[1][axis];
        let max = mine.bounds[1][axis] - other.bounds[0][axis];
        let at = other_start[axis] - start[axis];
        let delta = other.origin[axis] - mine.origin[axis] - at;
        if delta == 0.0 {
            if !(min..=max).contains(&at) {
                return None;
            }
        } else {
            let a = (min - at) / delta;
            let b = (max - at) / delta;
            enter = enter.max(a.min(b));
            exit = exit.min(a.max(b));
            if enter > exit {
                return None;
            }
        }
    }
    Some(enter)
}

fn clear_path(from: Vec3, to: Vec3, ignore: i32) -> bool {
    from == to || trace(from, to, GROUND_MASK | (1 << 20) | (1 << 21), ignore).is_ok_and(|(hit, solid)| !solid && hit.is_none())
}

pub(crate) fn execute(blast: Blast) {
    let action = EngineAction::PotatoMine(blast);
    if !engine_action_current(&action) {
        return;
    }
    execute_claimed(blast, &action);
    if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|p| p.into_inner()).as_mut()
        && runtime.potato_mines.blast_current(blast)
    {
        runtime.potato_mines.cancel_blast(blast.task);
    }
}

fn execute_claimed(blast: Blast, action: &EngineAction) {
    let source = blast.source;
    let origin = blast.origin;
    match suicide::spawn_feedback_at(source.pawn_handle, origin, suicide::EXPLOSION_PARTICLE) {
        Ok(handle) => {
            let tracked = RUNTIME.lock().unwrap_or_else(|p| p.into_inner()).as_mut().is_some_and(|runtime| {
                callbacks_active() && runtime.action_valid(action) && runtime.track_suicide_feedback(handle, s2sdk::GetGameTime())
            });
            if tracked {
                suicide::play_explosion_sound(handle);
            } else {
                suicide::remove_feedback(handle);
            }
        }
        Err(error) => crate::logging::emit!(
            Warn,
            "combat",
            "potato_mine feedback slot={} pawn={}: {error}",
            source.slot,
            source.pawn_handle
        ),
    }
    for slot in 0..s2sdk::GetMaxClients() {
        if !engine_action_current(action) {
            return;
        }
        let Some(target) = LivePlayer::resolve(slot).filter(|target| *target != source) else {
            continue;
        };
        if let Some(amount) = blast.damage_for(target) {
            hit(source, target, amount, false);
        }
    }
    if engine_action_current(action) && LivePlayer::resolve(source.slot) == Some(source) {
        hit(source, source, (s2sdk::GetClientHealth(source.slot).max(1) as f32) * 10.0, true);
    }
}

fn hit(source: LivePlayer, target: LivePlayer, amount: f32, force: bool) {
    if let Err(error) = suicide::blast_hit(source, target, amount, force, "hegrenade", Mechanism::PotatoMine) {
        crate::logging::emit!(
            Warn,
            "combat",
            "potato_mine damage source={} target={}: {error}",
            source.pawn_handle,
            target.pawn_handle
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grazing_player_crosses_the_small_mine_but_air_and_near_misses_do_not() {
        let mut players = funrounds_core::PlayerTracker::default();
        players.connect(0);
        let task = PlayerTask {
            round: funrounds_core::v2::RoundController::new(None, Default::default()).unwrap().generation(),
            player: players.spawn(0, 0, 1).unwrap(),
        };
        let mine = Sample {
            task,
            origin: [0.0; 3],
            bounds: PROP_BOUNDS,
        };
        let player = |origin| Sample {
            task,
            origin,
            bounds: [[-16.0, -16.0, 0.0], [16.0, 16.0, 72.0]],
        };
        for (origin, contact) in [([30.0, 24.0, 0.0], true), ([30.0, 24.1, 0.0], false), ([30.0, 0.0, 17.0], false)] {
            assert_eq!(
                swept_contact(mine.origin, mine, [-30.0, origin[1], origin[2]], player(origin)).is_some(),
                contact,
                "{origin:?}"
            );
        }
        assert!(swept_contact(mine.origin, mine, [23.0, 0.0, 0.0], player([23.0, 0.0, 0.0])).is_some());
    }

    #[test]
    fn fuse_arms_from_live_presentation_and_cannot_arm_a_spent_life() {
        assert_eq!(Fuse::Requested.armed_at(), None);
        let mut fuse = Fuse::rooted_at(20.0, 1.0);
        assert_eq!(fuse.armed_at(), Some(21.0));
        fuse.claim();
        assert_eq!(fuse.armed_at(), None);
    }
}
