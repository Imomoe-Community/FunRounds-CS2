// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{EngineAction, EventCapabilities, Fault, Mechanism, Runtime, knife_strike::enemies, shooting};
use crate::{
    damage::{self, Damage, InternalDamageContext, NativeDamageCall},
    effects::equipment::is_knife_classname,
    game::{DamagePlayers, LivePlayer},
    imomoe_native_base, s2sdk, sounds,
};
use funrounds_core::{Capabilities, KnifeBulletParry, ParryFumble, PlayerTask};
use plugify::Vec3;
use rand::{Rng, RngExt};
use std::collections::HashMap;

const PRIMARY_ATTACK: u64 = 1;
const SECONDARY_ATTACK: u64 = 1 << 11;
// SourceSDK MASK_SHOT: solid, hitbox, window, player, NPC and debris.
const MASK_SHOT: i32 = 0x1c_1003;
const ZERO: Vec3 = Vec3 { x: 0.0, y: 0.0, z: 0.0 };

#[derive(Default)]
pub(super) struct State {
    guards: HashMap<i32, Guard>,
    batches: Vec<Batch>,
}

impl State {
    pub(super) fn retire(&mut self, slots: &[i32]) {
        self.guards.retain(|slot, _| !slots.contains(slot));
        self.batches.retain(|batch| !slots.contains(&batch.defender.1.slot));
    }

    fn record(&mut self, pellet: Pellet, settings: KnifeBulletParry, view_yaw: impl FnOnce() -> f32, decide: impl FnOnce() -> Outcome) -> bool {
        let batch = self
            .batches
            .iter_mut()
            .find(|batch| batch.shot == pellet.shot && batch.defender.0 == pellet.defender.0);
        let result = if let Some(batch) = batch {
            if !pellet.covered(settings, batch.yaw) {
                return false;
            }
            &mut batch.result
        } else {
            let yaw = view_yaw();
            if !pellet.covered(settings, yaw) {
                return false;
            }
            self.batches.push(Batch {
                shot: pellet.shot,
                defender: pellet.defender,
                yaw,
                result: decide(),
            });
            &mut self.batches.last_mut().unwrap().result
        };
        match result {
            Outcome::Disarm(_) => {
                self.guards.remove(&pellet.defender.1.slot);
                false
            }
            Outcome::Deflect(returned) => {
                returned.damage += pellet.damage;
                true
            }
            _ => true,
        }
    }
}

#[derive(Clone, Copy)]
struct Guard {
    task: PlayerTask,
    player: LivePlayer,
    phase: GuardPhase,
}

#[derive(Clone, Copy)]
enum GuardPhase {
    Swing { knife: i32, started: f32, blocked: bool },
    Recovery { until: f32 },
}

