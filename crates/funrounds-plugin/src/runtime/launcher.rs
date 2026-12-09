// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{
    EngineAction, Runtime, grenade_factory,
    leases::{Lease, Resource},
    native_weapon_shot, set_target_attack_callback,
};
mod flight;
use crate::{
    RUNTIME, callbacks_active,
    effects::{
        self,
        weapon_rules::{AttackDeadline, PRIMARY},
    },
    engine_action_current,
    fault::{Fault, Mechanism},
    game::{LivePlayer, live_entity_pointer},
    imomoe_native_base as native,
    projectiles::forward,
    s2sdk,
};
pub(super) use flight::Flights;
#[cfg(test)]
pub(crate) use flight::ICE_SHELL;
pub(crate) use flight::{advance, precache};
use funrounds_core::{GrenadeKind, GrenadeLauncher, LauncherPayload, PlayerTask, WeaponSlot, item_id, weapon_slot};
use plugify::{Str, Vec3};
use rand::RngExt;

const WEAPON: &str = "CBasePlayerWeapon";
const SHOT_MASK: i32 = 0x1c_1003;
const PRIMARY_BUTTON: u64 = 1;
const PROJECTILE_MUZZLE_OFFSET: f32 = 24.0;
const COMMAND_SHOT_MAX_AGE_TICKS: i32 = 4;

fn payload_key(payload: LauncherPayload) -> &'static str {
    match payload {
        LauncherPayload::NativeShot { .. } => "launcher.native_shot",
        LauncherPayload::Ice { .. } => "launcher.ice",
        LauncherPayload::He { .. } => "launcher.he",
        LauncherPayload::Smoke { .. } => "launcher.smoke",
        LauncherPayload::Fire { .. } => "launcher.fire",
    }
}

#[derive(Default)]
pub(crate) struct Input {
    armed: Option<(i32, AttackDeadline)>,
    arm_generation: u64,
    command_shot: Option<(i32, Shot)>,
    inspect: Option<bool>,
    attack: Option<bool>,
    used: u16,
    ready: f32,
}

impl Input {
    pub(super) fn is_armed(&self) -> bool {
        self.armed.is_some()
    }

    pub(crate) fn deadline(&mut self, active: i32) -> Option<&mut AttackDeadline> {
        self.armed.as_mut().filter(|(weapon, _)| *weapon == active).map(|(_, deadline)| deadline)
    }

    pub(crate) fn is_clean(&self) -> bool {
        self.armed.is_none()
    }

    pub(crate) fn clear(&mut self) {
        self.command_shot = None;
        if let Some((weapon, mut deadline)) = self.armed.take() {
            deadline.restore(live_entity_pointer(weapon), PRIMARY);
        }
    }

    fn arm(&mut self, weapon: i32) {
        self.arm_generation = self.arm_generation.wrapping_add(1);
        self.armed = Some((weapon, AttackDeadline::default()));
    }

    fn hold_weapon_gate(&mut self) -> Option<i32> {
        let (weapon, deadline) = self.armed.as_mut()?;
        let ptr = live_entity_pointer(*weapon)?;
        let current = s2sdk::GetEntSchema2(ptr, &Str::from_str(WEAPON), &Str::from_str(PRIMARY), 0);
        deadline.block(ptr, PRIMARY, current);
        Some(*weapon)
    }

    fn input_edges(&mut self, inspect: bool, attack: bool) -> (bool, bool) {
        fn rising(state: &mut Option<bool>, down: bool) -> bool {
            state.replace(down) == Some(false) && down
        }
        (rising(&mut self.inspect, inspect), rising(&mut self.attack, attack))
    }

    fn expire_command_shot(&mut self, tick: i32) {
        if self
            .command_shot
            .is_some_and(|(queued, _)| !(0..=COMMAND_SHOT_MAX_AGE_TICKS).contains(&tick.saturating_sub(queued)))
        {
            self.command_shot = None;
        }
    }

    fn take_command_shot(&mut self, pawn: i32, tick: i32) -> Option<Shot> {
        self.expire_command_shot(tick);
        if self.command_shot.as_ref()?.1.source.pawn_handle != pawn {
            return None;
        }
        self.command_shot.take().map(|(_, shot)| shot)
    }
}

