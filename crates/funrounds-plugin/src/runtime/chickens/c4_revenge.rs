// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{Action, EngineAction, Runtime};
use crate::{
    chicken_entities, damage,
    effects::{chicken_pose, disguise},
    fault::Mechanism,
    game::{self, LivePlayer, engine_removal_acknowledged},
    s2sdk,
};
use funrounds_core::{ChickenRevengeC4, Phase, PlayerTask, RoundGeneration};
use plugify::{Str, Vec3};
use std::cell::Cell;

const WEAPON: &str = "chicken";
const DETECTION_INTERVAL: f32 = 1.0;
// Give the late native observer one retry after freeze ends.
const POPULATION_GRACE: f32 = 1.0;
const USE_DISTANCE: f32 = 80.0;
const MODEL_PICK_RADIUS: f32 = 9.0;

pub(crate) fn precache() {
    s2sdk::Precache(&Str::from_str(chicken_entities::C4_MODEL));
}

fn probe(damage_hook_ready: bool, reasons: &mut Vec<String>) -> bool {
    let mut probe = super::super::spatial_transfer::probe();
    crate::capability::imports!(probe;
        __s2sdk_GetEntityModel, __s2sdk_SetEntityModel, __s2sdk_GetEntityParent,
        __s2sdk_GetEntityAngRotation, __s2sdk_SetEntityParent, __s2sdk_SetEntityLocalOrigin);
    probe.schema("CCollisionProperty", "m_nSolidType");
    probe.require(
        damage_hook_ready && damage::reflection_available() && damage::damage_frame_token_available(),
        "native:attributed revenge damage",
    );
    probe.record("chicken_revenge_c4", reasons)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pair {
    body: i32,
    prop: i32,
    round: RoundGeneration,
}

impl Pair {
    fn has(self, handle: i32) -> bool {
        handle == self.body || handle == self.prop
    }

    fn alive(self) -> bool {
        !engine_removal_acknowledged(self.prop)
            && !engine_removal_acknowledged(self.body)
            && chicken_entities::health(self.body).is_some_and(|(hp, state)| hp > 0 && state == 0)
            && s2sdk::GetEntityParent(self.prop) == self.body
    }
}

#[derive(Default)]
pub(super) struct State {
    pub(super) damage_hook_ready: bool,
    supported: Option<bool>,
    pub(super) planned: Option<RoundGeneration>,
    running_wait_until: Option<f32>,
    active: Vec<Pair>,
    retiring: Vec<i32>,
    next_scan: f32,
}

impl State {
    pub(super) fn target(&self, handle: i32, round: RoundGeneration) -> Option<Pair> {
        self.active.iter().copied().find(|pair| pair.round == round && pair.has(handle))
    }

    pub(super) fn protects(&self, handle: i32) -> bool {
        self.active.iter().any(|pair| pair.has(handle)) || self.retiring.contains(&handle)
    }

    fn retire(&mut self, pair: Pair) -> bool {
        let Some(index) = self.active.iter().position(|active| *active == pair) else {
            return false;
        };
        self.active.swap_remove(index);
        self.retiring.extend([pair.prop, pair.body]);
        true
    }

    pub(super) fn clear_round(&mut self) {
        for pair in self.active.drain(..) {
            self.retiring.extend([pair.prop, pair.body]);
        }
        self.planned = None;
        self.running_wait_until = None;
        self.next_scan = 0.0;
    }

    pub(super) fn discard_map(&mut self) {
        self.active.clear();
        self.retiring.clear();
        self.supported = None;
        self.planned = None;
        self.running_wait_until = None;
        self.next_scan = 0.0;
    }

    pub(super) fn take_cleanup(&mut self) -> Vec<i32> {
        // A delete-marked handle still resolves until the engine flushes it.
        // Keep it out of ordinary chicken discovery until it is truly gone.
        self.retiring.retain(|handle| s2sdk::IsValidEntHandle(*handle));
        self.retiring
            .iter()
            .copied()
            .filter(|handle| !engine_removal_acknowledged(*handle))
            .collect()
    }

    pub(super) fn is_clean(&self) -> bool {
        self.active.is_empty() && self.retiring.iter().copied().all(engine_removal_acknowledged)
    }

    /// A decorative prop is SOLID_NONE and never wins the native selector.
    /// Use the closest aimed part of an owned pair only when that selector
    /// did not commit a different entity (door, hostage, ordinary chicken).
    fn aimed_pair(&self, player: LivePlayer, round: RoundGeneration) -> Option<(Pair, &'static str)> {
        let eyes = s2sdk::GetClientEyePosition(player.slot);
        let ray = crate::projectiles::forward(s2sdk::GetClientEyeAngles(player.slot));
        self.active
            .iter()
            .copied()
            .filter(|pair| pair.round == round && pair.alive())
            .flat_map(|pair| {
                let mut body = s2sdk::GetEntityAbsOrigin(pair.body);
                body.z += 6.0;
                [(pair, body, "aim_body"), (pair, s2sdk::GetEntityAbsOrigin(pair.prop), "aim_prop")]
            })
            .filter_map(|(pair, at, part)| ray_pick(eyes, ray, at).map(|(miss, depth)| (pair, at, part, miss, depth)))
            .filter(|(pair, at, ..)| super::super::spatial_transfer::visible_use_point(player, eyes, *at, [pair.body, pair.prop]))
            .min_by(|a, b| a.3.total_cmp(&b.3).then(a.4.total_cmp(&b.4)))
            .map(|(pair, _, part, ..)| (pair, part))
    }
}

fn ray_pick(eyes: Vec3, ray: Vec3, point: Vec3) -> Option<(f32, f32)> {
    let offset = Vec3 {
        x: point.x - eyes.x,
        y: point.y - eyes.y,
        z: point.z - eyes.z,
    };
    let depth = offset.x * ray.x + offset.y * ray.y + offset.z * ray.z;
    let miss = length_squared(Vec3 {
        x: offset.x - ray.x * depth,
        y: offset.y - ray.y * depth,
        z: offset.z - ray.z * depth,
    });
    ((0.0..=USE_DISTANCE).contains(&depth) && miss <= MODEL_PICK_RADIUS * MODEL_PICK_RADIUS).then_some((miss, depth))
}

fn length_squared(at: Vec3) -> f32 {
    at.x * at.x + at.y * at.y + at.z * at.z
}

fn distance_squared(left: Vec3, right: Vec3) -> f32 {
    length_squared(Vec3 {
        x: left.x - right.x,
        y: left.y - right.y,
        z: left.z - right.z,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    Use,
    Range,
}

impl Trigger {
    fn selects(self, config: ChickenRevengeC4, measure: impl FnOnce() -> (u32, f32)) -> bool {
        match self {
            Self::Use => true,
            Self::Range => {
                let (grudge, distance_squared) = measure();
                config.reaches(grudge, distance_squared)
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    pub(super) task: PlayerTask,
    player: LivePlayer,
    pair: Pair,
    trigger: Trigger,
}

impl Runtime {
    pub(super) fn refresh_c4_revenge_support(&mut self) {
        let state = &mut self.ordinary_chickens.revenge_c4;
        if state.supported.is_some()
            || !self.use_target_hook_ready
            || !matches!(self.controller.phase(), Phase::Preparing | Phase::Running)
            || self
                .controller
                .config()
                .and_then(|config| config.chicken)
                .is_none_or(|chicken| chicken.revenge.c4.is_none())
        {
            return;
        }
        self.capability_reasons.retain(|reason| !reason.starts_with("chicken_revenge_c4:"));
        state.supported = Some(probe(state.damage_hook_ready, &mut self.capability_reasons));
    }

    pub(super) fn c4_revenge_population_pending(&mut self, round: RoundGeneration) -> bool {
        let phase = self.controller.phase();
        let state = &mut self.ordinary_chickens.revenge_c4;
        if !matches!(phase, Phase::Preparing | Phase::Running)
            || state.planned == Some(round)
            || state.supported == Some(false)
            || self.controller.config().and_then(|config| config.chicken?.revenge.c4).is_none()
        {
            return false;
        }
        let still_waiting = if self.use_target_hook_ready {
            !crate::CHICKEN_FOLLOW_BLOCK_ACTIVE.load(std::sync::atomic::Ordering::Acquire)
                && !crate::CHICKEN_FOLLOW_BLOCK_FAILURE_REPORTED.load(std::sync::atomic::Ordering::Acquire)
        } else {
            crate::use_target_native_imports_available() && !self.use_target_hook_requested
        };
        if !still_waiting {
            return false;
        }
        if phase == Phase::Preparing {
            return true;
        }
        let now = s2sdk::GetGameTime();
        if now < *state.running_wait_until.get_or_insert(now + POPULATION_GRACE) {
            return true;
        }
        // Do not spawn C4 separately if the observer becomes ready after this batch.
        state.planned = Some(round);
        false
    }

    pub(super) fn c4_revenge_settings(&self) -> Option<ChickenRevengeC4> {
        if !self.ordinary_chickens.ready
            || self.ordinary_chickens.revenge_c4.supported != Some(true)
            || !self.use_target_hook_ready
            || !crate::CHICKEN_FOLLOW_BLOCK_ACTIVE.load(std::sync::atomic::Ordering::Acquire)
            || !self.classic_enabled()
            || !matches!(self.controller.phase(), Phase::Preparing | Phase::Running)
            || !self.ordinary_chickens_enabled()
        {
            return None;
        }
        self.controller.config()?.chicken?.revenge.c4
    }

    fn c4_revenge_trigger_settings(&self) -> Option<ChickenRevengeC4> {
        if self.controller.phase() != Phase::Running {
            return None;
        }
        self.c4_revenge_settings()
    }

    pub(super) fn c4_revenge_spawn_current(&self, round: RoundGeneration) -> bool {
        self.controller.generation() == round
            && self
                .c4_revenge_settings()
                .is_some_and(|config| self.ordinary_chickens.revenge_c4.active.len() < usize::from(config.max_alive))
    }

    /// Returns true when the target belongs to this ecology, even if E is
    /// already held or retirement has begun. Such a target is never food.
    pub(super) fn observe_c4_revenge_use(&mut self, task: PlayerTask, player: LivePlayer, target: i32) -> bool {
        let state = &self.ordinary_chickens.revenge_c4;
        if self.c4_revenge_trigger_settings().is_none() {
            return state.protects(target);
        }
        let selected = match state.target(target, task.round) {
            Some(pair) => Some((pair, if pair.body == target { "native_body" } else { "native_prop" })),
            None if target == -1 && !state.active.is_empty() => state.aimed_pair(player, task.round),
            None => None,
        };
        let Some((pair, part)) = selected else { return state.protects(target) };
        if !pair.alive() {
            return true;
        }
        if super::use_button_rising_edge(&mut self.ordinary_chickens.use_buttons, task.player, true) {
            self.mark_chicken_target_claimed(task.player, s2sdk::GetGameTickCount(), target);
            self.engine_actions.push(EngineAction::Chicken(Action::RevengeC4(Hit {
                task,
                player,
                pair,
                trigger: Trigger::Use,
            })));
            if self.diagnostics() {
                crate::logging::emit!(
                    Debug,
                    "chicken",
                    "chicken_revenge_c4 use slot={} part={part} target={target} body={} prop={}",
                    player.slot,
                    pair.body,
                    pair.prop
                );
            }
        }
        true
    }

    pub(super) fn poll_c4_revenge(&mut self, actions: &mut Vec<EngineAction>) {
        let settings = self.c4_revenge_settings();
        let running = self.controller.phase() == Phase::Running;
        let state = &mut self.ordinary_chickens.revenge_c4;
        let Some(config) = settings else {
            if !state.active.is_empty() {
                state.clear_round();
            }
            return;
        };
        if !running {
            return;
        }
        let now = s2sdk::GetGameTime();
        if state.active.is_empty() || now < state.next_scan {
            return;
        }
        state.next_scan = now + DETECTION_INTERVAL;
        let round = self.controller.generation();
        for pair in state.active.clone() {
            if pair.round != round || !pair.alive() {
                self.ordinary_chickens.revenge_c4.retire(pair);
                continue;
            }
            let at = s2sdk::GetEntityAbsOrigin(pair.body);
            let nearest = (0..s2sdk::GetMaxClients())
                .filter_map(|slot| {
                    let player = LivePlayer::resolve(slot)?;
                    player.pawn_controller()?;
                    let task = self.combat_task(player)?;
                    let grudge = self.chickens.grudge(task.player, &self.players);
                    let distance = distance_squared(at, s2sdk::GetClientAbsOrigin(slot));
                    config.reaches(grudge, distance).then_some((task, player, distance))
                })
                .min_by(|a, b| a.2.total_cmp(&b.2));
            if let Some((task, player, _)) = nearest {
                actions.push(EngineAction::Chicken(Action::RevengeC4(Hit {
                    task,
                    player,
                    pair,
                    trigger: Trigger::Range,
                })));
            }
        }
    }

    pub(super) fn c4_revenge_hit_current(&self, hit: Hit) -> bool {
        let Some(config) = self.c4_revenge_trigger_settings() else {
            return false;
        };
        self.controller.generation() == hit.task.round
            && self.ordinary_chickens.revenge_c4.target(hit.pair.body, hit.task.round) == Some(hit.pair)
            && hit.pair.alive()
            && LivePlayer::resolve(hit.player.slot) == Some(hit.player)
            && hit.player.pawn_controller().is_some()
            && self.combat_task(hit.player) == Some(hit.task)
            && hit.trigger.selects(config, || {
                (
                    self.chickens.grudge(hit.task.player, &self.players),
                    distance_squared(s2sdk::GetEntityAbsOrigin(hit.pair.body), s2sdk::GetClientAbsOrigin(hit.player.slot)),
                )
            })
    }

    pub(super) fn trigger_c4_revenge_use(&mut self, hit: Hit) -> Option<funrounds_core::ChickenBlastConfig> {
        let config = self.c4_revenge_trigger_settings()?;
        let radius = self.controller.config()?.chicken?.risk_blast.radius;
        if !self.ordinary_chickens.revenge_c4.retire(hit.pair) {
            return None;
        }
        let player = game::player_name(hit.player.slot);
        self.broadcast("chicken.announce.c4_use_blast", &[("player", &player)]);
        if self.diagnostics() {
            crate::logging::emit!(
                Debug,
                "chicken",
                "chicken_revenge_c4 use_blast slot={} damage={} radius={} body={} prop={}",
                hit.player.slot,
                config.damage,
                radius,
                hit.pair.body,
                hit.pair.prop
            );
        }
        Some(funrounds_core::ChickenBlastConfig {
            damage: config.damage,
            radius,
        })
    }

    pub(in crate::runtime) fn observe_c4_revenge_death(&mut self, victim: i32, attacker: i32) {
        let Some(hit) = ACTIVE_HIT.get() else { return };
        if hit.player.slot == victim
            && self.players.identity(victim) == Some(hit.task.player)
            && self.controllers.get(&victim) == Some(&hit.player.controller_handle)
            && LivePlayer::resolve_present(victim) == Some(hit.player)
            && damage::internal_damage_death_weapon(victim, attacker).as_deref() == Some(WEAPON)
        {
            ACTIVE_HIT.set(None);
            // A terminal hit can emit round_end before player_death; in that case
            // the pair has already moved to the same retirement queue.
            self.ordinary_chickens.revenge_c4.retire(hit.pair);
            let before = self.chickens.grudge(hit.task.player, &self.players);
            self.chickens.forgive_revenge(hit.task.player, &self.players);
            let after = self.chickens.grudge(hit.task.player, &self.players);
            crate::sounds::tactical("funrounds.tactical.c4_revenge_retire", hit.player.pawn_handle, 0.0);
            let player = game::player_name(victim);
            self.broadcast("chicken.announce.revenge_kill", &[("player", &player)]);
            if self.diagnostics() {
                crate::logging::emit!(
                    Debug,
                    "chicken",
                    "chicken_revenge_c4 killed reason={:?} slot={victim} grudge={before}->{after} body={} prop={}",
                    hit.trigger,
                    hit.pair.body,
                    hit.pair.prop
                );
            }
        }
    }
}

fn with_runtime<T>(f: impl FnOnce(&mut Runtime) -> T) -> Option<T> {
    crate::RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut().map(f)
}

pub(super) fn spawn(round: RoundGeneration, origin: Vec3) {
    let current = || with_runtime(|runtime| runtime.on_game_thread() && runtime.c4_revenge_spawn_current(round)).unwrap_or(false);
    if !crate::callbacks_active() || !current() {
        return;
    }
    let body = match chicken_entities::spawn_with_damageability(origin, false) {
        Ok(body) => body,
        Err(error) => {
            crate::logging::emit!(Warn, "chicken", "chicken_revenge_c4 spawn failed: {error}");
            return;
        }
    };
    if !super::placement::clear(origin, body) {
        chicken_entities::remove(body);
        return;
    }
    let mut handles = vec![body];
    let result = (|| {
        let prop = disguise::create_prop()?;
        handles.insert(0, prop);
        chicken_pose::setup_c4_back_prop(prop, body, current)?;
        Ok::<_, crate::fault::Fault>(Pair { body, prop, round })
    })();
    if let Ok(pair) = result.as_ref()
        && with_runtime(|runtime| {
            if !runtime.c4_revenge_spawn_current(round) {
                return false;
            }
            runtime.ordinary_chickens.revenge_c4.active.push(*pair);
            crate::sounds::tactical("funrounds.tactical.c4_revenge_spawn", pair.body, 0.0);
            runtime.broadcast("chicken.c4_spawned", &[]);
            if runtime.diagnostics() {
                crate::logging::emit!(Debug, "chicken", "chicken_revenge_c4 spawned body={} prop={}", pair.body, pair.prop);
            }
            true
        })
        .unwrap_or(false)
    {
        return;
    }
    if let Err(error) = result
        && error.scope != crate::fault::Scope::Cancelled
    {
        crate::logging::emit!(Warn, "chicken", "chicken_revenge_c4 attachment failed: {error}");
    }
    handles.iter().copied().for_each(chicken_entities::remove);
    with_runtime(|runtime| runtime.ordinary_chickens.revenge_c4.retiring.extend(handles));
}

thread_local! {
    static ACTIVE_HIT: Cell<Option<Hit>> = const { Cell::new(None) };
}

struct HitGuard(Option<Hit>);

impl Drop for HitGuard {
    fn drop(&mut self) {
        ACTIVE_HIT.set(self.0.take());
    }
}

pub(super) fn hit(hit: Hit) {
    let valid = || crate::engine_action_current(&EngineAction::Chicken(Action::RevengeC4(hit)));
    if !valid() {
        return;
    }
    let slot = hit.player.slot;
    let source = hit.pair.body;
    match hit.trigger {
        Trigger::Use => {
            let Some(blast_config) = with_runtime(|runtime| runtime.trigger_c4_revenge_use(hit)).flatten() else {
                return;
            };
            let origin = chicken_entities::position(source).unwrap_or_else(|| s2sdk::GetClientAbsOrigin(slot));
            match chicken_entities::prepare_explosion(source, None, origin, blast_config, chicken_entities::BlastInflictor::Source) {
                Ok((effect, credited)) => {
                    let mut sound_source = effect;
                    if let Ok(Some(particle)) = crate::suicide::spawn_blast_feedback_at(source, origin, chicken_entities::EXPLOSION_PARTICLE) {
                        if with_runtime(|runtime| runtime.track_suicide_feedback(particle, s2sdk::GetGameTime())).unwrap_or(false) {
                            sound_source = particle;
                        } else {
                            crate::suicide::remove_feedback(particle);
                        }
                    }
                    if crate::callbacks_active() {
                        crate::sounds::tactical("funrounds.tactical.c4_revenge_explosion", sound_source, blast_config.radius);
                    }
                    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        chicken_entities::detonate_blast(effect, source, credited);
                    }))
                    .is_err()
                    {
                        crate::contain_failure("C4 revenge chicken use explosion panic contained");
                    }
                    chicken_entities::remove(effect);
                }
                Err(error) => crate::logging::emit!(Warn, "chicken", "chicken_revenge_c4 use explosion failed: {error}"),
            }
        }
        Trigger::Range => {
            let Some(config) = with_runtime(|runtime| runtime.c4_revenge_trigger_settings()).flatten() else {
                return;
            };
            let at = s2sdk::GetClientAbsOrigin(slot);
            // Presentation uses only a particle and sound. The damage below is targeted,
            // not a game-rules bomb explosion or a radius hit on innocent players.
            if let Ok(Some(effect)) = crate::suicide::spawn_blast_feedback_at(source, at, chicken_entities::EXPLOSION_PARTICLE)
                && !with_runtime(|runtime| runtime.track_suicide_feedback(effect, s2sdk::GetGameTime())).unwrap_or(false)
            {
                crate::suicide::remove_feedback(effect);
            }
            if !valid() {
                return;
            }
            crate::sounds::tactical("funrounds.tactical.c4_revenge_explosion", hit.player.pawn_handle, 480.0);
            let _mark = HitGuard(ACTIVE_HIT.replace(Some(hit)));
            let result = damage::with_internal_damage_context(
                damage::InternalDamageContext {
                    victim: hit.player.pawn_handle,
                    attacker: source,
                    inflictor: source,
                    weapon: -1,
                    victim_slot: slot,
                    attacker_slot: -1,
                    headshot: false,
                    check_protection: true,
                    suppress_lifesteal: true,
                    random_heal: None,
                    death_weapon: Some(WEAPON.into()),
                },
                || {
                    damage::apply_native_damage(
                        damage::NativeDamageCall {
                            victim: hit.player.pawn_handle,
                            inflictor: source,
                            attacker: source,
                            force: &Vec3::default(),
                            position: &at,
                            amount: config.damage,
                            damage_type: damage::DMG_BLAST,
                            weapon: -1,
                            skip_plugin_rules: true,
                        },
                        Mechanism::ChickenEating,
                        "C4 chicken revenge damage rejected",
                    )
                },
            );
            match result {
                Ok(applied) if applied > 0 && ACTIVE_HIT.get().is_some() => {
                    with_runtime(|runtime| runtime.broadcast("chicken.announce.pursuit", &[("player", &game::player_name(slot))]));
                }
                Err(error) => crate::logging::emit!(Warn, "chicken", "chicken_revenge_c4 damage failed: {error}"),
                Ok(_) => {}
            }
        }
    }
    // The death/use path only queues retirement; the engine still owns the
    // chicken pointer until its native damage/explosion call has returned.
    let remove = with_runtime(|runtime| runtime.ordinary_chickens.revenge_c4.take_cleanup()).unwrap_or_default();
    remove.into_iter().for_each(chicken_entities::remove);
}

#[cfg(test)]
mod tests {
    use super::*;
    use funrounds_core::v2::RoundController;

    #[test]
    fn chickens_plan_together_in_freeze_and_c4_announces_a_nonlethal_hit_in_running() {
        use crate::imomoe_native_base as native;
        use std::sync::atomic::Ordering;

        unsafe extern "C" fn find(previous: i32, class: &Str) -> i32 {
            if class.as_str() != "info_deathmatch_spawn" {
                return -1;
            }
            match previous {
                -1 => 600,
                600 => 601,
                601 => 602,
                _ => -1,
            }
        }
        unsafe extern "C" fn valid(handle: i32) -> bool {
            matches!(handle, 102 | 200 | 500 | 501 | 600..=602)
        }
        unsafe extern "C" fn origin(handle: i32) -> Vec3 {
            Vec3 {
                x: if (600..=602).contains(&handle) {
                    (handle - 599) as f32 * 640.0
                } else {
                    0.0
                },
                y: 0.0,
                z: 32.0,
            }
        }
        unsafe extern "C" fn parent(_: i32) -> i32 {
            500
        }
        unsafe extern "C" fn support() -> bool {
            false
        }
        unsafe extern "C" fn hook(_: native::UseTargetCallback) -> bool {
            true
        }
        unsafe extern "C" fn deny_particle(_: &Str) -> i32 {
            -1
        }
        unsafe extern "C" fn nonlethal_damage(_: i32, _: i32, _: i32, _: &Vec3, _: &Vec3, _: f32, _: i32, _: i32, _: bool) -> i32 {
            25
        }

        let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
        crate::runtime::tests::with_owned_feedback_config(
            r#"{"chicken":{"spawn":{"per_player":1,"minimum":1},"revenge":{"enabled":true,"c4":{}}},
                "modes":[{"id":"chickens","enabled":true,"name":"Chickens","description":"Freeze-time population"}]}"#,
            "chickens",
            |mut runtime, take_chat| {
                let _ground = crate::runtime::chickens::placement::mock_ground_traces();
                let old_follow = crate::CHICKEN_FOLLOW_BLOCK_ACTIVE.swap(true, Ordering::AcqRel);
                let previous = unsafe {
                    (
                        std::ptr::replace(&raw mut s2sdk::__s2sdk_FindEntityByClassname, Some(find)),
                        std::ptr::replace(&raw mut s2sdk::__s2sdk_IsValidEntHandle, Some(valid)),
                        std::ptr::replace(&raw mut s2sdk::__s2sdk_GetEntityAbsOrigin, Some(origin)),
                        std::ptr::replace(&raw mut s2sdk::__s2sdk_GetClientAbsOrigin, Some(origin)),
                        std::ptr::replace(&raw mut s2sdk::__s2sdk_GetEntityParent, Some(parent)),
                        std::ptr::replace(&raw mut s2sdk::__s2sdk_CreateEntityByName, Some(deny_particle)),
                        std::ptr::replace(&raw mut native::__imomoe_native_base_TakeEntityDamageWithWeapon, Some(nonlethal_damage)),
                        std::ptr::replace(&raw mut native::__imomoe_native_base_HasUseTargetSupport, Some(support)),
                        std::ptr::replace(&raw mut native::__imomoe_native_base_HookUseTarget, Some(hook)),
                        std::ptr::replace(&raw mut native::__imomoe_native_base_UnhookUseTarget, Some(hook)),
                    )
                };

                let key = runtime.controller.round_key(2);
                assert!(runtime.controller.start_round(key, false, &mut runtime.rng));
                assert_eq!(runtime.controller.phase(), Phase::Preparing);
                // The observer may still be waiting for its first live pawn probe.
                runtime.use_target_hook_requested = false;
                runtime.use_target_hook_ready = false;
                runtime.queue_chicken_population();
                assert!(runtime.engine_actions.is_empty());
                assert!(runtime.ordinary_chickens.spawn_round.is_none());
                runtime.ordinary_chickens.revenge_c4.supported = Some(true);
                runtime.chicken_use_hook_ready();
                runtime.queue_chicken_population();

                let points: Vec<_> = runtime
                    .engine_actions
                    .drain(..)
                    .filter_map(|action| match action {
                        EngineAction::Chicken(Action::Spawn { origin, .. }) => Some((false, origin)),
                        EngineAction::Chicken(Action::SpawnRevengeC4 { origin, .. }) => Some((true, origin)),
                        _ => None,
                    })
                    .collect();
                assert_eq!(points.len(), 2);
                assert_ne!(points[0].0, points[1].0);
                assert!(points.iter().all(|(_, point)| point.x >= 0.0 && point.z == 4.0));
                assert!((points[0].1.x - points[1].1.x).hypot(points[0].1.y - points[1].1.y) >= 256.0);

                let round = runtime.controller.generation();
                assert!(runtime.c4_revenge_spawn_current(round));
                let pair = Pair { body: 500, prop: 501, round };
                runtime.ordinary_chickens.revenge_c4.active.push(pair);
                let player = LivePlayer::resolve(2).unwrap();
                let task = runtime.combat_task(player).unwrap();
                for _ in 0..3 {
                    runtime.chickens.record_chicken_harm(task.player, &runtime.players);
                }
                let mut scan = Vec::new();
                runtime.poll_c4_revenge(&mut scan);
                assert!(scan.is_empty());
                assert_eq!(runtime.ordinary_chickens.revenge_c4.target(pair.body, round), Some(pair));
                assert!(runtime.observe_c4_revenge_use(task, player, pair.body));
                assert!(runtime.engine_actions.is_empty());
                assert!(!runtime.c4_revenge_hit_current(Hit {
                    task,
                    player,
                    pair,
                    trigger: Trigger::Use
                }));

                assert!(runtime.controller.freeze_end(key));
                runtime.poll_c4_revenge(&mut scan);
                assert!(matches!(scan.as_slice(), [EngineAction::Chicken(Action::RevengeC4(hit))] if runtime.c4_revenge_hit_current(*hit)));
                assert!(runtime.observe_c4_revenge_use(task, player, pair.body));
                assert!(
                    matches!(runtime.engine_actions.as_slice(), [EngineAction::Chicken(Action::RevengeC4(hit))] if runtime.c4_revenge_hit_current(*hit))
                );

                let [EngineAction::Chicken(Action::RevengeC4(pursuit))] = scan.as_slice() else {
                    unreachable!()
                };
                let active = crate::ACTIVE.swap(true, Ordering::AcqRel);
                let panic = crate::PANIC_PENDING.swap(false, Ordering::AcqRel);
                assert!(crate::RUNTIME.lock().unwrap().replace(runtime).is_none());
                hit(*pursuit);
                let mut runtime = crate::RUNTIME.lock().unwrap().take().unwrap();
                crate::ACTIVE.store(active, Ordering::Release);
                crate::PANIC_PENDING.store(panic, Ordering::Release);
                assert_eq!(
                    take_chat(),
                    [crate::i18n::plain_text(&runtime.text(
                        player.slot,
                        "chicken.announce.pursuit",
                        &[("player", "#2")]
                    ))]
                );
                assert_eq!(runtime.chickens.grudge(task.player, &runtime.players), 3);
                assert_eq!(runtime.ordinary_chickens.revenge_c4.target(pair.body, round), Some(pair));

                // Next round: a provider with available symbols can keep reporting
                // not-ready. Do not suppress ordinary chickens or spawn C4 separately.
                runtime.engine_actions.clear();
                runtime.ordinary_chickens.revenge_c4.clear_round();
                runtime.use_target_hook_ready = false;
                let key = runtime.controller.round_key(3);
                assert!(runtime.controller.start_round(key, false, &mut runtime.rng));
                assert!(runtime.controller.freeze_end(key));
                runtime.queue_chicken_population();
                assert!(runtime.engine_actions.is_empty());
                runtime.ordinary_chickens.revenge_c4.running_wait_until = Some(s2sdk::GetGameTime());
                runtime.queue_chicken_population();
                assert!(matches!(runtime.engine_actions.as_slice(), [EngineAction::Chicken(Action::Spawn { .. })]));
                runtime.engine_actions.clear();
                runtime.chicken_use_hook_ready();
                runtime.queue_chicken_population();
                assert!(runtime.engine_actions.is_empty());

                unsafe {
                    (
                        s2sdk::__s2sdk_FindEntityByClassname,
                        s2sdk::__s2sdk_IsValidEntHandle,
                        s2sdk::__s2sdk_GetEntityAbsOrigin,
                        s2sdk::__s2sdk_GetClientAbsOrigin,
                        s2sdk::__s2sdk_GetEntityParent,
                        s2sdk::__s2sdk_CreateEntityByName,
                        native::__imomoe_native_base_TakeEntityDamageWithWeapon,
                        native::__imomoe_native_base_HasUseTargetSupport,
                        native::__imomoe_native_base_HookUseTarget,
                        native::__imomoe_native_base_UnhookUseTarget,
                    ) = previous;
                }
                crate::CHICKEN_FOLLOW_BLOCK_ACTIVE.store(old_follow, Ordering::Release);
            },
        );
    }

    #[test]
    fn full_handles_route_both_parts_and_protect_the_pair_until_removal() {
        let round = RoundController::new(None, Default::default()).unwrap().generation();
        let pair = Pair {
            body: 0x1001,
            prop: 0x1002,
            round,
        };
        let mut state = State {
            active: vec![pair],
            ..State::default()
        };
        assert_eq!(state.target(pair.body, round), Some(pair));
        assert_eq!(state.target(pair.prop, round), Some(pair));
        for handle in [pair.body, pair.prop] {
            assert!(state.protects(handle));
        }
        for reused in [0x2001, 0x2002] {
            assert!(!state.protects(reused));
            assert!(state.target(reused, round).is_none());
        }
        assert!(state.retire(pair));
        assert_eq!(state.retiring, [pair.prop, pair.body]);
        assert!(state.target(pair.prop, round).is_none());
        assert!(state.protects(pair.body));
    }

    #[test]
    fn use_ignores_grudge_and_range_but_passive_revenge_requires_both() {
        let config = ChickenRevengeC4::default();
        assert!(Trigger::Use.selects(config, || panic!("E must not run the passive threshold")));
        let radius_squared = config.radius * config.radius;
        assert!(!Trigger::Range.selects(config, || (config.grudge - 1, 0.0)));
        assert!(!Trigger::Range.selects(config, || (config.grudge, radius_squared + 1.0)));
        assert!(Trigger::Range.selects(config, || (config.grudge, radius_squared)));
    }

    #[test]
    fn only_the_matching_native_death_announces_retirement_and_grudge_reduction() {
        unsafe extern "C" fn frame() -> u64 {
            1
        }

        crate::runtime::tests::with_feedback_scene(|runtime, take_chat| {
            let player = LivePlayer::resolve(2).unwrap();
            let task = runtime.combat_task(player).unwrap();
            let pair = Pair {
                body: 500,
                prop: 501,
                round: task.round,
            };
            runtime.ordinary_chickens.revenge_c4.active.push(pair);
            runtime.chickens.record_chicken_harm(task.player, &runtime.players);
            runtime.chickens.record_chicken_harm(task.player, &runtime.players);
            let _guard = HitGuard(ACTIVE_HIT.replace(Some(Hit {
                task,
                player,
                pair,
                trigger: Trigger::Range,
            })));
            runtime.observe_c4_revenge_death(player.slot, -1);
            assert!(take_chat().is_empty());

            let previous_frame = unsafe {
                let previous = crate::imomoe_native_base::__imomoe_native_base_GetCurrentDamageFrameToken;
                crate::imomoe_native_base::__imomoe_native_base_GetCurrentDamageFrameToken = Some(frame);
                previous
            };
            damage::with_internal_damage_context(
                damage::InternalDamageContext {
                    victim: player.pawn_handle,
                    attacker: pair.body,
                    inflictor: pair.body,
                    weapon: -1,
                    victim_slot: player.slot,
                    attacker_slot: -1,
                    headshot: false,
                    check_protection: true,
                    suppress_lifesteal: true,
                    random_heal: None,
                    death_weapon: Some(WEAPON.into()),
                },
                || {
                    let damage = damage::Damage {
                        victim: player.pawn_handle,
                        attacker: pair.body,
                        inflictor: pair.body,
                        weapon_kind: 0,
                        hit_group: 0,
                        traced_head: false,
                        amount: 100.0,
                        damage_type: damage::DMG_BLAST,
                        weapon: -1,
                        weapon_class: None,
                        skip_plugin_rules: true,
                    };
                    assert_eq!(damage::apply_internal_damage(&damage, &mut false, || false), Some(0));
                    runtime.observe_c4_revenge_death(player.slot, -1);
                    runtime.observe_c4_revenge_death(player.slot, -1);
                },
            );
            unsafe {
                crate::imomoe_native_base::__imomoe_native_base_GetCurrentDamageFrameToken = previous_frame;
            }
            assert_eq!(
                take_chat(),
                [crate::i18n::plain_text(&runtime.text(
                    player.slot,
                    "chicken.announce.revenge_kill",
                    &[("player", "#2")]
                ))]
            );
            assert_eq!(runtime.chickens.grudge(task.player, &runtime.players), 1);
            assert!(runtime.ordinary_chickens.revenge_c4.active.is_empty());
            assert_eq!(runtime.ordinary_chickens.revenge_c4.retiring, [pair.prop, pair.body]);
        });
    }

    #[test]
    fn use_retires_chicken_without_pursuit_or_grudge_reduction() {
        crate::runtime::tests::with_feedback_scene(|runtime, take_chat| {
            let config = funrounds_core::v2::Config::parse(
                r#"{"schema_version":2,"chicken":{"spawn":{"per_player":1,"minimum":1},"risk_blast":{"damage":2000.0,"radius":850.0},"revenge":{"enabled":true,"c4":{"damage":250.0}}},"modes":[{"id":"c4","name":"C4","description":"C4","enabled":true,"world":{"ordinary_chickens":true}}]}"#,
            )
            .unwrap();
            runtime.controller = RoundController::new(Some(config), runtime.controller.capabilities()).unwrap();
            let old_follow = crate::CHICKEN_FOLLOW_BLOCK_ACTIVE.swap(true, std::sync::atomic::Ordering::Release);
            runtime.ordinary_chickens.ready = true;
            runtime.use_target_hook_ready = true;
            runtime.ordinary_chickens.revenge_c4.supported = Some(true);
            let key = runtime.controller.round_key(2);
            assert!(runtime.controller.start_round(key, false, &mut runtime.rng));
            assert!(runtime.controller.freeze_end(key));

            let player = LivePlayer::resolve(2).unwrap();
            let task = runtime.combat_task(player).unwrap();
            let pair = Pair {
                body: 500,
                prop: 501,
                round: task.round,
            };
            runtime.ordinary_chickens.revenge_c4.active.push(pair);
            runtime.chickens.record_chicken_harm(task.player, &runtime.players);
            runtime.chickens.record_chicken_harm(task.player, &runtime.players);

            let blast = runtime
                .trigger_c4_revenge_use(Hit {
                    task,
                    player,
                    pair,
                    trigger: Trigger::Use,
                })
                .expect("running use trigger should retire pair and emit blast config");
            assert_eq!(blast.damage, 250.0);
            assert_eq!(blast.radius, 850.0);
            assert_eq!(
                take_chat(),
                [crate::i18n::plain_text(&runtime.text(
                    player.slot,
                    "chicken.announce.c4_use_blast",
                    &[("player", "#2")]
                ))]
            );
            assert_eq!(runtime.chickens.grudge(task.player, &runtime.players), 2);
            assert!(runtime.ordinary_chickens.revenge_c4.active.is_empty());
            assert_eq!(runtime.ordinary_chickens.revenge_c4.retiring, [pair.prop, pair.body]);
            assert!(ACTIVE_HIT.get().is_none());

            crate::CHICKEN_FOLLOW_BLOCK_ACTIVE.store(old_follow, std::sync::atomic::Ordering::Release);
        });
    }

    #[test]
    fn decorative_use_ray_is_limited_to_the_aim_and_nearby_pair() {
        let eye = Vec3::default();
        let ray = Vec3 { x: 1.0, ..Vec3::default() };
        assert!(ray_pick(eye, ray, Vec3 { x: 50.0, ..Vec3::default() }).is_some());
        assert!(ray_pick(eye, ray, Vec3 { x: -4.0, ..Vec3::default() }).is_none());
        assert!(ray_pick(eye, ray, Vec3 { x: 100.0, ..Vec3::default() }).is_none());
        assert!(ray_pick(eye, ray, Vec3 { x: 50.0, z: 15.0, y: 0.0 }).is_none());
    }
}
