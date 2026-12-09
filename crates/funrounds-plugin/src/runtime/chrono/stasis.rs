// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::super::{EngineAction, EventCapabilities, Runtime, spatial_transfer};
use crate::{
    capability::Probe,
    damage,
    fault::{Fault, Mechanism},
    game::{FrozenView, LivePlayer, live_entity_pointer},
    s2sdk,
};
use funrounds_core::{PlayerTask, StasisClock, StasisStep, WeaponModeSwitch, ZeusMode};
use plugify::{Str, Vec3};
use std::{cell::Cell, collections::HashMap};

const ATTACK: u64 = 1;
const PAWN_CLASS: &str = "CCSPlayerPawn";
const SPEED_FIELD: &str = "m_flVelocityModifier";
const ENTITY_CLASS: &str = "CBaseEntity";
const FLAGS_FIELD: &str = "m_fFlags";
const WEAPON_CLASS: &str = "CBasePlayerWeapon";
const PRIMARY_TICK: &str = "m_nNextPrimaryAttackTick";
const BLOCKED_PRIMARY_TICK: i64 = i32::MAX as i64;
const DEATH_WEAPON: &str = "taser";

#[derive(Clone, Copy, PartialEq, Eq)]
struct Actor {
    task: PlayerTask,
    player: LivePlayer,
}

impl Actor {
    fn read(runtime: &Runtime, player: LivePlayer) -> Option<Self> {
        player.pawn_controller()?;
        Some(Self {
            task: runtime.combat_task(player)?,
            player,
        })
    }

    fn current(self, runtime: &Runtime) -> bool {
        LivePlayer::resolve(self.player.slot) == Some(self.player)
            && self.player.pawn_controller().is_some()
            && runtime.combat_task(self.player) == Some(self.task)
    }
}

struct Input {
    actor: Actor,
    switch: WeaponModeSwitch,
    consumed: bool,
}

impl Input {
    fn blocks_primary(&self, attack: bool) -> bool {
        self.switch.mode() == ZeusMode::Stasis || (self.consumed && attack)
    }
}

struct AttackLock {
    actor: Actor,
    weapon: i32,
    original: i64,
}

impl AttackLock {
    fn read(ptr: usize) -> i64 {
        s2sdk::GetEntSchema2(ptr, &Str::from_str(WEAPON_CLASS), &Str::from_str(PRIMARY_TICK), 0)
    }

    fn write(ptr: usize, tick: i64) -> bool {
        s2sdk::SetEntSchema2(ptr, &Str::from_str(WEAPON_CLASS), &Str::from_str(PRIMARY_TICK), tick, true, 0);
        Self::read(ptr) == tick
    }

    fn release(&self) -> bool {
        live_entity_pointer(self.weapon).is_none_or(|ptr| Self::read(ptr) != BLOCKED_PRIMARY_TICK || Self::write(ptr, self.original))
    }
}

struct CasterSpeed {
    original: f32,
    written: crate::game::VelocityWrite,
}

impl CasterSpeed {
    fn read(ptr: usize) -> f32 {
        s2sdk::GetEntSchemaFloat2(ptr, &Str::from_str(PAWN_CLASS), &Str::from_str(SPEED_FIELD), 0) as f32
    }

    fn write(ptr: usize, value: f32) -> bool {
        s2sdk::SetEntSchemaFloat2(ptr, &Str::from_str(PAWN_CLASS), &Str::from_str(SPEED_FIELD), f64::from(value), true, 0);
        Self::read(ptr) == value
    }

    fn owns(&self, current: f32, now: f64) -> bool {
        self.written.owns(current, now)
    }

    fn current(&self, pawn: i32, now: f64) -> bool {
        live_entity_pointer(pawn).is_some_and(|ptr| self.owns(Self::read(ptr), now))
    }

    fn maintain(&mut self, pawn: i32, now: f64) -> bool {
        live_entity_pointer(pawn).is_some_and(|ptr| {
            if Self::read(ptr) != self.written.value && !Self::write(ptr, self.written.value) {
                return false;
            }
            self.written.at = now;
            true
        })
    }

    fn restore(&self, pawn: i32) -> bool {
        let Some(ptr) = live_entity_pointer(pawn) else { return true };
        !self.owns(Self::read(ptr), f64::from(s2sdk::GetGameTime())) || Self::write(ptr, self.original)
    }
}

struct Channel {
    finish: Finish,
    clock: StasisClock,
    slow: Option<CasterSpeed>,
    body_tint: bool,
    frozen: bool,
    view: FrozenView,
    hurt: bool,
}

impl Channel {
    fn lock_view(&mut self) -> Result<(), Fault> {
        self.view.acquire(self.finish.target.player.pawn_handle).map_err(stasis_fault)
    }