pub(crate) fn probe() -> crate::capability::Probe {
    let mut probe = super::chrono::stasis::inspect_probe();
    probe.schema(WEAPON, PRIMARY);
    probe.require(
        unsafe { effects::__s2sdk_GetWeaponItemDefinition }.is_some(),
        "import:GetWeaponItemDefinition",
    );
    crate::capability::imports!(probe; __s2sdk_GetClientButtons, __s2sdk_GetClientActiveWeapon, __s2sdk_GetEntityOwner,
        __s2sdk_GetEntityClassname, __s2sdk_GetClientEyePosition, __s2sdk_GetClientEyeAngles, __s2sdk_TraceLine,
        __s2sdk_GetEntSchema2, __s2sdk_SetEntSchema2, __s2sdk_IsValidEntHandle, __s2sdk_EntHandleToEntPointer, __s2sdk_EntPointerToEntHandle
    );
    probe
}

pub(super) fn flight_support() -> bool {
    crate::knife_trail::available() && flight::feedback_available()
}

#[derive(Clone, Copy)]
pub(crate) struct Shot {
    pub(super) task: PlayerTask,
    source: LivePlayer,
    weapon: i32,
    arm_generation: u64,
    payload: LauncherPayload,
    projectile_speed: f32,
    eye: Vec3,
    aim: Vec3,
}

fn active_weapon(source: LivePlayer) -> Option<i32> {
    let weapon = s2sdk::GetClientActiveWeapon(source.slot);
    live_entity_pointer(weapon)?;
    (s2sdk::GetEntityOwner(weapon) == source.pawn_handle).then_some(weapon)
}

fn mounted(weapon: i32, settings: &GrenadeLauncher) -> Option<i32> {
    let classname = s2sdk::GetEntityClassname(weapon);
    let definition = unsafe { effects::__s2sdk_GetWeaponItemDefinition }?;
    let name = effects::equipment::give_name_for_original(classname.as_str(), unsafe { definition(weapon) })?;
    let item = item_id(&name)?;
    (matches!(weapon_slot(item), Some(WeaponSlot::Primary | WeaponSlot::Secondary))
        && (settings.weapons.is_empty() || settings.weapons.iter().any(|id| id == item)))
    .then_some(weapon)
}

impl Runtime {
    pub(super) fn update_launcher(&mut self, now: f32, tick: i32) -> Vec<EngineAction> {
        if !super::active_combat_phase(self.controller.phase()) || !self.classic_round() || tick < 0 {
            return Vec::new();
        }
        let mut actions = Vec::new();
        let mut feedback = Vec::new();
        for effect in self.effects.values_mut() {
            effect.launcher.expire_command_shot(tick);
            let Some(settings) = effect.state.mechanisms.grenade_launcher.clone() else {
                if effect.launcher.is_armed() {
                    effect.disarm_launcher();
                }
                continue;
            };
            let slot = effect.identity.slot;
            if self.players.identity(slot) != Some(effect.identity) || effect.has_pending_loadout() {
                continue;
            }
            let Some(source) = LivePlayer::resolve(slot).filter(|p| {
                self.controllers.get(&slot) == Some(&p.controller_handle)
                    && p.pawn_handle as u32 == effect.identity.pawn_handle
                    && p.pawn_controller() == Some(p.controller_handle)
            }) else {
                continue;
            };
            let task = PlayerTask {
                player: effect.identity,
                round: effect.round,
            };
            let lease = Lease {
                task,
                resource: Resource::FireGate,
                owner: Mechanism::GrenadeLauncher,
            };
            let weapon = active_weapon(source);
            let may_use = effect
                .recipe_resource_owner(Resource::FireGate)
                .is_none_or(|owner| owner == Mechanism::GrenadeLauncher);
            let inspect = native::GetLookAtWeaponButtonState(source.pawn_handle);
            let inspect = if matches!(inspect, 0 | 1) {
                inspect == 1
            } else {
                effect.launcher.inspect.unwrap_or(false)
            };
            // At handoff, the SDK buttons may already have lost a held trigger.
            let attack = weapon
                .and_then(|weapon| self.weapon_charge.raw_attack(source, task, weapon))
                .unwrap_or_else(|| s2sdk::GetClientButtons(slot, 0) & PRIMARY_BUTTON != 0);
            let (toggle, fire) = effect.launcher.input_edges(inspect, attack);
            if effect.ice_frozen() {
                continue;
            }
            if let Some((armed, _)) = effect.launcher.armed
                && (!may_use || Some(armed) != weapon || toggle || (effect.launcher.used >= settings.shots_per_life && !attack))
            {
                effect.disarm_launcher();
                feedback.push((slot, "launcher.normal"));
                continue;
            }
            if toggle
                && may_use
                && effect.launcher.used < settings.shots_per_life
                && let Some(weapon) = weapon.and_then(|weapon| mounted(weapon, &settings))
            {
                // Return charge's weapon state before acquiring the launcher gate.
                if let Err(error) = self.weapon_charge.yield_fire_gate(slot, weapon) {
                    crate::logging::emit!(Warn, "grenade", "grenade_launcher slot={slot} weapon={weapon} charge handoff: {error}");
                    continue;
                }
                if effect.claim_recipe_resource(lease) {
                    effect.fire_rate().cancel();
                    effect.launcher.arm(weapon);
                    feedback.push((slot, "launcher.armed"));
                }
            }
            let Some(weapon) = effect.launcher.hold_weapon_gate() else { continue };
            if fire
                && !toggle
                && effect.launcher.command_shot.is_none()
                && now >= effect.launcher.ready
                && effect.launcher.used < settings.shots_per_life
            {
                let total: u64 = settings.payloads.iter().map(|p| u64::from(p.weight())).sum();
                let mut roll = self.rng.random_range(0..total);
                let payload = settings
                    .payloads
                    .iter()
                    .copied()
                    .find(|p| {
                        let weight = u64::from(p.weight());
                        if roll < weight {
                            true
                        } else {
                            roll -= weight;
                            false
                        }
                    })
                    .expect("validated payload distribution");
                let shot = Shot {
                    task,
                    source,
                    weapon,
                    arm_generation: effect.launcher.arm_generation,
                    payload,
                    projectile_speed: settings.projectile_speed,
                    eye: s2sdk::GetClientEyePosition(slot),
                    aim: s2sdk::GetClientEyeAngles(slot),
                };
                if matches!(payload, LauncherPayload::NativeShot { .. }) {
                    // Hitscan needs the matching engine command for lag compensation.
                    effect.launcher.command_shot = Some((tick, shot));
                } else {
                    actions.push(EngineAction::GrenadeLauncher(shot));
                }
            }
        }
        for (slot, key) in feedback {
            if self.diagnostics() {
                crate::logging::emit!(Debug, "grenade", "grenade_launcher={key} slot={slot}");
            }
            self.say(slot, key, &[]);
        }
        actions
    }

