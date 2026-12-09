// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use funrounds_core::{GrenadeTerminal, RandomGrenadeFuseChoice, resolve_grenade_terminal};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Plan {
    pub(super) choice: RandomGrenadeFuseChoice,
    pub(super) started_at: f64,
    pub(super) deadline: f64,
    pub(super) guidance_first: bool,
    pub(super) dud_after_landing_seconds: f32,
}

#[derive(Clone)]
pub(super) struct State {
    deadline: f64,
    last_update: f64,
    guidance_paused: Option<bool>,
    resume_native: bool,
    landed_at: Option<f64>,
    extension_considered: bool,
    first_extension_base: Option<f64>,
    native_hold: Option<u64>,
    extension_pending: bool,
    terminal: Option<RandomGrenadeFuseActionKind>,
}

impl State {
    pub(super) fn resume_clock(&mut self) {
        self.guidance_paused = Some(false);
    }

    pub(super) fn release_guidance_hold(&mut self) {
        self.resume_native = true;
    }

    pub(super) fn new(plan: Plan) -> Self {
        Self {
            deadline: plan.deadline,
            last_update: plan.started_at,
            guidance_paused: None,
            resume_native: false,
            landed_at: None,
            extension_considered: false,
            first_extension_base: None,
            native_hold: None,
            extension_pending: false,
            terminal: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RandomGrenadeFuseAction {
    source: Source,
    handle: i32,
    deadline: f64,
    previous_deadline: f64,
    kind: RandomGrenadeFuseActionKind,
    map_epoch: u64,
    immediate: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RandomGrenadeFuseActionKind {
    AdjustDeadline { guidance_hold: bool },
    Hold,
    Detonate,
    ConvertToDud,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct RandomFuseRelease {
    pub(crate) map_epoch: u64,
    handle: i32,
    kind: GrenadeKind,
}

impl Grenade {
    pub(super) fn take_native_hold(&mut self, handle: i32) -> Option<RandomFuseRelease> {
        Some(RandomFuseRelease {
            map_epoch: self.random_fuse.as_mut()?.native_hold.take()?,
            handle,
            kind: self.source.kind,
        })
    }
}

pub(super) enum NativeHold {
    Release = 0,
    Acquire = 1,
    Discard = 2,
}

pub(super) fn set_native_hold(handle: i32, kind: GrenadeKind, operation: NativeHold) -> Result<(), Fault> {
    let setter = unsafe { crate::imomoe_native_base::__imomoe_native_base_SetGrenadeDetonationHold };
    if setter.is_some_and(|set| unsafe { set(handle, typed_grenade_kind(kind), operation as i32) }) {
        Ok(())
    } else {
        Err(Fault::mechanism(
            Mechanism::RandomGrenadeFuse,
            "native grenade fuse hold operation failed",
        ))
    }
}

pub(crate) fn execute_random_fuse_release(action: RandomFuseRelease) -> Result<(), Fault> {
    set_native_hold(action.handle, action.kind, NativeHold::Release)
}

fn advance_random_fuse_deadline(deadline: f64, previous: f64, now: f64, pause: bool) -> Option<f64> {
    if !deadline.is_finite() || !previous.is_finite() || !now.is_finite() || now < previous {
        return None;
    }
    let adjusted = if pause { deadline + (now - previous) } else { deadline };
    adjusted.is_finite().then_some(adjusted)
}

impl Runtime {
    pub(super) fn random_fuse_active(&self) -> bool {
        self.classic_round()
            && active_combat_phase(self.controller.phase())
            && self.controller.capabilities().random_grenade_fuse
            && self
                .controller
                .current_mode()
                .is_some_and(|mode| mode.world.random_grenade_fuse.is_some())
    }

    pub(super) fn random_fuse_current(&self, source: Source) -> bool {
        source.random_grenade_fuse.is_some() && source.task.round == self.controller.generation() && self.random_fuse_active()
    }

    pub(super) fn random_he_has_ready_priority(&self, source: Source, handle: i32, plan: Plan) -> Result<bool, &'static str> {
        let mode = self.controller.current_mode();
        if let Some(settings) = mode
            .and_then(|mode| mode.world.proximity_fuse.as_ref())
            .filter(|settings| settings.grenades.contains(&source.kind) && settings.delay_seconds == 0.0)
        {
            for slot in 0..s2sdk::GetMaxClients() {
                let Some(target) = LivePlayer::resolve(slot) else { continue };
                if self.combat_task(target).is_some() && qualifies(source.player, target, source.kind, handle, settings.radius)? {
                    return Ok(true);
                }
            }
        }
        if plan.guidance_first
            && let Some(settings) = mode.and_then(|mode| mode.world.grenade_guidance)
            && self.grenade_guidance_active()
            && settings.grenades.contains(source.kind)
            && self.select_grenade_guidance_target(source, handle, settings)?.is_some()
        {
            return Ok(true);
        }
        Ok(false)
    }

    pub(super) fn random_fuse_extension(
        &self,
        grenade: &mut Grenade,
        handle: i32,
        now: f32,
        immediate: bool,
        hold_deadline: Option<f64>,
    ) -> Option<EngineAction> {
        let fuse = grenade.random_fuse.as_mut()?;
        if fuse.extension_pending || grenade.claimed || !now.is_finite() {
            return None;
        }
        if !uses_schema_deadline(grenade.source.kind) {
            if fuse.extension_considered {
                return None;
            }
            fuse.extension_pending = true;
            return Some(EngineAction::RandomGrenadeFuse(RandomGrenadeFuseAction {
                source: grenade.source,
                handle,
                deadline: fuse.deadline,
                previous_deadline: 0.0,
                kind: RandomGrenadeFuseActionKind::Hold,
                map_epoch: self.world_item_epoch(),
                immediate,
            }));
        }
        let previous = grenade_detonate_deadline(handle);
        if !previous.is_finite() {
            return None;
        }
        let lease = grenade
            .guidance_fuse
            .filter(|lease| lease.confirmed && same_fuse_deadline(previous, lease.held_deadline));
        let resume = std::mem::take(&mut fuse.resume_native)
            && grenade
                .source
                .random_grenade_fuse
                .is_some_and(|plan| plan.choice.kind == RandomGrenadeFuseKind::Short);
        let deadline = f64::from(if let Some(lease) = lease.filter(|_| resume) {
            // Keep the random timer authoritative, but remove the extra native
            // guidance hold and resume the native time captured on acquisition.
            fuse.deadline.max(f64::from(now) + lease.remaining_seconds) as f32
        } else {
            fuse.deadline as f32
        });
        let hold = hold_deadline.filter(|&held| held > deadline && lease.is_some());
        let deadline = hold.unwrap_or(deadline);
        let adjust_owned = lease.is_some() && (deadline > previous || resume && deadline < previous);
        // First attempts and their retries may only replace the same native deadline.
        let acquire_lease = !fuse.extension_considered
            && grenade.guidance_fuse.is_none()
            && deadline > previous
            && fuse.first_extension_base.is_none_or(|initial| same_fuse_deadline(previous, initial));
        if previous > f64::from(now) && (adjust_owned || acquire_lease) {
            if acquire_lease {
                fuse.first_extension_base = Some(previous);
            }
            fuse.extension_pending = true;
            Some(EngineAction::RandomGrenadeFuse(RandomGrenadeFuseAction {
                source: grenade.source,
                handle,
                deadline,
                previous_deadline: previous,
                kind: RandomGrenadeFuseActionKind::AdjustDeadline {
                    guidance_hold: hold.is_some(),
                },
                map_epoch: self.world_item_epoch(),
                immediate,
            }))
        } else {
            fuse.extension_considered = true;
            None
        }
    }

    pub(super) fn update_random_fuse_clock(&self, grenade: &mut Grenade, handle: i32, now: f32, guided: bool) -> Result<bool, &'static str> {
        let (Some(plan), Some(fuse)) = (grenade.source.random_grenade_fuse, grenade.random_fuse.as_mut()) else {
            return Ok(false);
        };
        if grenade.claimed || !now.is_finite() {
            return Ok(false);
        }
        let clock = f64::from(now);
        match plan.choice.kind {
            RandomGrenadeFuseKind::Short => {
                let wants_pause = guided && plan.guidance_first;
                // A zero-second draw may yield to steering at first association.
                // Once searching starts, a later lock cannot rescue an expired draw.
                let was_paused = fuse.guidance_paused.unwrap_or(wants_pause && plan.choice.seconds == 0.0);
                fuse.deadline = advance_random_fuse_deadline(fuse.deadline, fuse.last_update, clock, was_paused)
                    .ok_or("random grenade fuse clock moved backwards or became invalid")?;
                fuse.last_update = clock;
                let pause = wants_pause && (was_paused || fuse.deadline > clock);
                fuse.guidance_paused = Some(pause);
                return Ok(pause);
            }
            RandomGrenadeFuseKind::Long => {
                let ground = s2sdk::GetEntSchemaEnt2(
                    s2sdk::EntHandleToEntPointer(handle),
                    &Str::from_str("CBaseEntity"),
                    &Str::from_str("m_hGroundEntity"),
                    0,
                );
                fuse.landed_at = (ground != -1).then(|| fuse.landed_at.unwrap_or(clock));
            }
        }
        Ok(false)
    }

    // The caller gives proximity the first chance to claim the exact projectile.
    pub(super) fn queue_random_terminal_action(&mut self, grenade: &mut Grenade, handle: i32, now: f32, guided: bool, immediate: bool) {
        let (Some(plan), Some(fuse)) = (grenade.source.random_grenade_fuse, grenade.random_fuse.as_mut()) else {
            return;
        };
        // A paused zero-second fuse has deadline == now even though its clock
        // must not expire until steering yields.
        if grenade.claimed || !now.is_finite() || (guided && plan.guidance_first && plan.choice.kind == RandomGrenadeFuseKind::Short) {
            return;
        }
        let landed = fuse.landed_at.map(|at| f64::from(now) - at);
        let kind = match resolve_grenade_terminal(f64::from(now), fuse.deadline, false, landed, f64::from(plan.dud_after_landing_seconds)) {
            GrenadeTerminal::TimedDetonation => RandomGrenadeFuseActionKind::Detonate,
            GrenadeTerminal::DudConversion => RandomGrenadeFuseActionKind::ConvertToDud,
            GrenadeTerminal::Wait | GrenadeTerminal::ProximityDetonation => return,
        };
        grenade.claimed = true;
        fuse.terminal = Some(kind);
        self.engine_actions.push(EngineAction::RandomGrenadeFuse(RandomGrenadeFuseAction {
            source: grenade.source,
            handle,
            deadline: fuse.deadline,
            previous_deadline: 0.0,
            kind,
            map_epoch: self.world_item_epoch(),
            immediate,
        }));
    }

    pub(crate) fn random_grenade_fuse_action_valid(&self, action: RandomGrenadeFuseAction) -> bool {
        self.on_game_thread()
            && self.random_fuse_current(action.source)
            && action.map_epoch == self.world_item_epoch()
            && self.proximity.grenades.get(&action.handle).is_some_and(|grenade| {
                grenade.source == action.source
                    && grenade.random_fuse.as_ref().is_some_and(|fuse| {
                        if matches!(
                            action.kind,
                            RandomGrenadeFuseActionKind::AdjustDeadline { .. } | RandomGrenadeFuseActionKind::Hold
                        ) {
                            fuse.extension_pending
                                && !grenade.claimed
                                && (!matches!(action.kind, RandomGrenadeFuseActionKind::AdjustDeadline { guidance_hold: true })
                                    || fuse.guidance_paused == Some(true))
                        } else {
                            grenade.claimed
                                && fuse.terminal == Some(action.kind)
                                && (action.kind != RandomGrenadeFuseActionKind::ConvertToDud
                                    || (self.controller.capabilities().he_dud_conversion
                                        && (action.source.kind == GrenadeKind::He || self.controller.capabilities().typed_grenade_duds)))
                        }
                    })
            })
            && s2sdk::IsValidEntHandle(action.handle)
            && !self.projectiles.manages_projectile(action.handle)
            && s2sdk::GetEntityClassname(action.handle).as_str() == classname(action.source.kind)
            && action.deadline.is_finite()
            && s2sdk::GetGameTime().is_finite()
    }

    pub(crate) fn complete_random_grenade_fuse(&mut self, action: RandomGrenadeFuseAction, world_item_handle: i32) -> bool {
        match action.kind {
            RandomGrenadeFuseActionKind::AdjustDeadline { .. } | RandomGrenadeFuseActionKind::Hold => {
                let Some(grenade) = self.proximity.grenades.get_mut(&action.handle) else {
                    return false;
                };
                if grenade.source != action.source {
                    return false;
                }
                let Some(fuse) = grenade.random_fuse.as_mut() else {
                    return false;
                };
                if world_item_handle == -2 {
                    fuse.extension_pending = false;
                    return true;
                }
                if action.kind == RandomGrenadeFuseActionKind::Hold {
                    if !fuse.extension_pending {
                        return false;
                    }
                    fuse.native_hold = Some(action.map_epoch);
                    fuse.extension_pending = false;
                    fuse.extension_considered = true;
                    return true;
                }
                let now = s2sdk::GetGameTime();
                if !fuse.extension_pending || !now.is_finite() || action.previous_deadline <= f64::from(now) || action.deadline <= f64::from(now) {
                    return false;
                }
                fuse.extension_pending = false;
                let actual = grenade_detonate_deadline(action.handle);
                // A refused first write can retry while the previous deadline is still live.
                // Don't adopt a different value left by an external owner.
                if !same_fuse_deadline(actual, action.deadline) {
                    if actual.is_finite() && !same_fuse_deadline(actual, action.previous_deadline) {
                        fuse.extension_considered = true;
                    }
                    return true;
                }
                fuse.extension_considered = true;
                let lease = grenade
                    .guidance_fuse
                    .filter(|lease| lease.confirmed && same_fuse_deadline(lease.held_deadline, action.previous_deadline));
                grenade.guidance_fuse = Some(GuidanceFusePause {
                    native_deadline: lease.map_or(action.previous_deadline, |lease| lease.native_deadline),
                    held_deadline: action.deadline,
                    remaining_seconds: lease.map_or(action.previous_deadline - f64::from(now), |lease| lease.remaining_seconds),
                    confirmed: true,
                });
                true
            }
            RandomGrenadeFuseActionKind::Detonate | RandomGrenadeFuseActionKind::ConvertToDud => {
                let valid = self.proximity.grenades.get(&action.handle).is_some_and(|grenade| {
                    grenade.source == action.source && grenade.random_fuse.as_ref().is_some_and(|fuse| fuse.terminal == Some(action.kind))
                });
                if !valid {
                    return false;
                }
                if action.kind == RandomGrenadeFuseActionKind::ConvertToDud && world_item_handle == -1 {
                    // No dud exists. Return a surviving projectile to its native fuse.
                    self.stop_grenade_guidance(action.handle, true);
                    let grenade = self.proximity.grenades.get_mut(&action.handle).expect("matched dud claim");
                    grenade.random_fuse = None;
                    if grenade.guidance_fuse.is_none() {
                        self.proximity.grenades.remove(&action.handle);
                    }
                    return true;
                }
                // Stop fuse tracking without taking ownership of the native projectile's lifetime.
                self.finish_world_item(action.map_epoch, action.source.task.round, world_item_handle);
                self.proximity.grenades.remove(&action.handle);
                true
            }
        }
    }

    pub(super) fn queue_random_fuse_release(&mut self, release: RandomFuseRelease) {
        if release.map_epoch == self.world_item_epoch() && !self.proximity.native_releases.contains(&release) {
            self.proximity.native_releases.push(release);
            self.engine_actions.push(EngineAction::RandomFuseRelease(release));
        }
    }

    pub(crate) fn random_fuse_release_current(&self, release: RandomFuseRelease) -> bool {
        self.on_game_thread() && release.map_epoch == self.world_item_epoch() && self.proximity.native_releases.contains(&release)
    }

    pub(crate) fn complete_random_fuse_release(&mut self, release: RandomFuseRelease, result: Result<(), Fault>) {
        if !self.random_fuse_release_current(release) {
            return;
        }
        if let Err(error) = result {
            self.handle_fault(error);
            self.engine_actions.push(EngineAction::RandomFuseRelease(release));
        } else {
            self.proximity.native_releases.retain(|pending| *pending != release);
        }
    }

    pub(crate) fn take_random_fuse_releases(&mut self) -> Vec<RandomFuseRelease> {
        let mut releases = Vec::new();
        self.engine_actions.retain(|action| {
            if let EngineAction::RandomFuseRelease(release) = action {
                releases.push(*release);
                false
            } else {
                true
            }
        });
        releases
    }

    pub(crate) fn take_immediate_random_grenade_fuses(&mut self) -> Vec<RandomGrenadeFuseAction> {
        let mut actions = Vec::new();
        self.engine_actions.retain(|action| {
            if let EngineAction::RandomGrenadeFuse(action) = action
                && action.immediate
            {
                actions.push(*action);
                false
            } else {
                true
            }
        });
        actions
    }
}

pub(crate) fn execute_random_grenade_fuse(
    action: RandomGrenadeFuseAction,
    current: impl Fn(RandomGrenadeFuseAction) -> bool,
    complete: impl FnOnce(i32) -> bool,
) -> Result<(), Fault> {
    let fault = |reason| Fault::mechanism(Mechanism::RandomGrenadeFuse, reason);
    if !current(action) {
        if matches!(
            action.kind,
            RandomGrenadeFuseActionKind::AdjustDeadline { .. } | RandomGrenadeFuseActionKind::Hold
        ) {
            complete(-2);
        }
        return Ok(());
    }
    let kind = action.source.kind;
    if action.kind == RandomGrenadeFuseActionKind::Hold {
        match native_detonation_state(action.handle, kind) {
            Some(1) => {
                complete(-2);
                return Ok(());
            }
            Some(0) => set_native_hold(action.handle, kind, NativeHold::Acquire)?,
            _ => return Err(fault("native grenade state unavailable before holding its fuse")),
        }
        if !complete(-1) {
            set_native_hold(action.handle, kind, NativeHold::Release)?;
            return Err(fault("native grenade fuse hold lost runtime ownership"));
        }
        return Ok(());
    }
    if matches!(action.kind, RandomGrenadeFuseActionKind::AdjustDeadline { .. }) {
        let now = f64::from(s2sdk::GetGameTime());
        let before = grenade_detonate_deadline(action.handle);
        if !now.is_finite() || !same_fuse_deadline(before, action.previous_deadline) || action.previous_deadline <= now || action.deadline <= now {
            complete(-2);
            return Ok(());
        }
        set_grenade_detonate_deadline(action.handle, action.deadline);
        if !s2sdk::IsValidEntHandle(action.handle) || s2sdk::GetEntityClassname(action.handle).as_str() != classname(action.source.kind) {
            complete(-2);
            return Ok(());
        }
        if !complete(-1) {
            restore_random_fuse_deadline(action);
            return Err(Fault::operation(
                "random_grenade_fuse.adjust",
                "adjusted grenade fuse lost runtime ownership",
            ));
        }
        return Ok(());
    }
    if action.kind == RandomGrenadeFuseActionKind::ConvertToDud {
        if !current(action) {
            return Ok(());
        }
        let position = s2sdk::GetEntityAbsOrigin(action.handle);
        if ![position.x, position.y, position.z].iter().all(|value| value.is_finite()) {
            complete(-1);
            return Err(Fault::operation(
                "random_grenade_fuse.dud",
                format!("grenade {} has no finite origin", action.handle),
            ));
        }
        let world_item = if kind == GrenadeKind::He {
            let create = unsafe { crate::imomoe_native_base::__imomoe_native_base_CreateWorldItem }
                .ok_or_else(|| fault("native ownerless HE factory unavailable"))?;
            unsafe { create(crate::effects::equipment::HE_GRENADE_DEFINITION, &position, true) }
        } else {
            let create = unsafe { crate::imomoe_native_base::__imomoe_native_base_CreateGrenadeDud }
                .ok_or_else(|| fault("native typed grenade dud factory unavailable"))?;
            unsafe { create(typed_grenade_kind(kind), &position) }
        };
        if world_item == -1 {
            complete(-1);
            return Err(Fault::operation(
                "random_grenade_fuse.dud",
                format!("grenade {}: ownerless item factory failed", action.handle),
            ));
        }
        if !current(action) {
            s2sdk::RemoveEntity(world_item);
            return Ok(());
        }
        match native_detonation_state(action.handle, kind) {
            Some(0) => {}
            Some(1) => {
                s2sdk::RemoveEntity(world_item);
                complete(-1);
                return Ok(());
            }
            _ => {
                s2sdk::RemoveEntity(world_item);
                return Err(fault("native grenade detonation state changed during dud conversion"));
            }
        }
        // Keep any deferred native request until removal is acknowledged.
        s2sdk::RemoveEntity(action.handle);
        if !game::engine_removal_acknowledged(action.handle) {
            s2sdk::RemoveEntity(world_item);
            return Err(fault("dud projectile removal was not acknowledged"));
        }
        if !uses_schema_deadline(kind)
            && let Err(error) = set_native_hold(action.handle, kind, NativeHold::Discard)
        {
            s2sdk::RemoveEntity(world_item);
            return Err(error);
        }
        if !complete(world_item) {
            s2sdk::RemoveEntity(world_item);
            return Err(fault("grenade dud conversion lost its terminal owner"));
        }
        return Ok(());
    }
    match native_detonation_state(action.handle, kind) {
        Some(1) => {
            complete(-1);
            return Ok(());
        }
        Some(0) => {}
        _ => return Err(fault("native grenade detonation state rejected projectile")),
    }
    if !current(action) {
        return Ok(());
    }
    let detonate =
        unsafe { crate::imomoe_native_base::__imomoe_native_base_DetonateGrenade }.ok_or_else(|| fault("native grenade detonation unavailable"))?;
    if !matches!(unsafe { detonate(action.handle, typed_grenade_kind(kind)) }, 0 | 1) {
        return Err(fault("native grenade detonation rejected projectile"));
    }
    if !complete(-1) {
        return Err(fault("grenade fuse terminal action lost runtime ownership"));
    }
    Ok(())
}

fn restore_random_fuse_deadline(action: RandomGrenadeFuseAction) {
    if s2sdk::IsValidEntHandle(action.handle)
        && s2sdk::GetEntityClassname(action.handle).as_str() == classname(action.source.kind)
        && same_fuse_deadline(grenade_detonate_deadline(action.handle), action.deadline)
    {
        set_grenade_detonate_deadline(action.handle, action.previous_deadline);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refused_dud_factory_settles_the_claim_without_faulting_the_mechanism() {
        unsafe extern "C" fn origin(_: i32) -> Vec3 {
            Vec3::default()
        }
        unsafe extern "C" fn create(_: u16, _: &Vec3, _: bool) -> i32 {
            -1
        }
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let previous = unsafe {
            let previous = (
                s2sdk::__s2sdk_GetEntityAbsOrigin,
                crate::imomoe_native_base::__imomoe_native_base_CreateWorldItem,
            );
            s2sdk::__s2sdk_GetEntityAbsOrigin = Some(origin);
            crate::imomoe_native_base::__imomoe_native_base_CreateWorldItem = Some(create);
            previous
        };
        let mut runtime = super::super::super::tests::running_chicken_runtime_with_capabilities(
            r#"{"modes":[{"id":"test","enabled":true,"name":"Test","description":"Test"}]}"#,
            "test",
            funrounds_core::Capabilities {
                health: true,
                armor: true,
                helmet: true,
                speed: true,
                gravity: true,
                bomb_tracking: true,
                ..Default::default()
            },
        );
        let source = Source {
            task: PlayerTask {
                player: runtime.players.identity(2).unwrap(),
                round: runtime.controller.generation(),
            },
            player: LivePlayer {
                slot: 2,
                controller_handle: 102,
                pawn_handle: 200,
            },
            kind: GrenadeKind::He,
            tick: 1,
            team: 2,
            random_grenade_fuse: Some(Plan {
                choice: RandomGrenadeFuseChoice {
                    kind: RandomGrenadeFuseKind::Long,
                    seconds: 8.0,
                },
                started_at: 0.0,
                deadline: 8.0,
                guidance_first: false,
                dud_after_landing_seconds: 0.1,
            }),
        };
        let action = RandomGrenadeFuseAction {
            source,
            handle: -800,
            deadline: 8.0,
            previous_deadline: 0.0,
            kind: RandomGrenadeFuseActionKind::ConvertToDud,
            map_epoch: runtime.world_item_epoch(),
            immediate: false,
        };
        merge_proximity_grenade(&mut runtime.proximity.grenades, action.handle, source);
        let tracked = runtime.proximity.grenades.get_mut(&action.handle).unwrap();
        tracked.claimed = true;
        tracked.random_fuse.as_mut().unwrap().terminal = Some(action.kind);
        let result = execute_random_grenade_fuse(action, |_| true, |item| runtime.complete_random_grenade_fuse(action, item));
        unsafe {
            s2sdk::__s2sdk_GetEntityAbsOrigin = previous.0;
            crate::imomoe_native_base::__imomoe_native_base_CreateWorldItem = previous.1;
        }
        assert_eq!(result.unwrap_err().scope, crate::fault::Scope::Operation("random_grenade_fuse.dud"));
        assert!(!runtime.proximity.grenades.contains_key(&action.handle));
    }

    #[test]
    fn random_short_fuse_pauses_only_for_effective_guidance() {
        assert_eq!(advance_random_fuse_deadline(4.0, 2.0, 3.0, true), Some(5.0));
        assert_eq!(advance_random_fuse_deadline(4.0, 2.0, 3.0, false), Some(4.0));
        assert_eq!(advance_random_fuse_deadline(4.0, 3.0, 2.0, true), None);
    }
}