    fn view_still_frozen(&self) -> bool {
        FrozenView::active(self.finish.target.player.pawn_handle) == Some(true)
    }

    fn release_view(&mut self) -> Result<(), Fault> {
        self.view.restore(self.finish.target.player.pawn_handle).map_err(stasis_fault)
    }

    fn release_speed(&mut self) -> bool {
        if self
            .slow
            .as_ref()
            .is_none_or(|speed| speed.restore(self.finish.caster.player.pawn_handle))
        {
            self.slow = None;
            true
        } else {
            false
        }
    }

    fn release(&mut self) -> Result<(), Fault> {
        let speed = self.release_speed();
        let view = self.release_view();
        self.body_tint = false;
        let pawn = self.finish.target.player.pawn_handle;
        if self.frozen && s2sdk::IsValidEntHandle(pawn) && s2sdk::GetEntityMoveType(pawn) == s2sdk::MoveType::None {
            s2sdk::SetEntityMoveType(pawn, s2sdk::MoveType::Walk);
            self.frozen = s2sdk::GetEntityMoveType(pawn) != s2sdk::MoveType::Walk;
        } else {
            self.frozen = false;
        }
        view?;
        if speed && !self.frozen {
            Ok(())
        } else {
            Err(stasis_fault("could not restore stasis movement ownership"))
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Finish {
    caster: Actor,
    target: Actor,
    weapon: i32,
}

impl Finish {
    pub(crate) fn involves(self, slots: &[i32]) -> bool {
        slots.contains(&self.caster.player.slot) || slots.contains(&self.target.player.slot)
    }
}

#[derive(Default)]
pub(in crate::runtime) struct State {
    inputs: HashMap<i32, Input>,
    attack_locks: Vec<AttackLock>,
    channels: Vec<Channel>,
    corpse_presentation: Option<bool>,
}

impl State {
    pub(in crate::runtime) fn hud(&self, task: PlayerTask, now: f32, snapshot: &mut super::super::hud::HudSnapshot) {
        for channel in &self.channels {
            match channel.clock {
                StasisClock::Channeling { deadline } if channel.finish.caster.task == task => {
                    snapshot.until("hud.stasis.channel", Some(deadline as f32), now);
                }
                StasisClock::Channeling { deadline } if channel.finish.target.task == task => {
                    snapshot.until("hud.effect.chrono", Some(deadline as f32), now);
                }
                StasisClock::Recovery { until } if channel.finish.target.task == task => {
                    snapshot.until("hud.effect.chrono", Some(until as f32), now);
                }
                _ => {}
            }
        }
    }

    fn release_attack_locks(&mut self, matches: impl Fn(&AttackLock) -> bool) -> Result<(), Fault> {
        let mut ok = true;
        self.attack_locks.retain(|lock| {
            if !matches(lock) {
                return true;
            }
            let released = lock.release();
            ok &= released;
            !released
        });
        if ok {
            Ok(())
        } else {
            Err(stasis_fault("could not restore Zeus primary attack readiness"))
        }
    }

    fn sync_attack_locks(&mut self, desired: &[(Actor, i32)]) -> Result<(), Fault> {
        // A dropped weapon can change owners between frames. Release the previous
        // actor's lock before capturing the new actor's native deadline.
        self.release_attack_locks(|lock| !desired.contains(&(lock.actor, lock.weapon)))?;
        for &(actor, weapon) in desired {
            let ptr = live_entity_pointer(weapon).ok_or_else(|| stasis_fault("Zeus changed before gating primary attack"))?;
            let original = AttackLock::read(ptr);
            if original == BLOCKED_PRIMARY_TICK {
                continue;
            }
            if !AttackLock::write(ptr, BLOCKED_PRIMARY_TICK) {
                return Err(stasis_fault("could not gate Zeus primary attack readiness"));
            }
            if let Some(lock) = self.attack_locks.iter_mut().find(|lock| lock.weapon == weapon) {
                lock.original = original;
            } else {
                self.attack_locks.push(AttackLock { actor, weapon, original });
            }
        }
        Ok(())
    }

    fn release_matching(&mut self, matches: impl Fn(&Channel) -> bool) -> Result<(), Fault> {
        let mut fault = None;
        self.channels.retain_mut(|channel| {
            if !matches(channel) {
                return true;
            }
            channel.clock = StasisClock::Finished;
            match channel.release() {
                Ok(()) => false,
                Err(error) => {
                    fault.get_or_insert(error);
                    true
                }
            }
        });
        fault.map_or(Ok(()), Err)
    }

    pub(in crate::runtime) fn tints(&self, task: PlayerTask, player: LivePlayer) -> bool {
        self.channels
            .iter()
            .any(|channel| channel.body_tint && channel.finish.target == Actor { task, player })
    }

    pub(super) fn release_pawn(&mut self, pawn: i32) -> Result<(), Fault> {
        self.inputs.retain(|_, input| input.actor.player.pawn_handle != pawn);
        let attacks = self.release_attack_locks(|lock| lock.actor.player.pawn_handle == pawn);
        self.release_matching(|channel| channel.finish.caster.player.pawn_handle == pawn || channel.finish.target.player.pawn_handle == pawn)
            .and(attacks)
    }

    pub(super) fn cleanup(&mut self) -> Result<(), Fault> {
        self.inputs.clear();
        let attacks = self.release_attack_locks(|_| true);
        self.release_matching(|_| true).and(attacks)
    }

    pub(super) fn is_clean(&self) -> bool {
        self.inputs.is_empty() && self.attack_locks.is_empty() && self.channels.is_empty()
    }

    pub(in crate::runtime) fn owns_speed(&self, player: LivePlayer) -> bool {
        self.channels
            .iter()
            .any(|channel| channel.finish.caster.player == player && channel.slow.is_some())
    }

    fn mode(&self, actor: Actor, switch: bool) -> ZeusMode {
        if !switch {
            return ZeusMode::Stasis;
        }
        self.inputs
            .get(&actor.player.slot)
            .filter(|input| input.actor == actor)
            .map_or(ZeusMode::Transfer, |input| input.switch.mode())
    }

    fn occupied(&self, slot: i32, actions: &[EngineAction]) -> bool {
        self.channels.iter().any(|channel| channel.finish.involves(&[slot])) || settling(slot, actions)
    }

    pub(in crate::runtime) fn targets(&self, task: PlayerTask, player: LivePlayer) -> bool {
        let actor = Actor { task, player };
        self.channels.iter().any(|channel| channel.finish.target == actor)
    }

    fn target_unavailable(&self, target: Actor, actions: &[EngineAction]) -> bool {
        settling(target.player.slot, actions)
            || self.channels.iter().any(|channel| {
                channel.finish.target == target || (channel.finish.caster == target && !matches!(channel.clock, StasisClock::Channeling { .. }))
            })
    }

    fn preempt(&mut self, caster: Actor) -> Result<Option<Finish>, Fault> {
        let previous = self
            .channels
            .iter()
            .find(|channel| channel.finish.caster == caster && matches!(channel.clock, StasisClock::Channeling { .. }))
            .map(|channel| channel.finish);
        if previous.is_some() {
            // Keep the canceled caster's consumed press latched. A held key
            // must not restart that cast after the incoming freeze wears off.
            self.release_matching(|channel| channel.finish.caster == caster)?;
        }
        Ok(previous)
    }
}

fn settling(slot: i32, actions: &[EngineAction]) -> bool {
    // Completion released the leases, but its damage has not settled yet.
    actions
        .iter()
        .any(|action| matches!(action, EngineAction::Stasis(finish) if finish.involves(&[slot])))
}

fn stasis_fault(reason: &'static str) -> Fault {
    Fault::mechanism(Mechanism::TemporalStasis, reason)
}

pub(in crate::runtime) fn capability(events: &EventCapabilities, reasons: &mut Vec<String>) -> bool {
    let mut probe = spatial_transfer::probe();
    probe.include(crate::game::bot_takeover_probe());
    probe.include(crate::effects::body_render_probe());
    crate::capability::imports!(probe;
        __s2sdk_GetClientButtons, __s2sdk_GetClientActiveWeapon, __s2sdk_GetClientHealth,
        __s2sdk_GetEntityClassname, __s2sdk_GetEntityOwner, __s2sdk_GetEntityMoveType,
        __s2sdk_SetEntityMoveType, __s2sdk_GetEntSchemaFloat2, __s2sdk_SetEntSchemaFloat2,
        __s2sdk_EntPointerToEntHandle, __s2sdk_GetGameTime, __s2sdk_GetEntSchema2,
        __s2sdk_SetEntSchema2);
    probe.schema(PAWN_CLASS, SPEED_FIELD);
    probe.schema(ENTITY_CLASS, FLAGS_FIELD);
    probe.schema(WEAPON_CLASS, PRIMARY_TICK);
    probe.require(
        events.damage && events.combat_events && events.player_hurt,
        "events:stasis damage, life and interruption",
    );
    probe.require(super::attack_hook_available(), "native:Zeus primary attack");
    probe.require(damage::reflection_available(), "native:attributed direct damage");
    probe.require(damage::damage_frame_token_available(), "import:GetCurrentDamageFrameToken");
    probe.record("temporal_stasis", reasons)
}

pub(in crate::runtime) fn inspect_probe() -> Probe {
    let mut probe = Probe::default();
    probe.require(
        unsafe { crate::imomoe_native_base::__imomoe_native_base_GetLookAtWeaponButtonState }.is_some(),
        "native:inspect input",
    );
    for (class, member) in [
        ("CBasePlayerPawn", "m_pMovementServices"),
        ("CPlayer_MovementServices", "m_nButtons"),
        ("CInButtonState", "m_pButtonStates"),
    ] {
        probe.schema(class, member);
    }
    probe
}

pub(in crate::runtime) fn switch_capability(reasons: &mut Vec<String>) -> bool {
    inspect_probe().record("weapon_mode_switch", reasons)
}

fn equipped_zeus(player: LivePlayer) -> Option<i32> {
    let weapon = s2sdk::GetClientActiveWeapon(player.slot);
    (s2sdk::IsValidEntHandle(weapon)
        && s2sdk::GetEntityOwner(weapon) == player.pawn_handle
        && s2sdk::GetEntityClassname(weapon).as_str() == "weapon_taser")
        .then_some(weapon)
}

fn attack_down(actor: Actor) -> bool {
    s2sdk::GetClientButtons(actor.player.slot, 0) & ATTACK != 0
}

impl Runtime {
    fn stasis_zeus(&self, actor: Actor) -> Option<i32> {
        if self.mine_rooted(actor.task) || self.ice_frozen(actor.task) {
            return None;
        }
        equipped_zeus(actor.player)
    }

    fn stasis_config(&self, player: LivePlayer) -> Option<(funrounds_core::v2::ChronoStasisSettings, bool)> {
        if !self.chrono_running() || !self.faults.capabilities().temporal_stasis {
            return None;
        }
        let settings = self.player_state(player)?.mechanisms.chrono?;
        Some((settings.stasis?, settings.mode_switch))
    }

    pub(in crate::runtime) fn stasis_routes_attack(&self, player: LivePlayer) -> bool {
        let Some((_, switch)) = self.stasis_config(player) else { return false };
        let Some(actor) = Actor::read(self, player) else { return true };
        !switch
            || self
                .chrono
                .stasis
                .inputs
                .get(&player.slot)
                .is_some_and(|input| input.actor == actor && input.blocks_primary(attack_down(actor)))
    }

    pub(in crate::runtime) fn stasis_hurt(&mut self, slot: i32) {
        for channel in &mut self.chrono.stasis.channels {
            if channel.finish.caster.player.slot == slot {
                channel.hurt = true;
            }
        }
    }

    pub(in crate::runtime) fn update_stasis(&mut self, now: f32, actions: &mut Vec<EngineAction>) -> Result<(), Fault> {
        if !self.chrono_running() || !self.faults.capabilities().temporal_stasis || !self.demands("temporal_stasis") {
            return self.chrono.stasis.cleanup();
        }
        self.chrono
            .stasis
            .corpse_presentation
            .get_or_insert_with(|| crate::effects::death_presentation::probe().available());
        let actors = (0..s2sdk::GetMaxClients())
            .filter_map(LivePlayer::resolve)
            .filter_map(|player| Actor::read(self, player))
            .collect::<Vec<_>>();
        let caster_settings = actors
            .iter()
            .filter_map(|actor| self.stasis_config(actor.player).map(|settings| (actor.player.slot, settings)))
            .collect::<HashMap<_, _>>();
        self.chrono
            .stasis
            .inputs
            .retain(|slot, input| actors.contains(&input.actor) && caster_settings.contains_key(slot));
        let mut attack_locks = Vec::new();
        for actor in actors.iter().copied() {
            let player = actor.player;
            let Some(&(_, switches)) = caster_settings.get(&player.slot) else {
                continue;
            };
            let zeus = self.stasis_zeus(actor);
            let attack = attack_down(actor);
            let targeted = self.chrono.stasis.targets(actor.task, actor.player);
            let input = self.chrono.stasis.inputs.entry(player.slot).or_insert_with(|| Input {
                actor,
                switch: WeaponModeSwitch::default(),
                consumed: false,
            });
            // Native freeze may suppress buttons. A zero while targeted is
            // not evidence that a preempted caster released the held attack.
            if !attack && !targeted {
                input.consumed = false;
            }
            let switched = if switches {
                let inspect = crate::imomoe_native_base::GetLookAtWeaponButtonState(player.pawn_handle);
                matches!(inspect, 0 | 1)
                    .then(|| input.switch.update(inspect == 1, zeus.is_some()))
                    .flatten()
            } else {
                None
            };
            if switched.is_some() && attack {
                input.consumed = true;
            }
            if let Some(weapon) = zeus
                && (!switches || input.blocks_primary(attack))
            {
                attack_locks.push((actor, weapon));
            }
            if let Some(mode) = switched {
                let key = if mode == ZeusMode::Transfer {
                    "chrono.mode_transfer"
                } else {
                    "chrono.mode_stasis"
                };
                self.say(player.slot, key, &[]);
                if self.diagnostics() {
                    crate::logging::emit!(Debug, "chrono", "chrono switch slot={} mode={mode:?}", player.slot);
                }
            }
        }
        // Keep the raw input for the channel, but block native presentation at
        // the replicated weapon gate, before the PrimaryAttack safety hook.
        self.chrono.stasis.sync_attack_locks(&attack_locks)?;

        let now = f64::from(now);
        let mut fault = None;
        for mut channel in std::mem::take(&mut self.chrono.stasis.channels) {
            let finish = channel.finish;
            let rules = caster_settings.get(&finish.caster.player.slot);
            let valid = rules.is_some()
                && finish.caster.current(self)
                && finish.target.current(self)
                && self.stasis_zeus(finish.caster) == Some(finish.weapon)
                && rules.is_some_and(|(_, switches)| self.chrono.stasis.mode(finish.caster, *switches) == ZeusMode::Stasis);
            let maintained = valid
                && matches!(channel.clock, StasisClock::Channeling { .. })
                && !channel.hurt
                && attack_down(finish.caster)
                && channel
                    .slow
                    .as_ref()
                    .is_some_and(|speed| speed.current(finish.caster.player.pawn_handle, now))
                && s2sdk::GetEntityMoveType(finish.target.player.pawn_handle) == s2sdk::MoveType::None
                && channel.view_still_frozen()
                && rules.is_some_and(|(settings, _)| {
                    spatial_transfer::aimed_player(finish.caster.player, settings.max_distance) == Some(finish.target.player.pawn_handle)
                });
            let was_channeling = matches!(channel.clock, StasisClock::Channeling { .. });
            let step = if let Some((settings, _)) = rules {
                channel
                    .clock
                    .advance_with_interrupt(now, valid, maintained, settings.interrupt_freeze_seconds)
            } else {
                channel.clock.advance(now, false, maintained)
            };
            if was_channeling && matches!(step, StasisStep::Interrupted | StasisStep::Release) && finish.caster.current(self) {
                self.say(finish.caster.player.slot, "chrono.stasis_interrupted", &[]);
            }
            let keep = matches!(step, StasisStep::Hold | StasisStep::Interrupted);
            let updated = match step {
                StasisStep::Hold => channel
                    .slow
                    .as_mut()
                    .is_none_or(|speed| speed.maintain(finish.caster.player.pawn_handle, now))
                    .then_some(())
                    .ok_or_else(|| stasis_fault("could not maintain stasis slowdown")),
                StasisStep::Interrupted => channel
                    .release_speed()
                    .then_some(())
                    .ok_or_else(|| stasis_fault("could not release stasis slowdown")),
                StasisStep::Release | StasisStep::Complete => channel.release(),
            };
            if step != StasisStep::Hold && self.diagnostics() {
                crate::logging::emit!(
                    Debug,
                    "chrono",
                    "chrono stasis caster={} target={} time={now:.3} step={step:?}",
                    finish.caster.player.slot,
                    finish.target.player.slot
                );
            }
            let released = updated.is_ok();
            if let Err(error) = updated {
                fault.get_or_insert(error);
                channel.clock = StasisClock::Finished;
            }
            if step == StasisStep::Complete && released {
                actions.push(EngineAction::Stasis(finish));
            }
            if keep || !released {
                self.chrono.stasis.channels.push(channel);
            }
        }
        if let Some(fault) = fault {
            return Err(fault);
        }

        for caster in actors.iter().copied() {
            let Some(&(settings, switches)) = caster_settings.get(&caster.player.slot) else {
                continue;
            };
            if self.chrono.stasis.inputs[&caster.player.slot].consumed
                || !attack_down(caster)
                || self.chrono.stasis.mode(caster, switches) != ZeusMode::Stasis
                || self.suicides.active(caster.player)
            {
                continue;
            }
            let Some(weapon) = self.stasis_zeus(caster) else { continue };
            if s2sdk::GetEntityMoveType(caster.player.pawn_handle) != s2sdk::MoveType::Walk
                || self.chrono.stasis.occupied(caster.player.slot, actions)
            {
                continue;
            }
            let Some(pawn) = spatial_transfer::aimed_player(caster.player, settings.max_distance) else {
                continue;
            };
            let Some(target) = actors.iter().find(|actor| actor.player.pawn_handle == pawn).copied() else {
                continue;
            };
            if s2sdk::GetEntityMoveType(pawn) != s2sdk::MoveType::Walk
                || self.ice_frozen(target.task)
                || self.chrono.stasis.target_unavailable(target, actions)
            {
                continue;
            }
            let Some(duration) = settings.duration(s2sdk::GetClientHealth(target.player.slot), s2sdk::GetClientHealth(caster.player.slot)) else {
                continue;
            };
            let Some(ptr) = live_entity_pointer(caster.player.pawn_handle) else {
                continue;
            };
            let original = CasterSpeed::read(ptr);
            if !original.is_finite() || original <= 0.0 {
                continue;
            }
            self.interrupt_movement_for_impulse(caster.player)?;
            self.interrupt_movement_for_impulse(target.player)?;
            let written = original * settings.caster_speed_multiplier;
            let channel = Channel {
                finish: Finish { caster, target, weapon },
                clock: StasisClock::lock(now, duration),
                slow: Some(CasterSpeed {
                    original,
                    written: crate::game::VelocityWrite { value: written, at: now },
                }),
                body_tint: self.player_state(target.player).is_some_and(|state| {
                    state.mechanisms.chicken_pose.is_none() && state.visual.ghost.is_none() && state.visual.rgba.is_none_or(|rgba| rgba[3] == 255)
                }),
                frozen: true,
                view: FrozenView::default(),
                hurt: false,
            };
            self.chrono.stasis.channels.push(channel);
            s2sdk::SetEntityMoveType(pawn, s2sdk::MoveType::None);
            if s2sdk::GetEntityMoveType(pawn) != s2sdk::MoveType::None || !CasterSpeed::write(ptr, written) {
                return Err(stasis_fault("could not acquire stasis movement"));
            }
            let channel = self.chrono.stasis.channels.last_mut().expect("new stasis channel");
            channel.lock_view()?;
            let preempted = self.chrono.stasis.preempt(target)?;
            self.chrono
                .stasis
                .inputs
                .get_mut(&caster.player.slot)
                .expect("current stasis input")
                .consumed = true;
            crate::sounds::tactical("funrounds.tactical.chrono_stasis_lock", caster.player.pawn_handle, 0.0);
            let target_name = crate::game::player_name(target.player.slot);
            self.say(
                caster.player.slot,
                "chrono.stasis_lock",
                &[("target", target_name.as_str()), ("seconds", &format!("{duration:.1}"))],
            );
            self.say(target.player.slot, "chrono.stasis_targeted", &[]);
            if let Some(previous) = preempted {
                self.say(previous.caster.player.slot, "chrono.stasis_interrupted", &[]);
            }
            if self.diagnostics() {
                if let Some(previous) = preempted {
                    crate::logging::emit!(
                        Debug,
                        "chrono",
                        "chrono stasis preempted caster={} target={} by={} time={now:.3}",
                        previous.caster.player.slot,
                        previous.target.player.slot,
                        caster.player.slot,
                    );
                }
                crate::logging::emit!(
                    Debug,
                    "chrono",
                    "chrono stasis lock caster={} target={} time={now:.3} duration={duration:.3}",
                    caster.player.slot,
                    target.player.slot
                );
            }
        }
        Ok(())
    }

    pub(in crate::runtime) fn stasis_targets(&self, task: PlayerTask, player: LivePlayer) -> bool {
        self.chrono.stasis.targets(task, player)
    }

    pub(in crate::runtime) fn stasis_finish_current(&self, finish: Finish) -> bool {
        self.stasis_config(finish.caster.player)
            .is_some_and(|(_, switches)| self.chrono.stasis.mode(finish.caster, switches) == ZeusMode::Stasis)
            && finish.caster.current(self)
            && finish.target.current(self)
            && self.stasis_zeus(finish.caster) == Some(finish.weapon)
    }

    pub(in crate::runtime) fn stasis_death_event(&mut self, victim: i32, attacker: i32) {
        let Some((finish, None)) = FINISHING.get() else { return };
        if victim != finish.target.player.slot
            || attacker != finish.caster.player.slot
            || damage::internal_damage_death_weapon(victim, attacker).as_deref() != Some(DEATH_WEAPON)
            || LivePlayer::resolve_present(victim) != Some(finish.target.player)
            || self.combat_task(finish.target.player) != Some(finish.target.task)
            || self.combat_task(finish.caster.player) != Some(finish.caster.task)
        {
            return;
        }
        FINISHING.set(Some((finish, Some(false))));
        crate::sounds::tactical("funrounds.tactical.chrono_stasis_kill", finish.caster.player.pawn_handle, 0.0);
        let target_name = crate::game::player_name(victim);
        self.say(attacker, "chrono.stasis_kill", &[("target", target_name.as_str())]);
        if self.chrono.stasis.corpse_presentation != Some(true) {
            return;
        }
        let pawn = finish.target.player.pawn_handle;
        let already_owned = self.death_presentation.has_body(pawn);
        if !already_owned
            && let Some(effect) = self
                .effects
                .get_mut(&victim)
                .filter(|effect| effect.identity == finish.target.task.player && effect.round == finish.target.task.round)
        {
            effect.retain_stasis_death_render(&mut self.death_presentation);
        }
        let mechanism = Mechanism::TemporalStasis;
        match self
            .death_presentation
            .hide_body(pawn, mechanism)
            .and_then(|()| self.death_presentation.suppress_ragdoll(pawn))
        {
            Ok(()) => FINISHING.set(Some((finish, Some(true)))),
            Err(fault) => {
                crate::logging::emit!(Warn, "chrono", "chrono corpse suppression skipped for pawn {pawn}: {fault}");
                if !already_owned && let Err(restore) = self.death_presentation.restore_bodies(|handle| handle == pawn) {
                    self.record_fault(restore);
                }
            }
        }
    }
}

// Outer Option is the synchronous damage call; the inner one is its matching
// death event and whether the client presentation lease was installed.
type DeathReceipt = Option<(Finish, Option<bool>)>;
thread_local! { static FINISHING: Cell<DeathReceipt> = const { Cell::new(None) }; }

pub(crate) fn finish(action: Finish) -> Result<(), Fault> {
    struct Clear(DeathReceipt);
    impl Drop for Clear {
        fn drop(&mut self) {
            FINISHING.set(self.0);
        }
    }
    let _clear = Clear(FINISHING.replace(Some((action, None))));
    let source = action.caster.player.pawn_handle;
    let victim = action.target.player.pawn_handle;
    let health = s2sdk::GetClientHealth(action.target.player.slot);
    let lost = damage::with_internal_damage_context(
        damage::InternalDamageContext {
            victim,
            attacker: source,
            inflictor: source,
            weapon: action.weapon,
            victim_slot: action.target.player.slot,
            attacker_slot: action.caster.player.slot,
            headshot: false,
            check_protection: true,
            suppress_lifesteal: true,
            random_heal: None,
            death_weapon: Some(DEATH_WEAPON.into()),
        },
        || {
            damage::apply_native_damage(
                damage::NativeDamageCall {
                    victim,
                    attacker: source,
                    inflictor: source,
                    force: &Vec3::default(),
                    position: &s2sdk::GetEntityAbsOrigin(victim),
                    amount: (health.max(1) as f32 * 10.0).max(1000.0),
                    damage_type: 0,
                    weapon: action.weapon,
                    skip_plugin_rules: true,
                },
                Mechanism::TemporalStasis,
                "stasis damage failed",
            )
        },
    )?;
    let presentation = FINISHING.get().and_then(|(_, death)| death);
    let killed = lost > 0 && presentation.is_some() && !s2sdk::IsClientAlive(action.target.player.slot);
    let corpse = if killed && presentation == Some(true) { "hidden" } else { "native" };
    crate::logging::emit!(
        Debug,
        "chrono",
        "chrono stasis finish caster={} target={} lost={lost} killed={killed} corpse={corpse}",
        action.caster.player.slot,
        action.target.player.slot
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

    #[test]
    fn native_speed_recovery_is_owned_but_external_replacement_is_not() {
        let speed = CasterSpeed {
            original: 1.0,
            written: crate::game::VelocityWrite { value: 0.35, at: 10.0 },
        };
        assert!(speed.owns(0.35, 10.0));
        assert!(speed.owns(0.356_25, 10.015_625));
        assert!(speed.owns(0.568_75, 10.546_875));
        assert!(!speed.owns(0.8, 10.015_625));
        assert!(!speed.owns(0.38, 10.015_625));
    }

    #[test]
    fn takeover_releases_the_other_pawns_view_movement_and_tint_request() {
        static FROZEN: AtomicBool = AtomicBool::new(true);
        static FLAGS: AtomicI64 = AtomicI64::new(0);
        unsafe extern "C" fn valid(pawn: i32) -> bool {
            pawn == 300
        }
        unsafe extern "C" fn to_ptr(handle: i32) -> usize {
            handle as usize
        }
        unsafe extern "C" fn to_handle(ptr: usize) -> i32 {
            ptr as i32
        }
        unsafe extern "C" fn read_schema(_: usize, _: &Str, field: &Str, _: i32) -> i64 {
            match field.as_str() {
                FLAGS_FIELD => FLAGS.load(Ordering::Relaxed),
                _ => -1,
            }
        }
        unsafe extern "C" fn write_schema(_: usize, _: &Str, field: &Str, value: i64, _: bool, _: i32) {
            if field.as_str() == FLAGS_FIELD {
                FLAGS.store(value, Ordering::Relaxed);
            }
        }
        unsafe extern "C" fn movement(_: i32) -> s2sdk::MoveType {
            if FROZEN.load(Ordering::Relaxed) {
                s2sdk::MoveType::None
            } else {
                s2sdk::MoveType::Walk
            }
        }
        unsafe extern "C" fn write(pawn: i32, movement: s2sdk::MoveType) {
            if pawn == 300 && movement == s2sdk::MoveType::Walk {
                FROZEN.store(false, Ordering::Relaxed);
            }
        }
        let round = funrounds_core::v2::RoundController::new(None, Default::default()).unwrap().generation();
        let mut players = funrounds_core::PlayerTracker::default();
        let mut actor = |slot, pawn| {
            assert!(players.connect(slot));
            Actor {
                task: PlayerTask {
                    player: players.spawn(slot, 1, pawn as u32).unwrap(),
                    round,
                },
                player: LivePlayer {
                    slot,
                    controller_handle: 100 + slot,
                    pawn_handle: pawn,
                },
            }
        };
        let (caster, target, other, takeover) = (actor(0, 200), actor(1, 300), actor(2, 400), actor(3, 200));
        let input = |actor| {
            let mut switch = WeaponModeSwitch::default();
            switch.update(false, true);
            switch.update(true, true);
            Input {
                actor,
                switch,
                consumed: true,
            }
        };
        let mut state = State {
            inputs: [(0, input(caster)), (2, input(other))].into(),
            channels: vec![Channel {
                finish: Finish { caster, target, weapon: 700 },
                clock: StasisClock::Recovery { until: 20.5 },
                slow: None,
                body_tint: true,
                frozen: true,
                view: FrozenView::default(),
                hurt: false,
            }],
            ..Default::default()
        };
        crate::test_support::init_plugify_strings();
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        FROZEN.store(true, Ordering::Relaxed);
        FLAGS.store(1, Ordering::Relaxed);
        let saved = unsafe {
            let saved = (
                s2sdk::__s2sdk_IsValidEntHandle,
                s2sdk::__s2sdk_GetEntityMoveType,
                s2sdk::__s2sdk_SetEntityMoveType,
                s2sdk::__s2sdk_EntHandleToEntPointer,
                s2sdk::__s2sdk_EntPointerToEntHandle,
                s2sdk::__s2sdk_GetEntSchema2,
                s2sdk::__s2sdk_SetEntSchema2,
            );
            s2sdk::__s2sdk_IsValidEntHandle = Some(valid);
            s2sdk::__s2sdk_GetEntityMoveType = Some(movement);
            s2sdk::__s2sdk_SetEntityMoveType = Some(write);
            s2sdk::__s2sdk_EntHandleToEntPointer = Some(to_ptr);
            s2sdk::__s2sdk_EntPointerToEntHandle = Some(to_handle);
            s2sdk::__s2sdk_GetEntSchema2 = Some(read_schema);
            s2sdk::__s2sdk_SetEntSchema2 = Some(write_schema);
            saved
        };
        assert!(state.tints(target.task, target.player));
        state.channels[0].lock_view().unwrap();
        let frozen_flags = FLAGS.fetch_or(1 << 6, Ordering::Relaxed);
        let result = state.release_pawn(takeover.player.pawn_handle);
        unsafe {
            (
                s2sdk::__s2sdk_IsValidEntHandle,
                s2sdk::__s2sdk_GetEntityMoveType,
                s2sdk::__s2sdk_SetEntityMoveType,
                s2sdk::__s2sdk_EntHandleToEntPointer,
                s2sdk::__s2sdk_EntPointerToEntHandle,
                s2sdk::__s2sdk_GetEntSchema2,
                s2sdk::__s2sdk_SetEntSchema2,
            ) = saved;
        }
        assert!(result.is_ok());
        assert!(!FROZEN.load(Ordering::Relaxed));
        assert_eq!(frozen_flags, 1 | crate::game::FROZEN_VIEW);
        assert_eq!(FLAGS.load(Ordering::Relaxed), 1 | (1 << 6));
        assert!(state.channels.is_empty());
        assert!(!state.tints(target.task, target.player));
        assert_eq!(state.mode(takeover, true), ZeusMode::Transfer);
        assert_eq!(state.mode(caster, true), ZeusMode::Transfer);
        assert_eq!(state.mode(other, true), ZeusMode::Stasis);
    }
}