    pub(super) fn launcher_current(&self, shot: Shot) -> bool {
        self.combat_life_current(shot.task, shot.source)
            && self.effects.get(&shot.source.slot).is_some_and(|effect| {
                let launcher = &effect.launcher;
                effect
                    .state
                    .mechanisms
                    .grenade_launcher
                    .as_ref()
                    .is_some_and(|settings| launcher.used < settings.shots_per_life)
                    && effect.recipe_resource_owner(Resource::FireGate) == Some(Mechanism::GrenadeLauncher)
                    && launcher.arm_generation == shot.arm_generation
                    && launcher.armed.as_ref().map(|(weapon, _)| *weapon) == Some(shot.weapon)
            })
            && active_weapon(shot.source) == Some(shot.weapon)
    }

    pub(super) fn take_launcher_command(&mut self, slot: i32, pawn: i32, tick: i32) -> Option<Shot> {
        let shot = self.effects.get_mut(&slot)?.launcher.take_command_shot(pawn, tick)?;
        self.launcher_current(shot).then_some(shot)
    }

    fn launcher_spend(&mut self, shot: Shot) {
        if !self.launcher_current(shot) {
            return;
        }
        let Some(effect) = self.effects.get_mut(&shot.source.slot) else { return };
        let Some(settings) = &effect.state.mechanisms.grenade_launcher else {
            return;
        };
        let cooldown = settings.cooldown_seconds;
        let limit = settings.shots_per_life;
        let state = &mut effect.launcher;
        state.used += 1;
        state.ready = s2sdk::GetGameTime() + cooldown;
        let remaining = limit - state.used;
        if self.diagnostics() {
            crate::logging::emit!(
                Debug,
                "grenade",
                "grenade_launcher=fired slot={} weapon={} payload={} remaining={remaining}",
                shot.source.slot,
                shot.weapon,
                payload_key(shot.payload)
            );
        }
        self.say(shot.source.slot, payload_key(shot.payload), &[("remaining", &remaining.to_string())]);
    }
}

fn trace(source: LivePlayer, start: Vec3, end: Vec3) -> Option<(bool, i32)> {
    let (mut at, mut fraction, mut hit, mut entity, mut solid) = (Vec3::default(), f64::NAN, false, -1, false);
    let _ = s2sdk::TraceLine(
        &start,
        &end,
        SHOT_MASK,
        source.pawn_handle,
        &mut at,
        &mut fraction,
        &mut hit,
        &mut entity,
        &mut solid,
    );
    ((!solid) && (0.0..=1.0).contains(&fraction)).then_some((hit, if hit { entity } else { -1 }))
}