impl Guard {
    fn advance(&mut self, settings: KnifeBulletParry, now: f32, switched: impl FnOnce(i32) -> bool) -> (bool, bool) {
        match self.phase {
            GuardPhase::Recovery { until } => (now < until, false),
            GuardPhase::Swing { knife, started, blocked } => {
                let expires = started + settings.window_seconds;
                if now < expires {
                    return (!switched(knife), false);
                }
                if !blocked && let Some(ParryFumble::EmptySwingRecovery { recovery_seconds }) = settings.fumble {
                    let until = expires + recovery_seconds;
                    if now < until {
                        self.phase = GuardPhase::Recovery { until };
                        return (true, true);
                    }
                }
                (false, false)
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Shot {
    shooter: PlayerTask,
    weapon: i32,
    tick: i32,
}

#[derive(Clone, Copy)]
struct Pellet {
    shot: Shot,
    defender: (PlayerTask, LivePlayer),
    source: f32,
    now: f32,
    started: f32,
    damage: f32,
}

impl Pellet {
    fn covered(self, settings: KnifeBulletParry, yaw: f32) -> bool {
        settings.covers(self.now, self.started, yaw, self.source)
    }
}

struct Batch {
    shot: Shot,
    defender: (PlayerTask, LivePlayer),
    yaw: f32,
    result: Outcome,
}

pub(crate) struct Action {
    defender: (PlayerTask, LivePlayer),
    result: Outcome,
}

impl Action {
    pub(super) fn involves(&self, slots: &[i32]) -> bool {
        slots.contains(&self.defender.1.slot)
    }
}

enum Outcome {
    Block,
    Deflect(Return),
    Disarm(i32),
    Recovery,
}

struct Return {
    shooter: (PlayerTask, LivePlayer),
    start: Vec3,
    end: Vec3,
    weapon: Option<String>,
    damage: f32,
    scale: f32,
}

pub(super) fn probe(events: &EventCapabilities, caps: &mut Capabilities, reasons: &mut Vec<String>) {
    let mut probe = crate::capability::Probe::default();
    probe.require(
        events.weapon_fire && events.item_equip && events.damage && events.combat_events,
        "weapon_fire/item_equip/player damage/lifecycle",
    );
    probe.require(
        unsafe { imomoe_native_base::__imomoe_native_base_GetCurrentDirectFirearmSourceBearing }.is_some(),
        "native:direct firearm bearing",
    );
    probe.include(crate::game::bot_takeover_probe());
    crate::capability::imports!(probe; __s2sdk_GetClientButtons, __s2sdk_GetClientActiveWeapon,
        __s2sdk_GetClientEyeAngles, __s2sdk_GetEntityOwner, __s2sdk_GetEntityClassname, __s2sdk_GetGameTime);
    probe.require(shooting::teammates_are_friendly().is_ok(), "convar:mp_teammates_are_enemies");
    caps.knife_bullet_parry = probe.record("knife_bullet_parry", reasons);

    let mut deflect = crate::capability::Probe::default();
    deflect.require(damage::reflection_available(), "import:TakeEntityDamageWithWeapon");
    deflect.require(damage::damage_frame_token_available(), "import:GetCurrentDamageFrameToken");
    crate::capability::imports!(deflect; __s2sdk_TraceLine, __s2sdk_GetEntityEyePosition);
    caps.knife_parry_deflect = deflect.record("knife_bullet_parry.deflect", reasons);
    // Only modes selecting disarm require this import; no drop is attempted at startup.
    caps.knife_parry_disarm = unsafe { s2sdk::__s2sdk_DropWeapon }.is_some();
}

fn equipped_knife(player: LivePlayer, knife: i32) -> bool {
    s2sdk::GetClientActiveWeapon(player.slot) == knife && owned_weapon(player, knife)
}

fn owned_weapon(player: LivePlayer, weapon: i32) -> bool {
    s2sdk::IsValidEntHandle(weapon) && s2sdk::GetEntityOwner(weapon) == player.pawn_handle
}

fn roll(rng: &mut impl Rng, chance: u8) -> bool {
    rng.random_ratio(u32::from(chance), 100)
}

impl Runtime {
    fn knife_bullet_parry(&self, slot: i32) -> Option<KnifeBulletParry> {
        if !self.effects_ready
            || !self.controller.enabled()
            || !super::active_combat_phase(self.controller.phase())
            || !self.controller.capabilities().knife_bullet_parry
        {
            return None;
        }
        self.life_state(slot)?.mechanisms.knife_bullet_parry
    }

    fn advance_parry_guard(&mut self, slot: i32, settings: KnifeBulletParry, now: f32, equipped_event: bool) {
        let Some(guard) = self.combat.parry.guards.get_mut(&slot) else { return };
        let player = guard.player;
        let (keep, entered_recovery) = guard.advance(settings, now, |knife| equipped_event || !equipped_knife(player, knife));
        if entered_recovery {
            self.engine_actions.push(EngineAction::KnifeParry(Action {
                defender: (guard.task, guard.player),
                result: Outcome::Recovery,
            }));
        }
        if !keep {
            self.combat.parry.guards.remove(&slot);
        }
    }

    pub(super) fn parry_item_equip(&mut self, slot: i32) {
        if let Some(settings) = self.knife_bullet_parry(slot) {
            self.advance_parry_guard(slot, settings, s2sdk::GetGameTime(), true);
        }
    }

    pub(super) fn record_primary_knife_swing(&mut self, slot: i32) {
        let Some(settings) = self.knife_bullet_parry(slot) else { return };
        let Some(player) = LivePlayer::resolve(slot).filter(|player| player.pawn_controller().is_some()) else {
            return;
        };
        let Some(task) = self.combat_task(player) else { return };
        // A native weapon_fire authenticates the swing, even on a miss.
        if s2sdk::GetClientButtons(slot, 0) & (PRIMARY_ATTACK | SECONDARY_ATTACK) != PRIMARY_ATTACK || self.blocks_target_attack(player.pawn_handle) {
            return;
        }
        let knife = s2sdk::GetClientActiveWeapon(slot);
        if !owned_weapon(player, knife) || !is_knife_classname(s2sdk::GetEntityClassname(knife).as_str()) {
            return;
        }
        let now = s2sdk::GetGameTime();
        if !now.is_finite() {
            return;
        }
        if self.combat.parry.guards.get(&slot).is_some_and(|guard| guard.task != task) {
            self.combat.parry.guards.remove(&slot);
        }
        self.advance_parry_guard(slot, settings, now, false);
        if self
            .combat
            .parry
            .guards
            .get(&slot)
            .is_some_and(|guard| matches!(guard.phase, GuardPhase::Recovery { .. }))
        {
            return;
        }
        self.combat.parry.guards.insert(
            slot,
            Guard {
                task,
                player,
                phase: GuardPhase::Swing {
                    knife,
                    started: now,
                    blocked: false,
                },
            },
        );
        if self.diagnostics() {
            crate::logging::emit!(
                Debug,
                "combat",
                "knife_bullet_parry swing slot={slot} knife={knife} tick={}",
                s2sdk::GetGameTickCount()
            );
        }
    }

    pub(crate) fn blocks_knife_parried_bullet(&mut self, damage: &Damage, players: &DamagePlayers, incoming: f32) -> bool {
        let (Some(defender), Some(shooter)) = (players.victim, players.attacker) else {
            return false;
        };
        let Some(settings) = self.knife_bullet_parry(defender.slot) else {
            return false;
        };
        let Some(guard) = self.combat.parry.guards.get(&defender.slot).copied() else {
            return false;
        };
        let GuardPhase::Swing { knife, started, .. } = guard.phase else {
            return false;
        };
        if !damage.is_native_firearm() || damage::inside_internal_damage() || !incoming.is_finite() || incoming <= 0.0 {
            return false;
        }
        let source = imomoe_native_base::GetCurrentDirectFirearmSourceBearing();
        let weapon = damage.weapon;
        if !source.is_finite() || !enemies(defender, shooter) || !owned_weapon(shooter, weapon) {
            return false;
        }
        if !self.combat_life_current(guard.task, defender) || !equipped_knife(defender, knife) {
            self.parry_item_equip(defender.slot);
            return false;
        }
        let Some(shooter_task) = self.combat_task(shooter).filter(|task| self.combat_life_current(*task, shooter)) else {
            return false;
        };
        let shot = Shot {
            shooter: shooter_task,
            weapon,
            tick: s2sdk::GetGameTickCount(),
        };
        let now = s2sdk::GetGameTime();
        let pellet = Pellet {
            shot,
            defender: (guard.task, defender),
            source,
            now,
            started,
            damage: incoming,
        };
        let rng = &mut self.rng;
        let blocked = self.combat.parry.record(
            pellet,
            settings,
            || s2sdk::GetClientEyeAngles(defender.slot).y,
            || {
                if matches!(settings.fumble, Some(ParryFumble::Disarm { chance_percent }) if roll(rng, chance_percent)) {
                    return Outcome::Disarm(knife);
                }
                if let Some(deflect) = settings.deflect
                    && now < started + deflect.precision_seconds
                    && roll(rng, deflect.chance_percent)
                {
                    return Outcome::Deflect(Return {
                        shooter: (shot.shooter, shooter),
                        start: s2sdk::GetEntityEyePosition(defender.pawn_handle),
                        end: s2sdk::GetEntityEyePosition(shooter.pawn_handle),
                        weapon: damage::event_weapon(Some(s2sdk::GetEntityClassname(weapon).as_str())),
                        damage: 0.0,
                        scale: deflect.damage_scale,
                    });
                }
                Outcome::Block
            },
        );
        if blocked {
            self.combat.parry.guards.get_mut(&defender.slot).unwrap().phase = GuardPhase::Swing {
                knife,
                started,
                blocked: true,
            };
        }
        blocked
    }

    pub(super) fn collect_knife_parry(&mut self, now: f32, tick: i32, actions: &mut Vec<EngineAction>) {
        if !self.demands("knife_bullet_parry") {
            self.combat.parry = State::default();
            return;
        }
        self.combat
            .parry
            .guards
            .retain(|slot, guard| self.players.identity(*slot) == Some(guard.task.player));
        for slot in self.combat.parry.guards.keys().copied().collect::<Vec<_>>() {
            if let Some(settings) = self.knife_bullet_parry(slot) {
                self.advance_parry_guard(slot, settings, now, false);
            } else {
                self.combat.parry.guards.remove(&slot);
            }
        }
        // Keep all pellets in the same tick together even if update runs more than once.
        actions.extend(self.combat.parry.batches.extract_if(.., |batch| batch.shot.tick < tick).map(|batch| {
            EngineAction::KnifeParry(Action {
                defender: batch.defender,
                result: batch.result,
            })
        }));
    }

    pub(super) fn knife_parry_action_current(&self, action: &Action) -> bool {
        self.knife_bullet_parry(action.defender.1.slot).is_some() && self.combat_life_current(action.defender.0, action.defender.1)
    }
}

impl Return {
    fn clear_path(&self, defender: LivePlayer) -> bool {
        if ![self.start.x, self.start.y, self.start.z, self.end.x, self.end.y, self.end.z]
            .into_iter()
            .all(f32::is_finite)
        {
            return false;
        }
        let (mut position, mut fraction, mut hit, mut entity, mut solid) = (ZERO, f64::NAN, false, -1, false);
        s2sdk::TraceLine(
            &self.start,
            &self.end,
            MASK_SHOT,
            defender.pawn_handle,
            &mut position,
            &mut fraction,
            &mut hit,
            &mut entity,
            &mut solid,
        ) && hit
            && !solid
            && (0.0..=1.0).contains(&fraction)
            && entity == self.shooter.1.pawn_handle
    }

    fn execute(&self, defender: LivePlayer) -> Result<bool, Fault> {
        let amount = self.damage * self.scale;
        if !amount.is_finite() || amount <= 0.0 || !self.clear_path(defender) {
            return Ok(false);
        }
        let shooter = self.shooter.1;
        damage::with_parry_return(
            InternalDamageContext {
                victim: shooter.pawn_handle,
                attacker: defender.pawn_handle,
                inflictor: defender.pawn_handle,
                weapon: -1,
                victim_slot: shooter.slot,
                attacker_slot: defender.slot,
                headshot: false,
                check_protection: true,
                suppress_lifesteal: true,
                random_heal: None,
                death_weapon: self.weapon.clone(),
            },
            || {
                damage::apply_native_damage(
                    NativeDamageCall {
                        victim: shooter.pawn_handle,
                        attacker: defender.pawn_handle,
                        inflictor: defender.pawn_handle,
                        weapon: -1,
                        amount,
                        force: &ZERO,
                        position: &self.end,
                        damage_type: damage::DMG_BULLET,
                        skip_plugin_rules: true,
                    },
                    Mechanism::ParryReturn,
                    "native parry return damage rejected",
                )
            },
        )?;
        Ok(true)
    }
}

pub(crate) fn execute(action: Action) {
    if !crate::callbacks_active() {
        return;
    }
    let defender = action.defender.1;
    let (diagnostics, return_current) = {
        let guard = crate::RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(runtime) = guard.as_ref().filter(|runtime| runtime.knife_parry_action_current(&action)) else {
            return;
        };
        (
            runtime.diagnostics(),
            matches!(&action.result, Outcome::Deflect(returned)
            if runtime.combat_life_current(returned.shooter.0, returned.shooter.1) && enemies(defender, returned.shooter.1)),
        )
    };
    let (key, cue) = match action.result {
        Outcome::Disarm(knife) if equipped_knife(defender, knife) => {
            s2sdk::DropWeapon(defender.slot, knife, &ZERO, &ZERO);
            // The engine may deny a drop; describe what actually happened.
            let key = if owned_weapon(defender, knife) { "parry.fumble" } else { "parry.disarm" };
            (key, sounds::PARRY_FUMBLE)
        }
        Outcome::Disarm(_) => ("parry.fumble", sounds::PARRY_FUMBLE),
        Outcome::Recovery => ("parry.recovery", sounds::PARRY_FUMBLE),
        Outcome::Deflect(returned) if return_current => match returned.execute(defender) {
            Ok(true) => ("parry.deflect", sounds::PARRY_DEFLECT),
            Ok(false) => ("parry.block", sounds::PARRY_BLOCK),
            Err(error) => {
                if let Some(runtime) = crate::RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
                    runtime.handle_fault(error);
                }
                ("parry.block", sounds::PARRY_BLOCK)
            }
        },
        Outcome::Deflect(_) | Outcome::Block => ("parry.block", sounds::PARRY_BLOCK),
    };
    if diagnostics {
        crate::logging::emit!(Debug, "combat", "knife_bullet_parry result={key} slot={}", defender.slot);
    }
    let text = crate::RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .filter(|runtime| {
            runtime.players.identity(defender.slot) == Some(action.defender.0.player) && LivePlayer::resolve(defender.slot) == Some(defender)
        })
        .map(|runtime| runtime.text(defender.slot, key, &[]));
    if let Some(text) = text {
        crate::i18n::send_chat(defender.slot, &text);
        sounds::tactical(cue, defender.pawn_handle, 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicI32, Ordering};

    fn life(slot: i32) -> (PlayerTask, LivePlayer) {
        let round = funrounds_core::v2::RoundController::new(None, Capabilities::default())
            .unwrap()
            .generation();
        let mut players = funrounds_core::PlayerTracker::default();
        players.connect(slot);
        let pawn_handle = 0x20000 + slot;
        let player = players.spawn(slot, 1, pawn_handle as u32).unwrap();
        (
            PlayerTask { round, player },
            LivePlayer {
                slot,
                pawn_handle,
                controller_handle: slot + 64,
            },
        )
    }

    fn settings() -> KnifeBulletParry {
        KnifeBulletParry {
            window_seconds: 0.125,
            half_angle_degrees: 55.0,
            deflect: None,
            fumble: Some(ParryFumble::EmptySwingRecovery { recovery_seconds: 0.25 }),
        }
    }

    #[test]
    fn one_decision_per_shooter_weapon_tick_and_defender_with_only_front_pellets_summed() {
        let shooter = life(1);
        let defender = life(2);
        let first = Pellet {
            shot: Shot {
                shooter: shooter.0,
                weapon: 0x31000,
                tick: 42,
            },
            defender,
            source: 25.0,
            now: 1.0,
            started: 1.0,
            damage: 12.0,
        };
        let mut state = State::default();
        let settings = settings();
        // Off-angle contacts don't consume the shot's decision.
        assert!(!state.record(Pellet { source: 90.0, ..first }, settings, || 0.0, || panic!("side pellet rolled")));
        assert!(state.record(
            first,
            settings,
            || 0.0,
            || Outcome::Deflect(Return {
                shooter,
                start: ZERO,
                end: ZERO,
                weapon: Some("nova".into()),
                damage: 0.0,
                scale: 0.5,
            })
        ));
        assert!(state.record(
            Pellet { damage: 7.0, ..first },
            settings,
            || panic!("yaw resampled"),
            || panic!("rerolled")
        ));
        assert!(!state.record(
            Pellet { source: 90.0, ..first },
            settings,
            || panic!("yaw resampled"),
            || panic!("rerolled")
        ));
        let Outcome::Deflect(returned) = &state.batches[0].result else {
            panic!("missing deflect")
        };
        assert_eq!(returned.damage * returned.scale, 9.5);

        let second = Pellet {
            shot: Shot { tick: 43, ..first.shot },
            ..first
        };
        assert!(!state.record(second, settings, || 0.0, || Outcome::Disarm(34)));
        assert!(!state.record(second, settings, || panic!("yaw resampled"), || panic!("rerolled on disarm")));
        assert!(state.record(Pellet { defender: life(3), ..first }, settings, || 0.0, || Outcome::Block));
        assert!(state.record(
            Pellet {
                shot: Shot {
                    weapon: 0x41000,
                    ..first.shot
                },
                ..first
            },
            settings,
            || 0.0,
            || Outcome::Block
        ));
        assert!(state.record(
            Pellet {
                shot: Shot {
                    shooter: life(4).0,
                    ..first.shot
                },
                ..first
            },
            settings,
            || 0.0,
            || Outcome::Block
        ));
    }

    #[test]
    fn only_a_naturally_expired_empty_swing_enters_recovery_and_switching_does_not_cancel_it() {
        let (task, player) = life(1);
        let mut guard = Guard {
            task,
            player,
            phase: GuardPhase::Swing {
                knife: 43,
                started: 1.0,
                blocked: false,
            },
        };
        let mut cancelled = guard;
        let settings = settings();
        assert_eq!(cancelled.advance(settings, 1.10, |_| true), (false, false));
        assert_eq!(guard.advance(settings, 1.125, |_| true), (true, true));
        assert_eq!(guard.advance(settings, 1.25, |_| true), (true, false));
        assert_eq!(guard.advance(settings, 1.375, |_| true), (false, false));
        let mut blocked = Guard {
            phase: GuardPhase::Swing {
                knife: 43,
                started: 1.0,
                blocked: true,
            },
            ..guard
        };
        assert_eq!(blocked.advance(settings, 1.125, |_| false), (false, false));
    }

    #[test]
    fn return_requires_the_original_shooter_to_be_the_first_trace_hit() {
        static TRACE: AtomicI32 = AtomicI32::new(0);
        #[allow(clippy::too_many_arguments)]
        unsafe extern "C" fn trace(
            _: &Vec3,
            _: &Vec3,
            _: i32,
            _: i32,
            _: &mut Vec3,
            fraction: &mut f64,
            hit: &mut bool,
            entity: &mut i32,
            solid: &mut bool,
        ) -> bool {
            let result = TRACE.load(Ordering::Relaxed);
            *hit = result != 0;
            *entity = if result == 2 { 0x20003 } else { 0x20001 };
            *solid = result == 3;
            *fraction = if *hit { 0.5 } else { 1.0 };
            *hit
        }
        struct Reset(Option<s2sdk::_TraceLine>);
        impl Drop for Reset {
            fn drop(&mut self) {
                unsafe { s2sdk::__s2sdk_TraceLine = self.0 };
            }
        }
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _reset = Reset(unsafe { s2sdk::__s2sdk_TraceLine });
        unsafe { s2sdk::__s2sdk_TraceLine = Some(trace) };
        let returned = Return {
            shooter: life(1),
            start: ZERO,
            end: Vec3 { x: 100.0, ..ZERO },
            weapon: None,
            damage: 10.0,
            scale: 1.0,
        };
        for (code, expected) in [(0, false), (1, true), (2, false), (3, false)] {
            TRACE.store(code, Ordering::Relaxed);
            assert_eq!(returned.clear_path(life(2).1), expected, "trace={code}");
        }
    }
}