fn point(eye: Vec3, aim: Vec3, range: f32) -> Vec3 {
    let v = forward(aim);
    Vec3 {
        x: eye.x + v.x * range,
        y: eye.y + v.y * range,
        z: eye.z + v.z * range,
    }
}

pub(crate) fn execute(shot: Shot) {
    let action = EngineAction::GrenadeLauncher(shot);
    if !engine_action_current(&action) {
        return;
    }
    match shot.payload {
        LauncherPayload::He { .. } | LauncherPayload::Smoke { .. } | LauncherPayload::Fire { .. } => {
            let kind = shot.payload.native_grenade().expect("native payload");
            if !launch_native(shot, kind, &action) {
                return;
            }
        }
        LauncherPayload::NativeShot { weapon, .. } => {
            if trace(shot.source, shot.eye, point(shot.eye, shot.aim, 1.0)).is_none() {
                return;
            }
            if !native_weapon_shot::fire(shot.task, shot.source, weapon) {
                crate::logging::emit!(
                    Warn,
                    "grenade",
                    "grenade_launcher native shot rejected slot={} pawn={} weapon={}",
                    shot.source.slot,
                    shot.source.pawn_handle,
                    weapon.classname()
                );
                return;
            }
        }
        LauncherPayload::Ice { .. } => {
            // Flight owns the shot after this point; switching back to the gun
            // does not cancel an already launched payload.
            flight::launch(shot);
            return;
        }
    }
    if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|p| p.into_inner()).as_mut()
        && callbacks_active()
    {
        runtime.launcher_spend(shot);
    }
}

fn native_muzzle(source: LivePlayer, eye: Vec3, aim: Vec3) -> Option<Vec3> {
    let muzzle = point(eye, aim, PROJECTILE_MUZZLE_OFFSET);
    let (blocked, _) = trace(source, eye, muzzle)?;
    Some(if blocked { eye } else { muzzle })
}

fn launch_native(shot: Shot, kind: GrenadeKind, action: &EngineAction) -> bool {
    let Some(origin) = native_muzzle(shot.source, shot.eye, shot.aim) else {
        return false;
    };
    if !engine_action_current(action) {
        return false;
    }
    let forward = forward(shot.aim);
    let velocity = Vec3 {
        x: forward.x * shot.projectile_speed,
        y: forward.y * shot.projectile_speed,
        z: forward.z * shot.projectile_speed,
    };
    let handle = grenade_factory::create(kind, &origin, &velocity, shot.source.pawn_handle, false);
    if handle == -1 {
        crate::logging::emit!(
            Warn,
            "grenade",
            "grenade_launcher native spawn rejected slot={} pawn={} kind={kind:?}",
            shot.source.slot,
            shot.source.pawn_handle
        );
        return false;
    }
    crate::logging::emit!(
        Debug,
        "grenade",
        "grenade_launcher=projectile kind={kind:?} slot={} pawn={} handle={handle} origin={origin:?} velocity={:?}",
        shot.source.slot,
        shot.source.pawn_handle,
        s2sdk::GetEntityAbsVelocity(handle)
    );
    true
}

fn freeze(shot: Shot, target: LivePlayer, seconds: f32) {
    let mut guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
    let Some(runtime) = guard
        .as_mut()
        .filter(|r| callbacks_active() && r.combat_life_current(shot.task, shot.source))
    else {
        return;
    };
    match runtime.freeze_ice_target(target, s2sdk::GetGameTime() + seconds) {
        Ok(true) => {
            if runtime.diagnostics() {
                crate::logging::emit!(
                    Debug,
                    "grenade",
                    "grenade_launcher=frozen slot={} pawn={}",
                    target.slot,
                    target.pawn_handle
                );
            }
            runtime.say(target.slot, "launcher.frozen", &[]);
        }
        Ok(false) => {}
        Err(error) => crate::logging::emit!(
            Warn,
            "grenade",
            "grenade_launcher freeze slot={} pawn={}: {error}",
            target.slot,
            target.pawn_handle
        ),
    }
}

impl Runtime {
    pub(super) fn freeze_ice_target(&mut self, target: LivePlayer, until: f32) -> Result<bool, Fault> {
        let Some(task) = self.combat_task(target) else { return Ok(false) };
        if !self.combat_life_current(task, target) || self.stasis_targets(task, target) || self.chrono.owns_freeze(task, target) {
            return Ok(false);
        }
        let Some(effect) = self.effects.get_mut(&target.slot).filter(|effect| {
            effect.identity == task.player && effect.round == task.round && !effect.has_pending_loadout() && effect.can_freeze_with_ice()
        }) else {
            return Ok(false);
        };
        let no_scope = effect.state.mechanisms.no_scope.is_some();
        self.target_attack_callback_attempted = true;
        if !set_target_attack_callback(true) {
            return Err(Fault::operation_for_slot(
                "grenade_launcher.ice_gate",
                target.slot,
                "could not register the native attack input gate",
            ));
        }
        self.weapon_charge
            .yield_fire_gate(target.slot, s2sdk::GetClientActiveWeapon(target.slot))?;
        effect.freeze_with_ice(until, no_scope)
    }
}

#[cfg(test)]
mod tests {
    use super::{Input, LauncherPayload, LivePlayer, PlayerTask, Shot};
    use funrounds_core::v2::RoundController;
    use funrounds_core::{PlayerTracker, StockFirearm};
    use serde::{
        Deserialize,
        de::value::{Error, StrDeserializer},
    };

    #[test]
    fn inspect_and_attack_each_require_their_own_new_press() {
        let mut input = Input::default();
        assert_eq!(input.input_edges(true, true), (false, false));
        assert_eq!(input.input_edges(false, true), (false, false));
        assert_eq!(input.input_edges(true, true), (true, false));
        assert_eq!(input.input_edges(true, false), (false, false));
        assert_eq!(input.input_edges(true, true), (false, true));
        assert_eq!(input.input_edges(true, true), (false, false));
    }

    #[test]
    fn stock_grenade_muzzle_stays_in_front_of_a_close_enemy() {
        use super::{SHOT_MASK, Vec3, native_muzzle, s2sdk};
        use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
        static MASK: AtomicI32 = AtomicI32::new(0);
        static TRACE: AtomicI32 = AtomicI32::new(0);
        unsafe extern "C" fn trace(
            _: &Vec3,
            end: &Vec3,
            mask: i32,
            _: i32,
            at: &mut Vec3,
            fraction: &mut f64,
            hit: &mut bool,
            entity: &mut i32,
            solid: &mut bool,
        ) -> bool {
            let scenario = TRACE.load(Relaxed);
            MASK.store(mask, Relaxed);
            *hit = scenario == 1 && mask == SHOT_MASK;
            *solid = scenario == 2;
            *entity = if *hit { 99 } else { -1 };
            *fraction = match scenario {
                1 => 0.5,
                2 => 0.0,
                3 => f64::NAN,
                _ => 1.0,
            };
            *at = *end;
            *hit
        }
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let previous = unsafe {
            let previous = s2sdk::__s2sdk_TraceLine;
            s2sdk::__s2sdk_TraceLine = Some(trace);
            previous
        };
        let source = LivePlayer {
            slot: 2,
            controller_handle: 102,
            pawn_handle: 200,
        };
        let eye = Vec3::from([0.0, 0.0, 64.0]);
        let results = [0, 1, 2, 3].map(|scenario| {
            TRACE.store(scenario, Relaxed);
            native_muzzle(source, eye, Vec3::default())
        });
        unsafe {
            s2sdk::__s2sdk_TraceLine = previous;
        }
        assert_eq!(MASK.load(Relaxed), SHOT_MASK);
        assert_eq!(results, [Some([24.0, 0.0, 64.0].into()), Some(eye), None, None]);
    }

    #[test]
    fn native_shot_is_consumed_once_by_the_matching_pawn_and_never_replayed_after_a_gap() {
        let source = LivePlayer {
            slot: 2,
            controller_handle: 44,
            pawn_handle: 88,
        };
        let mut players = PlayerTracker::default();
        players.connect(source.slot);
        let shot = Shot {
            task: PlayerTask {
                player: players.spawn(source.slot, 1, source.pawn_handle as u32).unwrap(),
                round: RoundController::new(None, Default::default()).unwrap().generation(),
            },
            source,
            weapon: 222,
            arm_generation: 1,
            payload: LauncherPayload::NativeShot {
                weight: 1,
                weapon: StockFirearm::deserialize(StrDeserializer::<Error>::new("nova")).unwrap(),
            },
            projectile_speed: 1000.0,
            eye: Default::default(),
            aim: Default::default(),
        };
        let mut input = Input {
            command_shot: Some((100, shot)),
            ..Input::default()
        };
        assert!(input.take_command_shot(90, 101).is_none());
        assert!(input.take_command_shot(88, 102).is_some());
        assert!(input.take_command_shot(88, 102).is_none());

        input.command_shot = Some((120, shot));
        assert!(input.take_command_shot(88, 128).is_none());
        assert!(input.command_shot.is_none());
    }
}
