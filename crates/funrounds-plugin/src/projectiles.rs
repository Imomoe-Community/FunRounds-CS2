// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    capability::{Probe, imports},
    damage::Damage,
    fault::{Fault, Mechanism},
    game::{LivePlayer, engine_removal_acknowledged, entity_handles},
    knife_trail::{Failure as TrailFailure, Style as TrailStyle, Trail},
    s2sdk,
};
use funrounds_core::v2::ThrowingKnivesSettings;
use funrounds_core::{PlayerTask, PlayerTracker, RoundGeneration};
use plugify::{Str, Vec3};
use std::collections::{HashMap, HashSet};

const KNIFE_ENTITY: &str = "smokegrenade_projectile";
pub(crate) const KNIFE_WEAPON_CLASS: &str = "weapon_knife_projectile";
const KNIFE_HEAD_TRACE_DISTANCE: f32 = 48.0;
const CONTENTS_PLAYER: u64 = 1 << 18;
const DECOY_PROJECTILE: &str = "decoy_projectile";
const DECOY_THROWER_CLASS: &str = "CBaseGrenade";
const ELASTICITY_CLASS: &str = "CBaseEntity";
const ELASTICITY_FIELD: &str = "m_flElasticity";
const DECOY_THROW_WINDOW: f32 = 0.5;
// Exact item-definition names; keep knife detection narrower than a weapon_knife_* prefix.
const KNIFE_FIRE_WEAPON_NAMES: &[&str] = &[
    "knife",
    "knife_t",
    "bayonet",
    "knife_css",
    "knife_flip",
    "knife_gut",
    "knife_karambit",
    "knife_m9_bayonet",
    "knife_tactical",
    "knife_falchion",
    "knife_survival_bowie",
    "knife_butterfly",
    "knife_push",
    "knife_cord",
    "knife_canis",
    "knife_ursus",
    "knife_gypsy_jackknife",
    "knife_outdoor",
    "knife_stiletto",
    "knife_widowmaker",
    "knife_skeleton",
    "knife_kukri",
];

pub(crate) fn knife_fire_event(weapon: &str) -> bool {
    KNIFE_FIRE_WEAPON_NAMES.contains(&weapon.strip_prefix("weapon_").unwrap_or(weapon))
}

macro_rules! imports_available {
    ($($name:ident),+ $(,)?) => {{
        true $(&& unsafe { std::ptr::addr_of!(s2sdk::$name).read().is_some() })+
    }};
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Dodgeball,
    Knife,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Impact {
    pub task: PlayerTask,
    pub projectile: i32,
    pub victim: LivePlayer,
    pub victim_task: PlayerTask,
    pub kind: Kind,
    pub amount: f32,
    pub headshot: bool,
    pub force: Vec3,
    pub hit_position: Vec3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChickenImpact {
    pub task: PlayerTask,
    pub projectile: i32,
    pub chicken: i32,
    pub amount: f32,
    pub force: Vec3,
    pub hit_position: Vec3,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KnifeModes {
    pub throwing: bool,
    pub fan: bool,
}

impl KnifeModes {
    fn enables(self, fan: bool) -> bool {
        if fan { self.fan } else { self.throwing }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TouchContext {
    pub dodgeball_enabled: bool,
    pub remove_dodgeball_on_world_hit: bool,
    pub knives: KnifeModes,
    pub damageable_chicken: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Claim {
    Ignore,
    Block { projectile: i32, remove: bool },
    Apply(Impact),
    DamageChicken(ChickenImpact),
}

#[derive(Clone, Copy)]
struct Tracked {
    task: PlayerTask,
    kind: TrackedKind,
    expires_at: Option<f32>,
    claimed: bool,
    last_velocity: Option<Vec3>,
}

#[derive(Clone, Copy)]
enum TrackedKind {
    Dodgeball,
    Knife { settings: ThrowingKnivesSettings, fan: bool },
}

impl Tracked {
    fn blocks_self_hit(self, victim: i32) -> bool {
        matches!(self.kind, TrackedKind::Knife { settings, .. } if !settings.allow_self_hit) && victim as u32 == self.task.player.pawn_handle
    }
}

#[derive(Clone, Copy)]
struct PendingKnife {
    task: PlayerTask,
    fire_tick: i32,
    settings: ThrowingKnivesSettings,
}

#[derive(Clone, Copy)]
struct PendingDecoy {
    task: PlayerTask,
    expires_at: f32,
}

#[derive(Clone, Copy)]
struct RecentDecoy {
    handle: i32,
    task: PlayerTask,
    seen_at: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SpawnedKnife {
    pub task: PlayerTask,
    pub handle: i32,
    pub expires_at: f32,
    pub velocity: Vec3,
    pub trail: Option<Result<Trail, TrailFailure>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FanLaunch {
    pub weapon: i32,
    pub target: Option<i32>,
    pub angles: Vec3,
    pub origin: Vec3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ActionKind {
    SpawnKnife {
        task: PlayerTask,
        player: LivePlayer,
        fan: Option<FanLaunch>,
        settings: ThrowingKnivesSettings,
    },
    Remove {
        handle: i32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Action {
    id: u64,
    map_epoch: u64,
    visuals: bool,
    pub kind: ActionKind,
}

pub enum ActionResult {
    Spawned {
        created: Option<i32>,
        result: Result<SpawnedKnife, Fault>,
    },
    Removed(bool),
    Cancelled,
}

#[derive(Default)]
pub struct Projectiles {
    tracked: HashMap<i32, Tracked>,
    retired: HashSet<i32>,
    baseline_decoys: HashSet<i32>,
    pending_knives: Vec<PendingKnife>,
    seen_decoys: HashSet<i32>,
    pending_decoys: Vec<PendingDecoy>,
    recent_decoys: Vec<RecentDecoy>,
    active_impact: Option<Impact>,
    next_action: u64,
    map_epoch: u64,
    pending_actions: HashMap<u64, Action>,
    removing: HashSet<i32>,
    trails: HashMap<i32, Trail>,
    visuals: bool,
}

impl Projectiles {
    pub fn new(visuals: bool) -> Self {
        Self { visuals, ..Self::default() }
    }

    #[cfg(test)]
    pub(crate) fn track_dodgeball_for_test(&mut self, handle: i32, task: PlayerTask) {
        self.tracked.insert(
            handle,
            Tracked {
                task,
                kind: TrackedKind::Dodgeball,
                expires_at: None,
                claimed: false,
                last_velocity: None,
            },
        );
    }

    pub fn discard_map_state(&mut self) {
        crate::touch::clear();
        *self = Self {
            next_action: self.next_action,
            visuals: self.visuals,
            map_epoch: self.map_epoch.checked_add(1).expect("projectile map epoch exhausted"),
            ..Self::default()
        };
    }

    pub fn capabilities(damage_hook: bool) -> (Probe, Probe) {
        let mut decoys = Probe::default();
        decoys.require(damage_hook, "hook:entity_damage");
        imports!(decoys;
            __s2sdk_GetFirstActiveEntity, __s2sdk_GetNextActiveEntity, __s2sdk_GetEntityClassname,
            __s2sdk_IsValidEntHandle, __s2sdk_EntHandleToEntPointer, __s2sdk_GetEntSchemaEnt2,
            __s2sdk_GetEntityAbsOrigin, __s2sdk_GetEntityAbsVelocity, __s2sdk_GetClientHealth,
            __s2sdk_RemoveEntity,
        );
        decoys.require(
            crate::damage::reflection_available(),
            "import:imomoe_native_base:TakeEntityDamageWithWeapon",
        );
        decoys.schema(DECOY_THROWER_CLASS, "m_hThrower");
        decoys.include(crate::touch::probe());
        let mut knives = decoys.clone();
        imports!(knives;
            __s2sdk_CreateEntityByName, __s2sdk_DispatchSpawn2, __s2sdk_SetEntityModel,
            __s2sdk_SetEntityOwner, __s2sdk_SetEntityGravity, __s2sdk_SetEntityMoveType,
            __s2sdk_GetEntityMoveType, __s2sdk_SetEntityAngVelocity,
            __s2sdk_TeleportEntity, __s2sdk_GetEntSchemaEnt2, __s2sdk_SetEntSchemaEnt2,
            __s2sdk_GetEntSchema2, __s2sdk_SetEntSchema2, __s2sdk_SetEntSchemaFloat2, __s2sdk_GetEntSchemaFloat2,
            __s2sdk_GetClientEyePosition, __s2sdk_GetClientEyeAngles, __s2sdk_GetClientAbsVelocity, __s2sdk_GetClientTeam,
        );
        knives.require(
            unsafe {
                std::ptr::addr_of!(crate::imomoe_native_base::__imomoe_native_base_SetEntityDefaultCollisionGroup)
                    .read()
                    .is_some()
            },
            "import:imomoe_native_base:SetEntityDefaultCollisionGroup",
        );
        knives.require(
            unsafe {
                std::ptr::addr_of!(crate::imomoe_native_base::__imomoe_native_base_HasProjectileHeadTrace)
                    .read()
                    .is_some_and(|has| has())
                    && std::ptr::addr_of!(crate::imomoe_native_base::__imomoe_native_base_TraceProjectileHeadHit)
                        .read()
                        .is_some()
            },
            "native:projectile_head_trace",
        );
        for (class, field) in [
            (ELASTICITY_CLASS, ELASTICITY_FIELD),
            ("CBaseEntity", "m_iTeamNum"),
            ("CBaseEntity", "m_nNextThinkTick"),
            ("CBaseEntity", "m_pCollision"),
            ("CCollisionProperty", "m_collisionAttribute"),
            ("VPhysicsCollisionAttribute_t", "m_nInteractsWith"),
        ] {
            knives.schema(class, field);
        }
        knives.include(crate::touch::probe());
        (decoys, knives)
    }

    pub fn baseline_decoys(&mut self) {
        self.recent_decoys.clear();
        self.pending_decoys.clear();
        let existing = entity_handles(DECOY_PROJECTILE);
        self.baseline_decoys.extend(existing.iter().copied());
        self.seen_decoys.extend(existing);
    }

    pub fn observe_decoy_throw(&mut self, task: PlayerTask, now: f32) -> Vec<i32> {
        self.observe_decoy_throw_with(task, now, s2sdk::IsValidEntHandle)
    }

    fn observe_decoy_throw_with(&mut self, task: PlayerTask, now: f32, mut valid_handle: impl FnMut(i32) -> bool) -> Vec<i32> {
        if !now.is_finite() || self.pending_decoys.iter().any(|pending| pending.task == task) {
            return Vec::new();
        }
        let retired = &self.retired;
        self.recent_decoys
            .retain(|candidate| valid_handle(candidate.handle) && !retired.contains(&candidate.handle));
        let matched_handles = self
            .recent_decoys
            .iter()
            .filter(|candidate| candidate.task == task && now - candidate.seen_at <= DECOY_THROW_WINDOW)
            .map(|candidate| candidate.handle)
            .collect::<Vec<_>>();
        let matched = !matched_handles.is_empty();
        for &handle in &matched_handles {
            self.tracked.insert(
                handle,
                Tracked {
                    task,
                    kind: TrackedKind::Dodgeball,
                    expires_at: None,
                    claimed: false,
                    last_velocity: None,
                },
            );
        }
        self.recent_decoys.retain(|candidate| !(matched && candidate.task == task));
        if !matched {
            self.pending_decoys.push(PendingDecoy {
                task,
                expires_at: now + DECOY_THROW_WINDOW,
            });
        }
        matched_handles
    }

    // Poll identity and ownership before the throw event so we can match it to the thrower's life.
    pub fn discover_decoys(&mut self, now: f32, round: RoundGeneration, players: &PlayerTracker) -> Vec<i32> {
        if !now.is_finite() {
            return Vec::new();
        }
        self.seen_decoys.retain(|handle| s2sdk::IsValidEntHandle(*handle));
        self.baseline_decoys.retain(|handle| s2sdk::IsValidEntHandle(*handle));
        self.pending_decoys
            .retain(|pending| pending.expires_at >= now && valid_task(pending.task, round, players).is_some());
        let retired = &self.retired;
        self.recent_decoys.retain(|candidate| {
            now - candidate.seen_at <= DECOY_THROW_WINDOW
                && valid_task(candidate.task, round, players).is_some()
                && s2sdk::IsValidEntHandle(candidate.handle)
                && !retired.contains(&candidate.handle)
        });

        let mut touches = Vec::new();
        for handle in entity_handles(DECOY_PROJECTILE) {
            if self.retired.contains(&handle) {
                continue;
            }
            if let Some(tracked) = self.tracked.get(&handle) {
                if needs_dodgeball_touch(*tracked, crate::touch::owns_projectile(handle)) {
                    touches.push(handle);
                }
                continue;
            }
            if !self.mark_decoy_seen(handle) {
                continue;
            }
            let Some(thrower) = decoy_thrower(handle) else {
                self.seen_decoys.remove(&handle);
                continue;
            };
            let pending = self
                .pending_decoys
                .iter()
                .position(|pending| pending.task.player.pawn_handle as i32 == thrower && valid_task(pending.task, round, players).is_some());
            let task = pending
                .map(|index| self.pending_decoys[index].task)
                .or_else(|| current_thrower_task(handle, round, players));
            let Some(task) = task else {
                self.seen_decoys.remove(&handle);
                continue;
            };

            if let Some(index) = pending {
                self.pending_decoys.remove(index);
                self.tracked.insert(
                    handle,
                    Tracked {
                        task,
                        kind: TrackedKind::Dodgeball,
                        expires_at: None,
                        claimed: false,
                        last_velocity: None,
                    },
                );
                touches.push(handle);
            } else {
                self.remember_recent_decoy(handle, task, now);
            }
        }
        touches
    }

    pub fn register_dodgeball_touch(&mut self, handle: i32) -> Result<(), String> {
        let registered = self.register_dodgeball_touch_with(handle, s2sdk::IsValidEntHandle, crate::touch::owns_projectile, || {
            crate::hook_knife_touch(handle)
        })?;
        if registered {
            crate::touch::track(handle);
        }
        Ok(())
    }

    fn mark_decoy_seen(&mut self, handle: i32) -> bool {
        !self.retired.contains(&handle) && self.seen_decoys.insert(handle)
    }

    fn remember_recent_decoy(&mut self, handle: i32, task: PlayerTask, now: f32) {
        if !self.retired.contains(&handle) {
            self.recent_decoys.push(RecentDecoy { handle, task, seen_at: now });
        }
    }

    fn register_dodgeball_touch_with(
        &mut self,
        handle: i32,
        mut valid_handle: impl FnMut(i32) -> bool,
        already_registered: impl Fn(i32) -> bool,
        mut register: impl FnMut() -> bool,
    ) -> Result<bool, String> {
        if !valid_handle(handle) {
            self.forget_expired_decoy(handle);
            return Ok(false);
        }
        if self.retired.contains(&handle) {
            return Ok(false);
        }
        if !self
            .tracked
            .get(&handle)
            .is_some_and(|tracked| matches!(tracked.kind, TrackedKind::Dodgeball))
        {
            return Err("dodgeball identity changed before Touch registration".into());
        }
        if already_registered(handle) {
            return Ok(true);
        }
        if register() {
            if valid_handle(handle) {
                return Ok(true);
            }
            self.forget_expired_decoy(handle);
            return Ok(false);
        }
        if !valid_handle(handle) {
            self.forget_expired_decoy(handle);
            return Ok(false);
        }
        self.tracked.remove(&handle);
        self.retired.insert(handle);
        Err(format!("native Touch hook failed for dodgeball decoy {handle}"))
    }

    fn forget_expired_decoy(&mut self, handle: i32) {
        self.tracked.remove(&handle);
        self.seen_decoys.remove(&handle);
        self.baseline_decoys.remove(&handle);
        self.recent_decoys.retain(|candidate| candidate.handle != handle);
        crate::touch::forget(handle);
    }

    pub fn schedule_knife(&mut self, task: PlayerTask, fire_tick: i32, settings: ThrowingKnivesSettings) {
        if !self.pending_knives.iter().any(|pending| pending.task == task) {
            self.pending_knives.push(PendingKnife { task, fire_tick, settings });
        }
    }

    pub fn take_due_knives(&mut self, tick: i32, round: RoundGeneration, players: &PlayerTracker) -> Vec<Action> {
        let mut due = Vec::new();
        let mut pending = Vec::new();
        for spawn in std::mem::take(&mut self.pending_knives) {
            if tick <= spawn.fire_tick {
                pending.push(spawn);
                continue;
            }
            if let Some(player) = valid_task(spawn.task, round, players) {
                due.push(self.action(ActionKind::SpawnKnife {
                    task: spawn.task,
                    player,
                    fan: None,
                    settings: spawn.settings,
                }));
            }
        }
        self.pending_knives = pending;
        due
    }

    pub fn queue_fan(&mut self, task: PlayerTask, player: LivePlayer, launches: Vec<FanLaunch>, settings: ThrowingKnivesSettings) -> Vec<Action> {
        launches
            .into_iter()
            .map(|fan| {
                self.action(ActionKind::SpawnKnife {
                    task,
                    player,
                    fan: Some(fan),
                    settings,
                })
            })
            .collect()
    }

    fn register_knife(&mut self, spawned: &SpawnedKnife, fan: bool, settings: ThrowingKnivesSettings) -> bool {
        if self.tracked.contains_key(&spawned.handle) || !s2sdk::IsValidEntHandle(spawned.handle) {
            return false;
        }
        self.tracked.insert(
            spawned.handle,
            Tracked {
                task: spawned.task,
                kind: TrackedKind::Knife { fan, settings },
                expires_at: Some(spawned.expires_at),
                claimed: false,
                last_velocity: (finite_vec(spawned.velocity) && length_squared(spawned.velocity) > f32::EPSILON).then_some(spawned.velocity),
            },
        );
        true
    }

    fn action(&mut self, kind: ActionKind) -> Action {
        self.next_action = self.next_action.checked_add(1).expect("projectile action sequence exhausted");
        let action = Action {
            id: self.next_action,
            map_epoch: self.map_epoch,
            visuals: self.visuals,
            kind,
        };
        self.pending_actions.insert(action.id, action);
        action
    }

    pub fn action_current(&self, action: Action) -> bool {
        action.map_epoch == self.map_epoch && self.pending_actions.get(&action.id) == Some(&action)
    }

    pub fn action_finished(&mut self, action: Action, result: ActionResult, accept_spawn: bool) -> Result<(), Fault> {
        if !self.action_current(action) {
            return Ok(());
        }
        self.pending_actions.remove(&action.id);
        match (action.kind, result) {
            (ActionKind::SpawnKnife { task, fan, settings, .. }, ActionResult::Spawned { created, result }) => {
                if let Ok(knife) = result.as_ref()
                    && accept_spawn
                {
                    if knife.task == task && created == Some(knife.handle) && self.register_knife(knife, fan.is_some(), settings) {
                        crate::touch::track(knife.handle);
                        match knife.trail.as_ref() {
                            Some(Ok(trail)) => {
                                self.trails.insert(knife.handle, *trail);
                            }
                            Some(Err(fault)) => {
                                self.retired.extend(fault.handle);
                                return Err(Fault::operation_for_slot(
                                    "knife_trail.spawn",
                                    task.player.slot,
                                    format!(
                                        "pawn={} projectile={} beam={:?}: {}",
                                        task.player.pawn_handle, knife.handle, fault.handle, fault.message
                                    ),
                                ));
                            }
                            None => {}
                        }
                        return Ok(());
                    }
                    self.retire_unaccepted_trail(knife);
                    self.retired.extend(created.filter(|handle| !self.tracked.contains_key(handle)));
                    return Err(Fault::operation_for_slot(
                        "throwing_knives.spawn",
                        task.player.slot,
                        format!(
                            "pawn={} knife={} created={created:?}: invalid, mismatched, or already tracked handle",
                            task.player.pawn_handle, knife.handle
                        ),
                    ));
                }
                self.retired.extend(created.filter(|handle| !self.tracked.contains_key(handle)));
                if let Ok(knife) = &result {
                    self.retire_unaccepted_trail(knife);
                }
                if accept_spawn || result.as_ref().is_err_and(|error| error.scope == crate::fault::Scope::Global) {
                    result.map(|_| ())
                } else {
                    Ok(())
                }
            }
            (ActionKind::SpawnKnife { .. }, ActionResult::Cancelled) => Ok(()),
            (ActionKind::Remove { handle }, ActionResult::Removed(gone)) => {
                self.removing.remove(&handle);
                if gone {
                    self.retired.remove(&handle);
                }
                Ok(())
            }
            (ActionKind::SpawnKnife { task, .. }, ActionResult::Removed(_)) => Err(Fault::operation_for_slot(
                "throwing_knives.spawn",
                task.player.slot,
                format!("pawn={}: unexpected removal result", task.player.pawn_handle),
            )),
            (ActionKind::Remove { handle }, result) => {
                self.removing.remove(&handle);
                let mut diagnostic = format!("handle={handle}: unexpected projectile removal result");
                if let ActionResult::Spawned { created, result } = result {
                    self.retired.extend(created.filter(|handle| !self.tracked.contains_key(handle)));
                    diagnostic.push_str(&format!(" (created={created:?})"));
                    if let Err(error) = result {
                        return Err(error.context(diagnostic));
                    }
                }
                Err(Fault::operation("projectile.removal", diagnostic))
            }
        }
    }

    fn retire_unaccepted_trail(&mut self, knife: &SpawnedKnife) {
        self.retired.extend(knife.trail.as_ref().and_then(|result| match result {
            Ok(trail) => Some(trail.handle),
            Err(fault) => fault.handle,
        }));
    }

    pub fn update_trails(&mut self) {
        self.trails.retain(|projectile, trail| {
            let alive = self.tracked.contains_key(projectile) && s2sdk::IsValidEntHandle(*projectile) && trail.update(*projectile);
            if !alive {
                self.retired.insert(trail.handle);
            }
            alive
        });
    }

    pub fn cleanup_actions(&mut self) -> Vec<Action> {
        self.trails.retain(|projectile, trail| {
            if self.tracked.contains_key(projectile) {
                true
            } else {
                self.retired.insert(trail.handle);
                false
            }
        });
        self.cleanup_actions_with(s2sdk::IsValidEntHandle)
    }

    fn cleanup_actions_with(&mut self, mut valid: impl FnMut(i32) -> bool) -> Vec<Action> {
        self.retired.retain(|handle| {
            if valid(*handle) {
                true
            } else {
                crate::touch::forget(*handle);
                false
            }
        });
        let handles = self
            .retired
            .iter()
            .copied()
            .filter(|handle| !self.removing.contains(handle))
            .collect::<Vec<_>>();
        handles
            .into_iter()
            .map(|handle| {
                self.removing.insert(handle);
                self.action(ActionKind::Remove { handle })
            })
            .collect()
    }

    /// Includes retired knives awaiting deletion; they are never native smoke.
    pub(crate) fn manages_projectile(&self, handle: i32) -> bool {
        self.tracked.contains_key(&handle) || self.retired.contains(&handle) || self.removing.contains(&handle)
    }

    pub fn is_clean(&self) -> bool {
        self.tracked.is_empty()
            && self.trails.is_empty()
            && self.retired.is_empty()
            && self.removing.is_empty()
            && self.pending_actions.is_empty()
            && self.pending_knives.is_empty()
            && self.active_impact.is_none()
    }

    pub fn claim_damage(
        &mut self,
        damage: &Damage,
        round: RoundGeneration,
        players: &PlayerTracker,
        dodgeball_mode: bool,
        knives: KnifeModes,
    ) -> Claim {
        if self.synthetic_impact(damage).is_some() {
            return Claim::Ignore;
        }
        if self.retired.contains(&damage.inflictor) {
            return Claim::Block {
                projectile: damage.inflictor,
                remove: s2sdk::IsValidEntHandle(damage.inflictor),
            };
        }
        if !self.tracked.contains_key(&damage.inflictor) && dodgeball_mode && is_decoy(damage.inflictor) {
            if self.baseline_decoys.contains(&damage.inflictor) {
                self.retired.insert(damage.inflictor);
                return Claim::Block {
                    projectile: damage.inflictor,
                    remove: true,
                };
            }
            let task = decoy_thrower(damage.inflictor).and_then(|thrower| self.pending_decoy_task(thrower, round, players));
            if let Some(task) = task {
                self.pending_decoys.retain(|pending| pending.task != task);
                self.tracked.insert(
                    damage.inflictor,
                    Tracked {
                        task,
                        kind: TrackedKind::Dodgeball,
                        expires_at: None,
                        claimed: false,
                        last_velocity: None,
                    },
                );
                self.seen_decoys.insert(damage.inflictor);
            } else {
                self.retired.insert(damage.inflictor);
                return Claim::Block {
                    projectile: damage.inflictor,
                    remove: true,
                };
            }
        }
        let Some(projectile) = self.tracked.get_mut(&damage.inflictor) else {
            return Claim::Ignore;
        };
        if projectile.blocks_self_hit(damage.victim) {
            return Claim::Block {
                projectile: damage.inflictor,
                remove: false,
            };
        }
        if !claim_tracked_once(projectile) {
            return Claim::Block {
                projectile: damage.inflictor,
                remove: false,
            };
        }
        let tracked = *projectile;
        let mode_enabled = match tracked.kind {
            TrackedKind::Dodgeball => dodgeball_mode,
            TrackedKind::Knife { fan, .. } => knives.enables(fan),
        };
        if !mode_enabled || !s2sdk::IsValidEntHandle(damage.inflictor) {
            self.retired.insert(damage.inflictor);
            return Claim::Block {
                projectile: damage.inflictor,
                remove: true,
            };
        }
        if valid_task(tracked.task, round, players).is_none() {
            self.retired.insert(damage.inflictor);
            return Claim::Block {
                projectile: damage.inflictor,
                remove: true,
            };
        }
        let Some((victim, victim_task)) = live_player_task_for_handle(damage.victim, round, players) else {
            self.retired.insert(damage.inflictor);
            return Claim::Block {
                projectile: damage.inflictor,
                remove: true,
            };
        };
        let position = s2sdk::GetEntityAbsOrigin(damage.inflictor);
        let raw_velocity = s2sdk::GetEntityAbsVelocity(damage.inflictor);
        let Some(velocity) = effective_velocity(raw_velocity, tracked.last_velocity) else {
            self.retired.insert(damage.inflictor);
            return Claim::Block {
                projectile: damage.inflictor,
                remove: true,
            };
        };
        if !finite_vec(position) {
            self.retired.insert(damage.inflictor);
            return Claim::Block {
                projectile: damage.inflictor,
                remove: true,
            };
        }
        let (kind, amount, headshot) = match tracked.kind {
            TrackedKind::Dodgeball => (
                Kind::Dodgeball,
                funrounds_core::dodgeball_damage(s2sdk::GetClientHealth(victim.slot)),
                false,
            ),
            TrackedKind::Knife { settings, .. } => {
                let eye = s2sdk::GetClientEyePosition(victim.slot);
                let dir = trace_direction(position, raw_velocity, tracked.last_velocity, eye);
                let headshot =
                    damage.traced_head || damage.hit_group == 1 || trace_projectile_head_hit(damage.inflictor, victim.pawn_handle, position, dir);
                let (amount, headshot) = knife_damage(settings, headshot);
                (Kind::Knife, amount, headshot)
            }
        };
        if !amount.is_finite() || amount <= 0.0 {
            self.retired.insert(damage.inflictor);
            return Claim::Block {
                projectile: damage.inflictor,
                remove: true,
            };
        }
        Claim::Apply(Impact {
            task: tracked.task,
            projectile: damage.inflictor,
            victim,
            victim_task,
            kind,
            amount,
            headshot,
            force: velocity,
            hit_position: position,
        })
    }

    pub fn dodgeball_owner(&self, handle: i32) -> Option<PlayerTask> {
        self.tracked
            .get(&handle)
            .filter(|tracked| matches!(tracked.kind, TrackedKind::Dodgeball))
            .map(|tracked| tracked.task)
    }

    pub fn claim_touch(
        &mut self,
        entity_handle: i32,
        other_handle: i32,
        round: RoundGeneration,
        players: &PlayerTracker,
        context: TouchContext,
    ) -> Claim {
        if self.retired.contains(&entity_handle) {
            return Claim::Block {
                projectile: entity_handle,
                remove: s2sdk::IsValidEntHandle(entity_handle),
            };
        }
        let Some(tracked) = self.tracked.get(&entity_handle).copied() else {
            return Claim::Ignore;
        };
        if matches!(tracked.kind, TrackedKind::Dodgeball) {
            if !context.dodgeball_enabled || !s2sdk::IsValidEntHandle(entity_handle) || valid_task(tracked.task, round, players).is_none() {
                self.retired.insert(entity_handle);
                return Claim::Block {
                    projectile: entity_handle,
                    remove: true,
                };
            }
            if tracked.claimed {
                return Claim::Block {
                    projectile: entity_handle,
                    remove: false,
                };
            }
            let Some((victim, victim_task)) = live_player_task_for_handle(other_handle, round, players) else {
                if !context.remove_dodgeball_on_world_hit {
                    return Claim::Ignore;
                }
                self.retired.insert(entity_handle);
                if let Some(projectile) = self.tracked.get_mut(&entity_handle) {
                    projectile.claimed = true;
                }
                return Claim::Block {
                    projectile: entity_handle,
                    remove: true,
                };
            };
            let position = s2sdk::GetEntityAbsOrigin(entity_handle);
            let velocity = s2sdk::GetEntityAbsVelocity(entity_handle);
            let amount = funrounds_core::dodgeball_damage(s2sdk::GetClientHealth(victim.slot));
            if !finite_vec(position) || !finite_vec(velocity) || length_squared(velocity) <= f32::EPSILON || !amount.is_finite() || amount <= 0.0 {
                self.retired.insert(entity_handle);
                if let Some(projectile) = self.tracked.get_mut(&entity_handle) {
                    projectile.claimed = true;
                }
                return Claim::Block {
                    projectile: entity_handle,
                    remove: true,
                };
            }
            let projectile = self.tracked.get_mut(&entity_handle).expect("dodgeball was read above");
            if !claim_tracked_once(projectile) {
                return Claim::Block {
                    projectile: entity_handle,
                    remove: false,
                };
            }
            return Claim::Apply(Impact {
                task: tracked.task,
                projectile: entity_handle,
                victim,
                victim_task,
                kind: Kind::Dodgeball,
                amount,
                headshot: false,
                force: velocity,
                hit_position: position,
            });
        }
        let TrackedKind::Knife { fan, settings } = tracked.kind else {
            return Claim::Ignore;
        };
        if tracked.blocks_self_hit(other_handle) {
            return Claim::Block {
                projectile: entity_handle,
                remove: false,
            };
        }
        if tracked.claimed {
            return Claim::Block {
                projectile: entity_handle,
                remove: false,
            };
        }
        if !context.knives.enables(fan)
            || !s2sdk::IsValidEntHandle(entity_handle)
            || tracked.expires_at.is_some_and(|expires_at| s2sdk::GetGameTime() >= expires_at)
            || valid_task(tracked.task, round, players).is_none()
        {
            self.retired.insert(entity_handle);
            return Claim::Block {
                projectile: entity_handle,
                remove: true,
            };
        }

        // World and prop contacts keep their native physics response.
        // Only live players and validated damageable chickens can claim damage.
        let position = s2sdk::GetEntityAbsOrigin(entity_handle);
        let raw_velocity = s2sdk::GetEntityAbsVelocity(entity_handle);
        let velocity = effective_velocity(raw_velocity, tracked.last_velocity).unwrap_or(raw_velocity);
        if let Some(victim) = live_player_task_for_handle(other_handle, round, players) {
            let eye = s2sdk::GetClientEyePosition(victim.0.slot);
            let dir = trace_direction(position, raw_velocity, tracked.last_velocity, eye);
            let headshot = trace_projectile_head_hit(entity_handle, victim.0.pawn_handle, position, dir);
            let Some(impact) = knife_impact(settings, tracked.task, entity_handle, victim, position, velocity, headshot) else {
                return Claim::Ignore;
            };
            if impact.amount == 0.0 {
                self.retired.insert(entity_handle);
                return Claim::Block {
                    projectile: entity_handle,
                    remove: true,
                };
            }
            let Some(projectile) = self.tracked.get_mut(&entity_handle) else {
                return Claim::Ignore;
            };
            if !claim_tracked_once(projectile) {
                return Claim::Block {
                    projectile: entity_handle,
                    remove: false,
                };
            }
            return Claim::Apply(impact);
        }
        if !context.damageable_chicken || other_handle == entity_handle || !s2sdk::IsValidEntHandle(other_handle) {
            return Claim::Ignore;
        }
        let Some(impact) = knife_chicken_impact(settings.body_damage, tracked.task, entity_handle, other_handle, position, velocity) else {
            return Claim::Ignore;
        };
        if impact.amount == 0.0 {
            self.retired.insert(entity_handle);
            return Claim::Block {
                projectile: entity_handle,
                remove: true,
            };
        }
        let Some(projectile) = self.tracked.get_mut(&entity_handle) else {
            return Claim::Ignore;
        };
        if !claim_tracked_once(projectile) {
            return Claim::Block {
                projectile: entity_handle,
                remove: false,
            };
        }
        Claim::DamageChicken(impact)
    }

    // The native damage action can synchronously re-enter the damage hook. Match only that exact pair.
    pub fn begin_native_impact(&mut self, impact: Impact) -> bool {
        if self.active_impact.is_some()
            || !self
                .tracked
                .get(&impact.projectile)
                .is_some_and(|tracked| tracked.claimed && tracked.task == impact.task)
        {
            return false;
        }
        self.active_impact = Some(impact);
        true
    }

    pub fn synthetic_impact(&self, damage: &Damage) -> Option<Impact> {
        self.active_impact.filter(|impact| impact_matches_damage(*impact, damage))
    }

    pub fn attribute_synthetic_impact(&self, damage: &mut Damage) -> Option<Impact> {
        let impact = self.synthetic_impact(damage)?;
        if impact.kind == Kind::Knife {
            damage.weapon_class = Some(KNIFE_WEAPON_CLASS.to_owned());
            // The collision, not the thrower's current weapon or aim, owns this hit.
            damage.weapon_kind = 2;
            damage.traced_head = impact.headshot;
            damage.hit_group = if impact.headshot { 1 } else { 0 };
        }
        Some(impact)
    }

    pub fn active_knife_death(&self, victim: i32, attacker: i32) -> bool {
        self.active_impact.is_some_and(|impact| {
            impact.kind == Kind::Knife
                && impact.victim.slot == victim
                && impact.victim_task.player.slot == victim
                && impact.task.player.slot == attacker
        })
    }

    pub fn finish_native_impact(&mut self, impact: Impact) {
        if self.active_impact == Some(impact) {
            self.active_impact = None;
        }
        let handle = self
            .tracked
            .get(&impact.projectile)
            .is_some_and(|tracked| tracked.task == impact.task && tracked.claimed)
            .then(|| self.tracked.remove(&impact.projectile))
            .flatten()
            .map(|_| impact.projectile);
        if handle.is_some() && s2sdk::IsValidEntHandle(impact.projectile) {
            self.retired.insert(impact.projectile);
        }
    }

    pub fn chicken_impact_current(&self, impact: ChickenImpact, round: RoundGeneration, players: &PlayerTracker) -> bool {
        impact.task.round == round
            && s2sdk::IsValidEntHandle(impact.projectile)
            && self
                .tracked
                .get(&impact.projectile)
                .is_some_and(|tracked| matches!(tracked.kind, TrackedKind::Knife { .. }) && tracked.claimed && tracked.task == impact.task)
            && valid_task(impact.task, round, players).is_some()
    }

    pub fn finish_chicken_impact(&mut self, impact: ChickenImpact) {
        if self
            .tracked
            .get(&impact.projectile)
            .is_some_and(|tracked| tracked.task == impact.task && matches!(tracked.kind, TrackedKind::Knife { .. }) && tracked.claimed)
        {
            self.retire(impact.projectile);
        }
    }

    pub fn sweep(&mut self, now: f32, round: RoundGeneration, players: &PlayerTracker) {
        let active_handle = self.active_impact.map(|impact| impact.projectile);
        let stale = self
            .tracked
            .iter_mut()
            .filter_map(|(handle, tracked)| {
                let valid = s2sdk::IsValidEntHandle(*handle);
                if !tracked.claimed && valid && matches!(tracked.kind, TrackedKind::Knife { .. }) {
                    let velocity = s2sdk::GetEntityAbsVelocity(*handle);
                    if finite_vec(velocity) && length_squared(velocity) > f32::EPSILON {
                        tracked.last_velocity = Some(velocity);
                    }
                }
                let expired = tracked.expires_at.is_some_and(|deadline| now >= deadline);
                let invalid_task = valid_task(tracked.task, round, players).is_none();
                (!tracked.claimed && (expired || invalid_task || !valid)).then_some(*handle)
            })
            .collect::<Vec<_>>();
        for handle in stale {
            if self.tracked.remove(&handle).is_some() {
                if s2sdk::IsValidEntHandle(handle) && Some(handle) != active_handle {
                    self.retired.insert(handle);
                } else {
                    crate::touch::forget(handle);
                    self.retired.remove(&handle);
                }
            }
        }
        self.pending_knives.retain(|pending| valid_task(pending.task, round, players).is_some());
    }

    fn pending_decoy_task(&self, thrower: i32, round: RoundGeneration, players: &PlayerTracker) -> Option<PlayerTask> {
        self.pending_decoys
            .iter()
            .find(|pending| pending.task.player.pawn_handle as i32 == thrower && task_matches_tracker(pending.task, round, players))
            .map(|pending| pending.task)
    }

    fn retire_decoys(&mut self, slot: i32, handles: impl IntoIterator<Item = i32>) {
        self.pending_decoys.retain(|pending| pending.task.player.slot != slot);
        let recent = self
            .recent_decoys
            .iter()
            .filter(|candidate| candidate.task.player.slot == slot)
            .map(|candidate| candidate.handle);
        self.retired.extend(recent);
        self.recent_decoys.retain(|candidate| candidate.task.player.slot != slot);
        self.retired.extend(handles);
    }

    pub(crate) fn knife_is_fan(&self, handle: i32) -> Option<bool> {
        match self.tracked.get(&handle)?.kind {
            TrackedKind::Knife { fan, .. } => Some(fan),
            TrackedKind::Dodgeball => None,
        }
    }

    pub(crate) fn retire_ordinary_knives(&mut self, owner: funrounds_core::PlayerIdentity) {
        self.pending_knives.retain(|pending| pending.task.player != owner);
        let handles = self
            .tracked
            .iter()
            .filter_map(|(handle, tracked)| {
                (matches!(tracked.kind, TrackedKind::Knife { fan: false, .. }) && tracked.task.player == owner).then_some(*handle)
            })
            .collect();
        self.retire_handles(handles);
    }

    pub fn retire_player(&mut self, slot: i32, pawn: Option<u32>) {
        let undiscovered = if pawn.is_some()
            && imports_available!(
                __s2sdk_GetFirstActiveEntity,
                __s2sdk_GetNextActiveEntity,
                __s2sdk_GetEntityClassname,
                __s2sdk_GetEntSchemaEnt2,
            ) {
            entity_handles(DECOY_PROJECTILE)
                .into_iter()
                .filter(|handle| decoy_thrower(*handle).is_some_and(|thrower| Some(thrower as u32) == pawn))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        self.retire_decoys(slot, undiscovered);
        self.pending_knives.retain(|pending| pending.task.player.slot != slot);
        let handles = self
            .tracked
            .iter()
            .filter_map(|(handle, tracked)| (tracked.task.player.slot == slot).then_some(*handle))
            .collect::<Vec<_>>();
        self.retire_handles(handles)
    }

    pub fn clear(&mut self) {
        self.retired.extend(self.trails.drain().map(|(_, trail)| trail.handle));
        self.pending_knives.clear();
        self.pending_decoys.clear();
        let handles = self
            .tracked
            .keys()
            .copied()
            .chain(self.recent_decoys.iter().map(|candidate| candidate.handle))
            .collect::<Vec<_>>();
        self.recent_decoys.clear();
        self.seen_decoys.clear();
        self.baseline_decoys.clear();
        self.retire_handles(handles)
    }

    pub fn retire(&mut self, handle: i32) -> bool {
        self.tracked.remove(&handle);
        self.seen_decoys.remove(&handle);
        self.baseline_decoys.remove(&handle);
        self.recent_decoys.retain(|candidate| candidate.handle != handle);
        if s2sdk::IsValidEntHandle(handle) {
            self.retired.insert(handle);
            false
        } else {
            crate::touch::forget(handle);
            self.retired.remove(&handle);
            true
        }
    }

    fn retire_handles(&mut self, handles: Vec<i32>) {
        for handle in handles {
            self.tracked.remove(&handle);
            self.seen_decoys.remove(&handle);
            self.baseline_decoys.remove(&handle);
            self.recent_decoys.retain(|candidate| candidate.handle != handle);
            if s2sdk::IsValidEntHandle(handle) {
                self.retired.insert(handle);
            } else {
                crate::touch::forget(handle);
                self.retired.remove(&handle);
            }
        }
    }
}

pub fn execute(action: Action, mut current: impl FnMut() -> bool) -> ActionResult {
    match action.kind {
        ActionKind::SpawnKnife { task, player, fan, settings } => {
            if !current() {
                return ActionResult::Cancelled;
            }
            let mut created = None;
            let result = spawn_knife(task, player, fan, settings, &mut created, current).map(|mut knife| {
                if action.visuals {
                    let style = if fan.is_some() { TrailStyle::Fan } else { TrailStyle::Single };
                    knife.trail = Some(Trail::create(knife.handle, style));
                }
                knife
            });
            ActionResult::Spawned { created, result }
        }
        ActionKind::Remove { handle } => {
            if current() {
                remove_entity(handle);
            }
            ActionResult::Removed(engine_removal_acknowledged(handle))
        }
    }
}

fn spawn_knife(
    task: PlayerTask,
    player: LivePlayer,
    fan: Option<FanLaunch>,
    settings: ThrowingKnivesSettings,
    created: &mut Option<i32>,
    mut current: impl FnMut() -> bool,
) -> Result<SpawnedKnife, Fault> {
    if task.player.slot != player.slot || task.player.pawn_handle != player.pawn_handle as u32 || LivePlayer::resolve(player.slot) != Some(player) {
        return Err(Fault::cancelled("player identity changed before knife spawn"));
    }
    if !crate::damage::reflection_available() {
        return Err(Fault::mechanism(
            Mechanism::ProjectileDamage,
            "imomoe_native_base TakeEntityDamageWithWeapon unavailable",
        ));
    }
    if !Projectiles::capabilities(true).1.available() {
        return Err(Fault::mechanism(
            Mechanism::ThrowingKnives,
            "throwing-knife entity APIs or physics schemas unavailable",
        ));
    }

    let (angles, origin) = if let Some(fan) = fan {
        (fan.angles, fan.origin)
    } else {
        let angles = s2sdk::GetClientEyeAngles(player.slot);
        let eye = s2sdk::GetClientEyePosition(player.slot);
        (angles, add(eye, scale(forward(angles), 50.0)))
    };
    let mut velocity = scale(forward(angles), settings.speed);
    if settings.inherit_velocity {
        velocity = add(velocity, s2sdk::GetClientAbsVelocity(player.slot));
    }
    let model = match s2sdk::GetClientTeam(player.slot) {
        s2sdk::CSTeam::T => "weapons/models/knife/knife_default_t/weapon_knife_default_t.vmdl",
        _ => "weapons/models/knife/knife_default_ct/weapon_knife_default_ct.vmdl",
    };

    let failed = |error: String| Fault::operation_for_slot("throwing_knives.spawn", player.slot, error);
    let handle = s2sdk::CreateEntityByName(&Str::from_str(KNIFE_ENTITY));
    if !s2sdk::IsValidEntHandle(handle) {
        return Err(failed("could not create throwing-knife physics entity".into()));
    }
    *created = Some(handle);
    if !current() {
        return Err(Fault::cancelled("throwing-knife task cancelled during creation"));
    }
    let pointer = s2sdk::EntHandleToEntPointer(handle);
    if pointer == 0 {
        return Err(failed("throwing-knife grenade pointer unavailable before spawn".into()));
    }
    s2sdk::SetEntityOwner(handle, player.pawn_handle);
    s2sdk::SetEntSchemaEnt2(
        pointer,
        &Str::from_str(DECOY_THROWER_CLASS),
        &Str::from_str("m_hThrower"),
        player.pawn_handle,
        true,
        0,
    );
    s2sdk::SetEntSchema2(
        pointer,
        &Str::from_str("CBaseEntity"),
        &Str::from_str("m_iTeamNum"),
        s2sdk::GetClientTeam(player.slot) as i32 as i64,
        true,
        0,
    );
    let keys = plugify::Arr::from(vec!["classname".to_owned()]);
    let values = plugify::Arr::from(vec![plugify::Any::from("weapon_knife_projectile")]);
    s2sdk::DispatchSpawn2(handle, &keys, &values);
    if !current() {
        return Err(Fault::cancelled("throwing-knife task cancelled during spawn"));
    }
    if !s2sdk::IsValidEntHandle(handle) {
        return Err(failed("throwing-knife entity disappeared during spawn".into()));
    }
    let pointer = s2sdk::EntHandleToEntPointer(handle);
    if pointer == 0 || s2sdk::GetEntSchemaEnt2(pointer, &Str::from_str(DECOY_THROWER_CLASS), &Str::from_str("m_hThrower"), 0) != player.pawn_handle {
        return Err(failed("throwing-knife grenade lost its thrower during spawn".into()));
    }
    s2sdk::SetEntityModel(handle, &Str::from_str(model));
    s2sdk::SetEntityMoveType(handle, s2sdk::MoveType::Flygravity);
    if s2sdk::GetEntityMoveType(handle) != s2sdk::MoveType::Flygravity {
        return Err(failed("throwing-knife MoveType did not change to Flygravity".into()));
    }
    s2sdk::SetEntityGravity(handle, settings.gravity);
    include_player_interaction(handle).map_err(failed)?;
    crate::imomoe_native_base::SetEntityDefaultCollisionGroup(handle);
    set_elasticity(handle, settings.elasticity).map_err(failed)?;
    if !disable_grenade_think(pointer) {
        return Err(failed("throwing-knife grenade think was not disabled".into()));
    }
    s2sdk::SetEntityAngVelocity(handle, &Vec3 { x: 4000.0, y: 0.0, z: 0.0 });
    if !current() {
        return Err(Fault::cancelled("throwing-knife task cancelled before Touch subscription"));
    }
    if !crate::hook_knife_touch(handle) {
        return Err(Fault::mechanism(
            Mechanism::ThrowingKnives,
            "could not hook the knife's concrete native Touch implementation",
        ));
    }
    s2sdk::TeleportEntity(handle, &origin, &angles, &velocity);
    if !current() {
        return Err(Fault::cancelled("throwing-knife task cancelled during teleport"));
    }
    if !s2sdk::IsValidEntHandle(handle) {
        return Err(failed("throwing-knife entity disappeared during teleport".into()));
    }
    Ok(SpawnedKnife {
        task,
        handle,
        expires_at: s2sdk::GetGameTime() + settings.lifetime_seconds,
        velocity,
        trail: None,
    })
}

pub(crate) fn disable_grenade_think(pointer: usize) -> bool {
    let class = Str::from_str("CBaseEntity");
    let member = Str::from_str("m_nNextThinkTick");
    s2sdk::SetEntSchema2(pointer, &class, &member, -1, false, 0);
    s2sdk::GetEntSchema2(pointer, &class, &member, 0) == -1
}

pub fn apply_impact(impact: Impact) -> Result<i32, Fault> {
    let damage_type = match impact.kind {
        Kind::Dodgeball => crate::damage::DMG_BLAST,
        Kind::Knife => crate::damage::DMG_SLASH,
    };
    crate::damage::apply_native_damage(
        crate::damage::NativeDamageCall {
            victim: impact.victim.pawn_handle,
            inflictor: impact.projectile,
            attacker: impact.task.player.pawn_handle as i32,
            force: &impact.force,
            position: &impact.hit_position,
            amount: impact.amount,
            damage_type,
            weapon: -1,
            skip_plugin_rules: false,
        },
        Mechanism::ProjectileDamage,
        "imomoe_native_base TakeEntityDamageWithWeapon rejected projectile damage",
    )
}

pub fn apply_chicken_impact(impact: ChickenImpact) -> Result<i32, Fault> {
    crate::damage::apply_native_damage(
        crate::damage::NativeDamageCall {
            victim: impact.chicken,
            inflictor: impact.projectile,
            attacker: impact.task.player.pawn_handle as i32,
            force: &impact.force,
            position: &impact.hit_position,
            amount: impact.amount,
            damage_type: crate::damage::DMG_SLASH,
            weapon: -1,
            skip_plugin_rules: false,
        },
        Mechanism::ProjectileDamage,
        "imomoe_native_base TakeEntityDamageWithWeapon rejected throwing-knife chicken damage",
    )
}

pub fn remove_entity(handle: i32) {
    crate::touch::forget(handle);
    if s2sdk::IsValidEntHandle(handle) {
        s2sdk::RemoveEntity(handle);
    }
}

fn valid_task(task: PlayerTask, round: RoundGeneration, players: &PlayerTracker) -> Option<LivePlayer> {
    let player = LivePlayer::resolve(task.player.slot)?;
    (player.pawn_handle as u32 == task.player.pawn_handle && task_matches_tracker(task, round, players)).then_some(player)
}

fn task_matches_tracker(task: PlayerTask, round: RoundGeneration, players: &PlayerTracker) -> bool {
    players.validates(task, round, task.player.pawn_handle)
}

fn claim_once(claimed: &mut bool) -> bool {
    if *claimed {
        false
    } else {
        *claimed = true;
        true
    }
}

fn claim_tracked_once(projectile: &mut Tracked) -> bool {
    claim_once(&mut projectile.claimed)
}

fn needs_dodgeball_touch(projectile: Tracked, touch_registered: bool) -> bool {
    matches!(projectile.kind, TrackedKind::Dodgeball) && !projectile.claimed && !touch_registered
}

fn knife_damage(settings: ThrowingKnivesSettings, headshot: bool) -> (f32, bool) {
    (if headshot { settings.head_damage } else { settings.body_damage }, headshot)
}

fn effective_velocity(current: Vec3, last: Option<Vec3>) -> Option<Vec3> {
    if finite_vec(current) && length_squared(current) > f32::EPSILON {
        Some(current)
    } else {
        last.filter(|&v| finite_vec(v) && length_squared(v) > f32::EPSILON)
    }
}

fn trace_direction(position: Vec3, current_velocity: Vec3, last_velocity: Option<Vec3>, victim_eye: Vec3) -> Vec3 {
    let current_ok = finite_vec(current_velocity) && length_squared(current_velocity) > f32::EPSILON;
    let last_ok = last_velocity.filter(|&v| finite_vec(v) && length_squared(v) > f32::EPSILON);
    match (current_ok, last_ok) {
        (true, Some(prev)) if finite_vec(position) && finite_vec(victim_eye) => {
            let to_victim = Vec3 {
                x: victim_eye.x - position.x,
                y: victim_eye.y - position.y,
                z: victim_eye.z - position.z,
            };
            if length_squared(to_victim) > f32::EPSILON && dot(current_velocity, to_victim) < 0.0 {
                prev
            } else {
                current_velocity
            }
        }
        (true, _) => current_velocity,
        (false, Some(prev)) => prev,
        (false, None) => current_velocity,
    }
}

fn trace_projectile_head_hit(projectile: i32, victim_pawn: i32, position: Vec3, direction: Vec3) -> bool {
    if !finite_vec(position) || !finite_vec(direction) || length_squared(direction) <= f32::EPSILON {
        return false;
    }
    let Some(trace) = (unsafe { std::ptr::addr_of!(crate::imomoe_native_base::__imomoe_native_base_TraceProjectileHeadHit).read() }) else {
        return false;
    };
    unsafe { trace(projectile, victim_pawn, &position, &direction, KNIFE_HEAD_TRACE_DISTANCE) }
}

fn knife_impact(
    settings: ThrowingKnivesSettings,
    task: PlayerTask,
    projectile: i32,
    (victim, victim_task): (LivePlayer, PlayerTask),
    position: Vec3,
    velocity: Vec3,
    headshot: bool,
) -> Option<Impact> {
    if victim.slot != victim_task.player.slot
        || victim.pawn_handle as u32 != victim_task.player.pawn_handle
        || task.round != victim_task.round
        || !finite_vec(position)
        || !finite_vec(velocity)
        || length_squared(velocity) <= f32::EPSILON
    {
        return None;
    }
    let (amount, headshot) = knife_damage(settings, headshot);
    Some(Impact {
        task,
        projectile,
        victim,
        victim_task,
        kind: Kind::Knife,
        amount,
        headshot,
        force: velocity,
        hit_position: position,
    })
}

fn knife_chicken_impact(amount: f32, task: PlayerTask, projectile: i32, chicken: i32, position: Vec3, velocity: Vec3) -> Option<ChickenImpact> {
    if !finite_vec(position) || !finite_vec(velocity) || length_squared(velocity) <= f32::EPSILON {
        return None;
    }
    Some(ChickenImpact {
        task,
        projectile,
        chicken,
        amount,
        force: velocity,
        hit_position: position,
    })
}

fn impact_matches_damage(impact: Impact, damage: &Damage) -> bool {
    impact.projectile == damage.inflictor
        && impact.victim.pawn_handle == damage.victim
        && impact.task.player.pawn_handle as i32 == damage.attacker
        && (impact.amount - damage.amount).abs() <= 0.01
}

fn live_player_for_handle(handle: i32) -> Option<LivePlayer> {
    LivePlayer::resolve_pawn_owner(handle)
}

fn live_player_task_for_handle(handle: i32, round: RoundGeneration, players: &PlayerTracker) -> Option<(LivePlayer, PlayerTask)> {
    let victim = live_player_for_handle(handle)?;
    let task = PlayerTask {
        round,
        player: players.identity(victim.slot)?,
    };
    if victim.pawn_handle as u32 != task.player.pawn_handle {
        return None;
    }
    task_matches_tracker(task, round, players).then_some((victim, task))
}

fn decoy_thrower(handle: i32) -> Option<i32> {
    if !s2sdk::IsValidEntHandle(handle) {
        return None;
    }
    let thrower = s2sdk::GetEntSchemaEnt2(
        s2sdk::EntHandleToEntPointer(handle),
        &Str::from_str(DECOY_THROWER_CLASS),
        &Str::from_str("m_hThrower"),
        0,
    );
    s2sdk::IsValidEntHandle(thrower).then_some(thrower)
}

fn current_thrower_task(handle: i32, round: RoundGeneration, players: &PlayerTracker) -> Option<PlayerTask> {
    let thrower = decoy_thrower(handle)?;
    (0..s2sdk::GetMaxClients()).find_map(|slot| {
        let player = LivePlayer::resolve(slot)?;
        let identity = players.identity(slot)?;
        (thrower == player.pawn_handle).then_some(PlayerTask { round, player: identity })
    })
}

fn is_decoy(handle: i32) -> bool {
    if !s2sdk::IsValidEntHandle(handle) {
        return false;
    }
    matches!(s2sdk::GetEntityClassname(handle).to_string().as_str(), DECOY_PROJECTILE | "weapon_decoy")
}

fn player_collision_mask(mask: u64) -> u64 {
    mask | CONTENTS_PLAYER
}

fn include_player_interaction(handle: i32) -> Result<(), String> {
    let entity = s2sdk::EntHandleToEntPointer(handle);
    if entity == 0 {
        return Err("throwing-knife projectile pointer is invalid before collision setup".into());
    }
    let collision = s2sdk::GetEntSchema2(entity, &Str::from_str("CBaseEntity"), &Str::from_str("m_pCollision"), 0) as usize;
    if collision == 0 {
        return Err("throwing-knife projectile has no collision property".into());
    }
    let attributes = s2sdk::GetEntSchema2(collision, &Str::from_str("CCollisionProperty"), &Str::from_str("m_collisionAttribute"), 0) as usize;
    if attributes == 0 {
        return Err("throwing-knife projectile has no collision attributes".into());
    }
    let class = Str::from_str("VPhysicsCollisionAttribute_t");
    let field = Str::from_str("m_nInteractsWith");
    let original = s2sdk::GetEntSchema2(attributes, &class, &field, 0) as u64;
    let updated = player_collision_mask(original);
    s2sdk::SetEntSchema2(attributes, &class, &field, updated as i64, false, 0);
    let actual = s2sdk::GetEntSchema2(attributes, &class, &field, 0) as u64;
    if actual != updated {
        return Err(format!(
            "throwing-knife player collision mask failed: expected={updated:#x}, actual={actual:#x}"
        ));
    }
    Ok(())
}

fn set_elasticity(handle: i32, elasticity: f32) -> Result<(), String> {
    let pointer = s2sdk::EntHandleToEntPointer(handle);
    if pointer == 0 {
        return Err("throwing-knife entity pointer unavailable".into());
    }
    let class = Str::from_str(ELASTICITY_CLASS);
    let field = Str::from_str(ELASTICITY_FIELD);
    s2sdk::SetEntSchemaFloat2(pointer, &class, &field, f64::from(elasticity), true, 0);
    let value = s2sdk::GetEntSchemaFloat2(pointer, &class, &field, 0) as f32;
    if !value.is_finite() || (value - elasticity).abs() > 0.001 {
        return Err("throwing-knife elasticity write failed".into());
    }
    Ok(())
}

pub(crate) fn forward(angles: Vec3) -> Vec3 {
    let pitch = angles.x.to_radians();
    let yaw = angles.y.to_radians();
    Vec3 {
        x: pitch.cos() * yaw.cos(),
        y: pitch.cos() * yaw.sin(),
        z: -pitch.sin(),
    }
}

fn add(left: Vec3, right: Vec3) -> Vec3 {
    Vec3 {
        x: left.x + right.x,
        y: left.y + right.y,
        z: left.z + right.z,
    }
}

fn scale(vector: Vec3, scalar: f32) -> Vec3 {
    Vec3 {
        x: vector.x * scalar,
        y: vector.y * scalar,
        z: vector.z * scalar,
    }
}

fn length_squared(vector: Vec3) -> f32 {
    vector.x * vector.x + vector.y * vector.y + vector.z * vector.z
}

fn dot(left: Vec3, right: Vec3) -> f32 {
    left.x * right.x + left.y * right.y + left.z * right.z
}

fn finite_vec(vector: Vec3) -> bool {
    vector.x.is_finite() && vector.y.is_finite() && vector.z.is_finite()
}

#[cfg(test)]
mod tests {
    use super::*;
    use funrounds_core::v2::{Capabilities, Config, OverlayPriority, OverlayStack, RoundController};

    const TEST_PROJECTILE: i32 = 0x3300;
    const TEST_CHICKEN: i32 = 0x3301;
    const TEST_ATTACKER_PAWN: i32 = 0x1100;
    const TEST_VICTIM_PAWN: i32 = 0x2201;

    #[test]
    fn knife_fire_event_matches_exact_item_definition_names_with_or_without_prefix() {
        for weapon in KNIFE_FIRE_WEAPON_NAMES {
            assert!(super::knife_fire_event(weapon), "bare alias {weapon}");
            assert!(!crate::effects::firearm_event(weapon), "knife alias {weapon} is not firearm fire");
            let prefixed = format!("weapon_{weapon}");
            assert!(super::knife_fire_event(&prefixed), "prefixed alias {prefixed}");
            assert!(!crate::effects::firearm_event(&prefixed), "knife alias {prefixed} is not firearm fire");
        }
        for weapon in [
            "knifegg",
            "weapon_knifegg",
            "weapon_knife_server",
            "knife_unknown",
            "weapon_knife_unknown",
            "weapon_ak47",
            "weapon_weapon_knife",
        ] {
            assert!(!super::knife_fire_event(weapon), "non-knife alias {weapon}");
        }
    }

    unsafe extern "C" fn test_max_clients() -> i32 {
        3
    }

    unsafe extern "C" fn test_client_in_game(slot: i32) -> bool {
        matches!(slot, 1 | 2)
    }

    unsafe extern "C" fn test_client_alive(slot: i32) -> bool {
        matches!(slot, 1 | 2)
    }

    unsafe extern "C" fn test_client_health(slot: i32) -> i32 {
        match slot {
            1 => 100,
            2 => 100,
            _ => 0,
        }
    }

    unsafe extern "C" fn test_client_pawn(slot: i32) -> usize {
        match slot {
            1 => TEST_ATTACKER_PAWN as usize,
            2 => TEST_VICTIM_PAWN as usize,
            _ => 0,
        }
    }

    unsafe extern "C" fn alias_client_pawn(slot: i32) -> usize {
        match slot {
            0 => TEST_ATTACKER_PAWN as usize,
            1 | 2 => TEST_VICTIM_PAWN as usize,
            _ => 0,
        }
    }

    unsafe extern "C" fn alias_client_in_game(slot: i32) -> bool {
        matches!(slot, 0..=2)
    }

    unsafe extern "C" fn alias_client_alive(slot: i32) -> bool {
        matches!(slot, 0..=2)
    }

    unsafe extern "C" fn alias_client_health(slot: i32) -> i32 {
        if matches!(slot, 0..=2) { 100 } else { 0 }
    }

    unsafe extern "C" fn alias_slot_to_controller(slot: i32) -> i32 {
        match slot {
            0 => 0x1000,
            1 => 0x1001,
            2 => 0x1002,
            _ => -1,
        }
    }

    unsafe extern "C" fn test_pawn_reverse_controller(pointer: usize, class: &Str, field: &Str, _: i32) -> i32 {
        if class.as_str() != "CBasePlayerPawn" || field.as_str() != "m_hController" {
            return -1;
        }
        match pointer as i32 {
            TEST_ATTACKER_PAWN => 0x1001,
            TEST_VICTIM_PAWN => 0x1002,
            _ => -1,
        }
    }

    unsafe extern "C" fn alias_schema_offset(_: &Str, _: &Str) -> i32 {
        0
    }

    unsafe extern "C" fn test_slot_to_controller(slot: i32) -> i32 {
        match slot {
            1 => 0x1001,
            2 => 0x1002,
            _ => -1,
        }
    }

    unsafe extern "C" fn test_pointer_to_handle(pointer: usize) -> i32 {
        pointer as i32
    }

    unsafe extern "C" fn test_handle_to_pointer(handle: i32) -> usize {
        handle as usize
    }

    unsafe extern "C" fn test_valid_handle(handle: i32) -> bool {
        matches!(
            handle,
            0x1000 | 0x1001 | 0x1002 | TEST_ATTACKER_PAWN | TEST_VICTIM_PAWN | TEST_PROJECTILE | TEST_CHICKEN
        )
    }

    unsafe extern "C" fn test_entity_origin(_: i32) -> Vec3 {
        Vec3 { x: 10.0, y: 20.0, z: 30.0 }
    }

    unsafe extern "C" fn test_entity_velocity(_: i32) -> Vec3 {
        Vec3 { x: 400.0, y: 0.0, z: 0.0 }
    }

    unsafe extern "C" fn test_client_eye_position(_: i32) -> Vec3 {
        Vec3 { x: 100.0, y: 20.0, z: 30.0 }
    }

    fn install_claim_imports() {
        unsafe {
            s2sdk::__s2sdk_GetMaxClients = Some(test_max_clients);
            s2sdk::__s2sdk_IsClientInGame = Some(test_client_in_game);
            s2sdk::__s2sdk_IsClientAlive = Some(test_client_alive);
            s2sdk::__s2sdk_GetClientHealth = Some(test_client_health);
            s2sdk::__s2sdk_GetClientPawn = Some(test_client_pawn);
            s2sdk::__s2sdk_GetClientEyePosition = Some(test_client_eye_position);
            s2sdk::__s2sdk_PlayerSlotToEntHandle = Some(test_slot_to_controller);
            s2sdk::__s2sdk_EntPointerToEntHandle = Some(test_pointer_to_handle);
            s2sdk::__s2sdk_EntHandleToEntPointer = Some(test_handle_to_pointer);
            s2sdk::__s2sdk_IsValidEntHandle = Some(test_valid_handle);
            s2sdk::__s2sdk_GetEntityAbsOrigin = Some(test_entity_origin);
            s2sdk::__s2sdk_GetEntityAbsVelocity = Some(test_entity_velocity);
            s2sdk::__s2sdk_GetEntSchemaEnt2 = Some(test_pawn_reverse_controller);
            s2sdk::__s2sdk_GetSchemaOffset = Some(alias_schema_offset);
        }
    }

    fn clear_claim_imports() {
        unsafe {
            s2sdk::__s2sdk_GetMaxClients = None;
            s2sdk::__s2sdk_IsClientInGame = None;
            s2sdk::__s2sdk_IsClientAlive = None;
            s2sdk::__s2sdk_GetClientHealth = None;
            s2sdk::__s2sdk_GetClientPawn = None;
            s2sdk::__s2sdk_GetClientEyePosition = None;
            s2sdk::__s2sdk_PlayerSlotToEntHandle = None;
            s2sdk::__s2sdk_EntPointerToEntHandle = None;
            s2sdk::__s2sdk_EntHandleToEntPointer = None;
            s2sdk::__s2sdk_IsValidEntHandle = None;
            s2sdk::__s2sdk_GetEntityAbsOrigin = None;
            s2sdk::__s2sdk_GetEntityAbsVelocity = None;
            s2sdk::__s2sdk_GetEntSchemaEnt2 = None;
            s2sdk::__s2sdk_GetSchemaOffset = None;
            crate::imomoe_native_base::__imomoe_native_base_TraceProjectileHeadHit = None;
        }
    }

    #[test]
    fn pawn_alias_resolves_owner_slot_instead_of_first_bot_slot() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        install_claim_imports();
        unsafe {
            s2sdk::__s2sdk_IsClientInGame = Some(alias_client_in_game);
            s2sdk::__s2sdk_IsClientAlive = Some(alias_client_alive);
            s2sdk::__s2sdk_GetClientHealth = Some(alias_client_health);
            s2sdk::__s2sdk_GetClientPawn = Some(alias_client_pawn);
            s2sdk::__s2sdk_PlayerSlotToEntHandle = Some(alias_slot_to_controller);
            s2sdk::__s2sdk_GetEntSchemaEnt2 = Some(test_pawn_reverse_controller);
            s2sdk::__s2sdk_GetSchemaOffset = Some(alias_schema_offset);
        }
        let mut players = PlayerTracker::default();
        assert!(players.connect(0));
        let attacker = players.spawn(0, 1, TEST_ATTACKER_PAWN as u32).unwrap();
        assert!(players.connect(1));
        let stale = players.spawn(1, 1, TEST_VICTIM_PAWN as u32).unwrap();
        assert!(players.connect(2));
        let owner = players.spawn(2, 1, TEST_VICTIM_PAWN as u32).unwrap();
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let (live, task) = live_player_task_for_handle(TEST_VICTIM_PAWN, round, &players).unwrap();
        assert_eq!(live.slot, 2);
        assert_eq!(task.player, owner);
        assert_ne!(task.player, stale);

        let mut projectiles = Projectiles::default();
        let throw_task = PlayerTask { round, player: attacker };
        projectiles.track_dodgeball_for_test(TEST_PROJECTILE, throw_task);
        let first_claim = projectiles.claim_damage(&dodgeball_damage(TEST_VICTIM_PAWN), round, &players, true, KnifeModes::default());
        let Claim::Apply(impact) = first_claim else {
            panic!("aliased pawn resolves to its real player's first hit")
        };
        assert_eq!(impact.victim_task.player, owner);
        assert!(projectiles.begin_native_impact(impact));
        let mut reentry = dodgeball_damage(TEST_VICTIM_PAWN);
        reentry.amount = impact.amount;
        assert_eq!(
            projectiles.claim_damage(&reentry, round, &players, true, KnifeModes::default()),
            Claim::Ignore
        );
        projectiles.finish_native_impact(impact);
        assert_eq!(
            projectiles.claim_damage(&dodgeball_damage(TEST_VICTIM_PAWN), round, &players, true, KnifeModes::default()),
            Claim::Block {
                projectile: TEST_PROJECTILE,
                remove: true
            }
        );

        let mut stale_only = PlayerTracker::default();
        assert!(stale_only.connect(1));
        stale_only.spawn(1, 1, TEST_VICTIM_PAWN as u32).unwrap();
        assert!(live_player_task_for_handle(TEST_VICTIM_PAWN, round, &stale_only).is_none());

        let mut old_pawn_identity = PlayerTracker::default();
        assert!(old_pawn_identity.connect(1));
        old_pawn_identity.spawn(1, 1, TEST_VICTIM_PAWN as u32).unwrap();
        assert!(old_pawn_identity.connect(2));
        old_pawn_identity.spawn(2, 1, 0x2222).unwrap();
        assert!(live_player_task_for_handle(TEST_VICTIM_PAWN, round, &old_pawn_identity).is_none());
        clear_claim_imports();
    }

    fn tracked_dodgeball(task: PlayerTask) -> Tracked {
        Tracked {
            task,
            kind: TrackedKind::Dodgeball,
            expires_at: None,
            claimed: false,
            last_velocity: None,
        }
    }

    fn dodgeball_damage(victim: i32) -> Damage {
        Damage {
            victim,
            attacker: TEST_ATTACKER_PAWN,
            inflictor: TEST_PROJECTILE,
            weapon_kind: 0,
            hit_group: 0,
            traced_head: false,
            amount: 0.0,
            damage_type: 0,
            weapon: -1,
            weapon_class: None,
            skip_plugin_rules: false,
        }
    }

    fn sample_task() -> (PlayerTracker, RoundController, funrounds_core::RoundKey, PlayerTask) {
        use rand::{SeedableRng, rngs::StdRng};

        let mut rounds = RoundController::new(None, Capabilities::default()).unwrap();
        let key = rounds.round_key(1);
        let mut rng = StdRng::seed_from_u64(1);
        assert!(rounds.start_round(key, true, &mut rng));
        let mut players = PlayerTracker::default();
        assert!(players.connect(1));
        let player = players.spawn(1, 1, 0x1100).unwrap();
        let task = PlayerTask {
            round: rounds.generation(),
            player,
        };
        (players, rounds, key, task)
    }

    fn sample_victim_task(players: &mut PlayerTracker, round: RoundGeneration, victim: LivePlayer) -> PlayerTask {
        assert!(players.connect(victim.slot));
        PlayerTask {
            round,
            player: players.spawn(victim.slot, 1, victim.pawn_handle as u32).unwrap(),
        }
    }

    fn queued_spawn(projectiles: &mut Projectiles) -> Action {
        let (_, _, _, task) = sample_task();
        projectiles.action(ActionKind::SpawnKnife {
            fan: None,
            settings: ThrowingKnivesSettings::default(),
            task,
            player: LivePlayer {
                slot: task.player.slot,
                controller_handle: 0x1200,
                pawn_handle: task.player.pawn_handle as i32,
            },
        })
    }

    #[test]
    fn duplicate_knife_completion_does_not_retire_the_existing_projectile() {
        let mut projectiles = Projectiles::default();
        let spawn = queued_spawn(&mut projectiles);
        let ActionKind::SpawnKnife { task, .. } = spawn.kind else {
            unreachable!()
        };
        let handle = 0x81001020u32 as i32;
        projectiles.tracked.insert(
            handle,
            Tracked {
                task,
                kind: TrackedKind::Knife {
                    fan: false,
                    settings: ThrowingKnivesSettings::default(),
                },
                expires_at: Some(10.0),
                claimed: false,
                last_velocity: None,
            },
        );
        let error = projectiles
            .action_finished(
                spawn,
                ActionResult::Spawned {
                    created: Some(handle),
                    result: Ok(SpawnedKnife {
                        task,
                        handle,
                        expires_at: 10.0,
                        velocity: Vec3::default(),
                        trail: None,
                    }),
                },
                true,
            )
            .unwrap_err();
        assert_eq!(error.scope, crate::fault::Scope::Operation("throwing_knives.spawn"));
        assert!(error.to_string().contains(&format!("knife={handle}")));
        assert!(projectiles.tracked.contains_key(&handle));
        assert!(projectiles.retired.is_empty());
        assert!(!projectiles.action_current(spawn));
    }

    #[test]
    fn failed_knife_creation_keeps_the_full_handle_until_a_later_cleanup_confirms_deletion() {
        let mut projectiles = Projectiles::default();
        let spawn = queued_spawn(&mut projectiles);
        let handle = 0x81001020u32 as i32;
        let failure = Fault::mechanism(Mechanism::ThrowingKnives, "Touch subscription failed");
        assert_eq!(
            projectiles.action_finished(
                spawn,
                ActionResult::Spawned {
                    created: Some(handle),
                    result: Err(failure.clone())
                },
                true
            ),
            Err(failure)
        );
        assert!(!projectiles.is_clean());
        let first = projectiles.cleanup_actions_with(|candidate| candidate == handle);
        assert_eq!(first.len(), 1);
        assert!(projectiles.cleanup_actions_with(|_| true).is_empty());
        projectiles.action_finished(first[0], ActionResult::Removed(false), true).unwrap();
        assert!(!projectiles.is_clean());
        let retry = projectiles.cleanup_actions_with(|candidate| candidate == handle);
        assert_eq!(retry.len(), 1);
        assert_ne!(first[0], retry[0]);
        projectiles.action_finished(first[0], ActionResult::Removed(true), true).unwrap();
        assert!(projectiles.action_current(retry[0]));
        assert!(!projectiles.is_clean());
        projectiles.action_finished(retry[0], ActionResult::Removed(true), true).unwrap();
        assert!(projectiles.is_clean());
    }

    #[test]
    fn cancelled_knife_creation_is_accounted_once_and_never_becomes_a_mechanism_failure() {
        let mut projectiles = Projectiles::default();
        let spawn = queued_spawn(&mut projectiles);
        projectiles.clear();
        assert!(!projectiles.is_clean());
        projectiles
            .action_finished(
                spawn,
                ActionResult::Spawned {
                    created: Some(1024),
                    result: Err(Fault::mechanism(Mechanism::ThrowingKnives, "old native result")),
                },
                false,
            )
            .unwrap();
        assert_eq!(projectiles.retired, HashSet::from([1024]));
        projectiles
            .action_finished(
                spawn,
                ActionResult::Spawned {
                    created: Some(2048),
                    result: Err(Fault::global("duplicate result")),
                },
                true,
            )
            .unwrap();
        assert_eq!(projectiles.retired, HashSet::from([1024]));
        assert!(projectiles.cleanup_actions_with(|_| false).is_empty());
        assert!(projectiles.is_clean());
    }

    #[test]
    fn cancelled_current_knife_creation_preserves_global_failure() {
        let mut projectiles = Projectiles::default();
        let action = queued_spawn(&mut projectiles);
        projectiles.clear();
        let fault = projectiles
            .action_finished(
                action,
                ActionResult::Spawned {
                    created: Some(1024),
                    result: Err(Fault::global("unknown ownership during cancelled native call")),
                },
                false,
            )
            .err()
            .unwrap();
        assert_eq!(fault.scope, crate::fault::Scope::Global);
        assert_eq!(projectiles.retired, HashSet::from([1024]));
        let mut faults = crate::fault::Faults::new(funrounds_core::Capabilities::default());
        faults.record(&fault);
        projectiles.cleanup_actions_with(|_| false);
        faults.finish_cleanup(projectiles.is_clean());
        assert_eq!(faults.recovery, crate::fault::Recovery::Stopped);
    }

    #[test]
    fn late_knife_and_remove_results_cannot_delete_a_reused_new_map_handle() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let mut projectiles = Projectiles::default();
        let old_spawn = queued_spawn(&mut projectiles);
        projectiles.retired.insert(1024);
        let old_remove = projectiles.cleanup_actions_with(|_| true)[0];
        projectiles.discard_map_state();
        let current = queued_spawn(&mut projectiles);
        projectiles.retired.insert(1024);
        let current_remove = projectiles.cleanup_actions_with(|_| true)[0];
        projectiles
            .action_finished(
                old_spawn,
                ActionResult::Spawned {
                    created: Some(1024),
                    result: Err(Fault::global("old map")),
                },
                true,
            )
            .unwrap();
        projectiles.action_finished(old_remove, ActionResult::Removed(true), true).unwrap();
        assert!(projectiles.action_current(current));
        assert!(projectiles.action_current(current_remove));
        assert_eq!(projectiles.retired, HashSet::from([1024]));
    }

    #[test]
    fn knife_angle_and_velocity_match_sourcepawn_launch_vector() {
        let forward = forward(Vec3 { x: 0.0, y: 90.0, z: 0.0 });
        assert!((forward.x).abs() < 0.0001);
        assert!((forward.y - 1.0).abs() < 0.0001);
        assert!(forward.z.abs() < 0.0001);
        let velocity = add(scale(forward, funrounds_core::THROWING_KNIFE_SPEED), Vec3 { x: 2.0, y: 3.0, z: 4.0 });
        assert!((velocity.x - 2.0).abs() < 0.001);
        assert!((velocity.y - 3503.0).abs() < 0.001);
        assert!((velocity.z - 4.0).abs() < 0.001);
    }

    #[test]
    fn knife_collision_mask_adds_player_layer_without_losing_existing_interactions() {
        let original = 0x2000_03001;
        let updated = player_collision_mask(original);
        assert_eq!(updated, 0x2000_43001);
        assert_eq!(updated & !CONTENTS_PLAYER, original);
        assert_eq!(player_collision_mask(updated), updated);
    }

    #[test]
    fn knife_touch_damage_uses_native_head_trace_and_last_velocity_fallback() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        install_claim_imports();

        static HEAD_TRACE_MATCH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        static LAST_TRACE_DIR_X: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

        unsafe extern "C" fn mock_head_trace(projectile: i32, victim: i32, _pos: &Vec3, dir: &Vec3, max_dist: f32) -> bool {
            assert_eq!(projectile, TEST_PROJECTILE);
            assert_eq!(victim, TEST_VICTIM_PAWN);
            assert_eq!(max_dist, KNIFE_HEAD_TRACE_DISTANCE);
            LAST_TRACE_DIR_X.store(dir.x as i32, std::sync::atomic::Ordering::SeqCst);
            HEAD_TRACE_MATCH.load(std::sync::atomic::Ordering::SeqCst)
        }
        unsafe extern "C" fn bounced_back_velocity(_: i32) -> Vec3 {
            Vec3 { x: -1200.0, y: 0.0, z: 0.0 }
        }

        unsafe {
            crate::imomoe_native_base::__imomoe_native_base_TraceProjectileHeadHit = Some(mock_head_trace);
        }

        let (mut players, _, _, task) = sample_task();
        let victim = LivePlayer {
            slot: 2,
            controller_handle: 0x1002,
            pawn_handle: TEST_VICTIM_PAWN,
        };
        let _victim_task = sample_victim_task(&mut players, task.round, victim);
        let settings = ThrowingKnivesSettings {
            body_damage: 45.0,
            head_damage: 90.0,
            ..ThrowingKnivesSettings::default()
        };
        let knife_touch = TouchContext {
            dodgeball_enabled: false,
            remove_dodgeball_on_world_hit: false,
            knives: KnifeModes { throwing: true, fan: false },
            damageable_chicken: false,
        };

        // 1. Headshot confirmed by native trace -> head_damage, headshot=true.
        HEAD_TRACE_MATCH.store(true, std::sync::atomic::Ordering::SeqCst);
        let mut head_proj = Projectiles::default();
        head_proj.tracked.insert(
            TEST_PROJECTILE,
            Tracked {
                task,
                kind: TrackedKind::Knife { fan: false, settings },
                expires_at: None,
                claimed: false,
                last_velocity: Some(Vec3 { x: 3500.0, y: 0.0, z: 0.0 }),
            },
        );
        unsafe { s2sdk::__s2sdk_GetEntityAbsVelocity = Some(bounced_back_velocity) };
        let Claim::Apply(head_impact) = head_proj.claim_touch(TEST_PROJECTILE, TEST_VICTIM_PAWN, task.round, &players, knife_touch) else {
            panic!("knife touch on player must enqueue impact");
        };
        assert!(head_impact.headshot);
        assert_eq!(head_impact.amount, 90.0);
        // Bounced-back velocity (-1200) points away from victim eye (100 - 10 = +90), so last_velocity (+3500) is traced.
        assert_eq!(LAST_TRACE_DIR_X.load(std::sync::atomic::Ordering::SeqCst), 3500);

        // 2. Non-head hitbox (e.g. chest / chicken) -> body_damage, headshot=false.
        HEAD_TRACE_MATCH.store(false, std::sync::atomic::Ordering::SeqCst);
        let mut body_proj = Projectiles::default();
        body_proj.tracked.insert(
            TEST_PROJECTILE,
            Tracked {
                task,
                kind: TrackedKind::Knife { fan: false, settings },
                expires_at: None,
                claimed: false,
                last_velocity: Some(Vec3 { x: 3500.0, y: 0.0, z: 0.0 }),
            },
        );
        unsafe { s2sdk::__s2sdk_GetEntityAbsVelocity = Some(test_entity_velocity) };
        let Claim::Apply(body_impact) = body_proj.claim_touch(TEST_PROJECTILE, TEST_VICTIM_PAWN, task.round, &players, knife_touch) else {
            panic!("knife touch on player body must enqueue impact");
        };
        assert!(!body_impact.headshot);
        assert_eq!(body_impact.amount, 45.0);
        assert_eq!(LAST_TRACE_DIR_X.load(std::sync::atomic::Ordering::SeqCst), 400);

        clear_claim_imports();
    }

    #[test]
    fn v2_knife_settings_survive_queueing_and_apply_to_chicken_touch_once() {
        use rand::{SeedableRng, rngs::StdRng};

        let config = Config::parse(
            r#"{
                "schema_version": 2,
                "modes": [{
                    "id": "knives",
                    "enabled": true,
                    "name": "Knives",
                    "description": "Ordinary and fan projectile policies",
                    "base": {
                        "loadout": { "knives": 1 },
                        "mechanisms": {
                            "throwing_knives": { "body_damage": 32, "allow_self_hit": false },
                            "knife_fan": { "knives": 4, "cooldown_seconds": 1, "knife": { "body_damage": 40 } }
                        }
                    }
                }]
            }"#,
        )
        .unwrap();
        let mut overlays = OverlayStack::default();
        overlays.push(OverlayPriority::ModeBase, &config.modes[0].base);
        let mechanisms = overlays.resolve(&mut StdRng::seed_from_u64(1)).mechanisms;
        let ordinary = mechanisms.throwing_knives.unwrap();
        let fan = mechanisms.knife_fan.unwrap().knife;

        unsafe extern "C" fn time() -> f32 {
            1.0
        }
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        install_claim_imports();
        unsafe { s2sdk::__s2sdk_GetGameTime = Some(time) };
        let (players, _rounds, _key, task) = sample_task();
        let player = LivePlayer::resolve(task.player.slot).unwrap();
        for (is_fan, settings, expected_damage) in [(false, ordinary, 32.0), (true, fan, 40.0)] {
            let knife_touch = TouchContext {
                dodgeball_enabled: false,
                remove_dodgeball_on_world_hit: false,
                knives: KnifeModes {
                    throwing: !is_fan,
                    fan: is_fan,
                },
                damageable_chicken: true,
            };
            let non_chicken_touch = TouchContext {
                damageable_chicken: false,
                ..knife_touch
            };
            let mut projectiles = Projectiles::default();
            let actions = if is_fan {
                let launch = FanLaunch {
                    weapon: 0x2001,
                    target: None,
                    angles: Vec3::default(),
                    origin: Vec3::default(),
                };
                projectiles.queue_fan(task, player, vec![launch], settings)
            } else {
                projectiles.schedule_knife(task, 1, settings);
                projectiles.take_due_knives(2, task.round, &players)
            };
            projectiles
                .action_finished(
                    actions[0],
                    ActionResult::Spawned {
                        created: Some(TEST_PROJECTILE),
                        result: Ok(SpawnedKnife {
                            task,
                            handle: TEST_PROJECTILE,
                            expires_at: 3.5,
                            velocity: Vec3::default(),
                            trail: None,
                        }),
                    },
                    true,
                )
                .unwrap();
            assert_eq!(
                projectiles.claim_touch(TEST_PROJECTILE, task.player.pawn_handle as i32, task.round, &players, knife_touch),
                Claim::Block {
                    projectile: TEST_PROJECTILE,
                    remove: false
                },
            );

            assert_eq!(
                projectiles.claim_touch(TEST_PROJECTILE, TEST_CHICKEN, task.round, &players, non_chicken_touch),
                Claim::Ignore,
                "non-chicken contacts retain native physics behavior"
            );
            let Claim::DamageChicken(impact) = projectiles.claim_touch(TEST_PROJECTILE, TEST_CHICKEN, task.round, &players, knife_touch) else {
                panic!("validated damageable chicken contact should enqueue knife damage");
            };
            assert_eq!(impact.task, task);
            assert_eq!(impact.projectile, TEST_PROJECTILE);
            assert_eq!(impact.chicken, TEST_CHICKEN);
            assert_eq!(impact.amount, expected_damage);
            assert_eq!(
                projectiles.claim_touch(TEST_PROJECTILE, TEST_CHICKEN, task.round, &players, knife_touch),
                Claim::Block {
                    projectile: TEST_PROJECTILE,
                    remove: false,
                },
                "the same knife cannot apply chicken damage twice"
            );
            assert!(projectiles.chicken_impact_current(impact, task.round, &players));
            projectiles.finish_chicken_impact(impact);
            assert!(!projectiles.chicken_impact_current(impact, task.round, &players));
            assert!(!projectiles.tracked.contains_key(&TEST_PROJECTILE));
            assert!(projectiles.retired.contains(&TEST_PROJECTILE));
        }
        crate::touch::forget(TEST_PROJECTILE);
        unsafe { s2sdk::__s2sdk_GetGameTime = None };
        clear_claim_imports();
    }

    #[test]
    fn projectile_damage_can_be_claimed_once() {
        let mut claimed = false;
        assert!(claim_once(&mut claimed));
        assert!(!claim_once(&mut claimed));
    }

    #[test]
    fn dodgeball_collision_entrypoints_claim_once_in_both_orders_and_survive_reentry() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        install_claim_imports();

        let (mut players, _rounds, _key, task) = sample_task();
        let dodgeball_touch = TouchContext {
            dodgeball_enabled: true,
            remove_dodgeball_on_world_hit: true,
            knives: KnifeModes::default(),
            damageable_chicken: false,
        };
        let victim = LivePlayer {
            slot: 2,
            controller_handle: 0x1002,
            pawn_handle: TEST_VICTIM_PAWN,
        };
        let victim_task = sample_victim_task(&mut players, task.round, victim);

        // Touch first: the actual Touch claim produces one impact; the native
        // Damage callback and a second Touch cannot enqueue another one. The
        // synthetic native damage call is recognized as re-entry, not a new hit.
        let mut touch_first = Projectiles::default();
        touch_first.tracked.insert(TEST_PROJECTILE, tracked_dodgeball(task));
        assert_eq!(
            touch_first.claim_touch(
                TEST_PROJECTILE,
                0,
                task.round,
                &players,
                TouchContext {
                    remove_dodgeball_on_world_hit: false,
                    ..dodgeball_touch
                }
            ),
            Claim::Ignore,
            "an enabled world bounce must leave the projectile available for the next collision"
        );
        let Claim::Apply(touch_impact) = touch_first.claim_touch(TEST_PROJECTILE, TEST_VICTIM_PAWN, task.round, &players, dodgeball_touch) else {
            panic!("player Touch must own the first collision");
        };
        assert_eq!(touch_impact.victim_task, victim_task);
        let mut synthetic = dodgeball_damage(TEST_VICTIM_PAWN);
        synthetic.amount = touch_impact.amount;
        assert!(touch_first.begin_native_impact(touch_impact));
        assert_eq!(
            touch_first.claim_damage(&synthetic, task.round, &players, true, KnifeModes::default()),
            Claim::Ignore
        );
        touch_first.finish_native_impact(touch_impact);
        assert!(matches!(
            touch_first.claim_damage(&dodgeball_damage(TEST_VICTIM_PAWN), task.round, &players, true, KnifeModes::default()),
            Claim::Block {
                projectile: TEST_PROJECTILE,
                remove: true
            }
        ));
        assert!(matches!(
            touch_first.claim_touch(TEST_PROJECTILE, TEST_VICTIM_PAWN, task.round, &players, dodgeball_touch),
            Claim::Block {
                projectile: TEST_PROJECTILE,
                remove: true
            }
        ));

        // Damage first: it creates the same single impact transaction; the later
        // player Touch and repeated Damage callbacks are consumed without reapply.
        let mut damage_first = Projectiles::default();
        damage_first.tracked.insert(TEST_PROJECTILE, tracked_dodgeball(task));
        let Claim::Apply(damage_impact) =
            damage_first.claim_damage(&dodgeball_damage(TEST_VICTIM_PAWN), task.round, &players, true, KnifeModes::default())
        else {
            panic!("player Damage must own the first collision");
        };
        assert_eq!(damage_impact.victim_task, victim_task);
        assert!(damage_first.begin_native_impact(damage_impact));
        let mut damage_reentry = dodgeball_damage(TEST_VICTIM_PAWN);
        damage_reentry.amount = damage_impact.amount;
        assert_eq!(
            damage_first.claim_damage(&damage_reentry, task.round, &players, true, KnifeModes::default()),
            Claim::Ignore
        );
        damage_first.finish_native_impact(damage_impact);
        assert!(matches!(
            damage_first.claim_touch(TEST_PROJECTILE, TEST_VICTIM_PAWN, task.round, &players, dodgeball_touch),
            Claim::Block {
                projectile: TEST_PROJECTILE,
                remove: true
            }
        ));
        assert!(matches!(
            damage_first.claim_damage(&dodgeball_damage(TEST_VICTIM_PAWN), task.round, &players, true, KnifeModes::default()),
            Claim::Block {
                projectile: TEST_PROJECTILE,
                remove: true
            }
        ));

        // A world collision consumes the projectile before a subsequent player
        // Touch or Damage callback can turn it into a hit.
        let mut world_first = Projectiles::default();
        world_first.tracked.insert(TEST_PROJECTILE, tracked_dodgeball(task));
        assert_eq!(
            world_first.claim_touch(TEST_PROJECTILE, 0, task.round, &players, dodgeball_touch),
            Claim::Block {
                projectile: TEST_PROJECTILE,
                remove: true
            }
        );
        assert_eq!(
            world_first.claim_touch(TEST_PROJECTILE, TEST_VICTIM_PAWN, task.round, &players, dodgeball_touch),
            Claim::Block {
                projectile: TEST_PROJECTILE,
                remove: true
            }
        );
        assert_eq!(
            world_first.claim_damage(&dodgeball_damage(TEST_VICTIM_PAWN), task.round, &players, true, KnifeModes::default()),
            Claim::Block {
                projectile: TEST_PROJECTILE,
                remove: true
            }
        );

        assert!(players.validates(task, task.round, task.player.pawn_handle));
        clear_claim_imports();
    }

    #[test]
    fn damage_discovered_dodgeball_still_requires_touch_until_registered() {
        let (_players, _rounds, _key, task) = sample_task();
        let mut tracked = Tracked {
            task,
            kind: TrackedKind::Dodgeball,
            expires_at: None,
            claimed: false,
            last_velocity: None,
        };
        assert!(needs_dodgeball_touch(tracked, false));
        assert!(!needs_dodgeball_touch(tracked, true));
        tracked.claimed = true;
        assert!(!needs_dodgeball_touch(tracked, false));
    }

    #[test]
    fn decoy_throw_claim_returns_recent_handles_for_touch_registration() {
        let (_players, _rounds, _key, task) = sample_task();
        let mut projectiles = Projectiles::default();
        let handle = 0x4400;
        projectiles.recent_decoys.push(RecentDecoy { handle, task, seen_at: 1.0 });

        assert_eq!(projectiles.observe_decoy_throw_with(task, 1.1, |_| true), [handle]);
        assert!(
            projectiles
                .tracked
                .get(&handle)
                .is_some_and(|tracked| matches!(tracked.kind, TrackedKind::Dodgeball) && tracked.task == task)
        );
        assert!(projectiles.recent_decoys.is_empty());
    }

    #[test]
    fn retired_or_expired_decoys_cannot_be_rediscovered_or_fault_the_next_throw() {
        use std::cell::Cell;

        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        install_claim_imports();
        let (_players, _rounds, _key, task) = sample_task();
        let stale = TEST_PROJECTILE;
        let current = 0x4401;
        let mut projectiles = Projectiles::default();
        projectiles.tracked.insert(stale, tracked_dodgeball(task));
        projectiles.seen_decoys.insert(stale);

        // A world Touch consumes and retires the old entity while engine removal
        // is still pending. Frame discovery must not learn that handle again.
        assert!(!projectiles.retire(stale));
        assert!(projectiles.retired.contains(&stale));
        assert!(!projectiles.mark_decoy_seen(stale));
        assert!(!projectiles.seen_decoys.contains(&stale));

        projectiles.remember_recent_decoy(stale, task, 1.0);
        assert!(projectiles.recent_decoys.is_empty());
        projectiles.remember_recent_decoy(current, task, 1.05);
        // A handle can also expire after the last discovery read. The throw
        // event revalidates the full handle before adopting a recent candidate.
        projectiles.recent_decoys.push(RecentDecoy {
            handle: stale,
            task,
            seen_at: 1.08,
        });
        let handles = projectiles.observe_decoy_throw_with(task, 1.1, |handle| handle == current);
        assert_eq!(handles, [current]);
        assert!(!projectiles.recent_decoys.iter().any(|candidate| candidate.handle == stale));
        assert!(projectiles.tracked.contains_key(&current));
        assert!(!projectiles.tracked.contains_key(&stale));

        let mut hook_attempts = 0;
        assert_eq!(
            projectiles.register_dodgeball_touch_with(
                current,
                |_| true,
                |_| false,
                || {
                    hook_attempts += 1;
                    true
                }
            ),
            Ok(true)
        );
        assert_eq!(
            projectiles.register_dodgeball_touch_with(
                current,
                |_| true,
                |handle| handle == current,
                || {
                    hook_attempts += 1;
                    true
                }
            ),
            Ok(true)
        );
        assert_eq!(hook_attempts, 1, "the event and update paths share one live handle owner");

        // If expiry races the native registration itself, retry exhaustion is
        // normal projectile retirement. A live handle that still fails remains
        // a mechanism fault and follows the existing cleanup contract.
        let mut attempts = 0;
        assert_eq!(
            projectiles.register_dodgeball_touch_with(
                stale,
                |_| false,
                |_| false,
                || {
                    attempts += 1;
                    false
                }
            ),
            Ok(false)
        );
        assert_eq!(attempts, 0, "an already expired handle must not reach native Touch registration");

        let expires_after_call = Cell::new(false);
        let raced = 0x4403;
        projectiles.tracked.insert(raced, tracked_dodgeball(task));
        assert_eq!(
            projectiles.register_dodgeball_touch_with(
                raced,
                |_| !expires_after_call.get(),
                |_| false,
                || {
                    expires_after_call.set(true);
                    false
                }
            ),
            Ok(false)
        );
        assert!(!projectiles.tracked.contains_key(&raced));
        assert!(!projectiles.retired.contains(&raced));

        let live_failure = 0x4402;
        projectiles.tracked.insert(live_failure, tracked_dodgeball(task));
        assert_eq!(
            projectiles.register_dodgeball_touch_with(live_failure, |_| true, |_| false, || false),
            Err(format!("native Touch hook failed for dodgeball decoy {live_failure}"))
        );
        assert!(!projectiles.tracked.contains_key(&live_failure));
        assert!(projectiles.retired.contains(&live_failure));
        clear_claim_imports();
    }

    #[test]
    fn synthetic_damage_matches_only_the_active_impact_identity() {
        let (mut players, _rounds, _key, task) = sample_task();
        let victim = LivePlayer {
            slot: 2,
            controller_handle: 0x2200,
            pawn_handle: 0x2201,
        };
        let victim_task = sample_victim_task(&mut players, task.round, victim);
        let impact = Impact {
            task,
            projectile: 0x3300,
            victim,
            victim_task,
            kind: Kind::Knife,
            amount: 80.0,
            headshot: false,
            force: Vec3 { x: 1.0, y: 0.0, z: 0.0 },
            hit_position: Vec3 { x: 10.0, y: 20.0, z: 30.0 },
        };
        let mut projectiles = Projectiles::default();
        projectiles.tracked.insert(
            impact.projectile,
            Tracked {
                task,
                kind: TrackedKind::Knife {
                    fan: false,
                    settings: ThrowingKnivesSettings::default(),
                },
                expires_at: None,
                claimed: true,
                last_velocity: None,
            },
        );
        assert!(projectiles.begin_native_impact(impact));
        assert!(projectiles.active_knife_death(victim.slot, task.player.slot));
        assert!(!projectiles.active_knife_death(victim.slot + 1, task.player.slot));
        assert!(!projectiles.active_knife_death(victim.slot, task.player.slot + 1));
        let mut damage = Damage {
            victim: impact.victim.pawn_handle,
            attacker: task.player.pawn_handle as i32,
            inflictor: impact.projectile,
            weapon_kind: 0,
            hit_group: 0,
            traced_head: false,
            amount: impact.amount,
            damage_type: 4,
            weapon: 0x5501,
            weapon_class: Some("smokegrenade_projectile".into()),
            skip_plugin_rules: false,
        };
        assert_eq!(projectiles.attribute_synthetic_impact(&mut damage), Some(impact));
        assert_eq!(damage.weapon_class.as_deref(), Some("weapon_knife_projectile"));
        for physical_head in [false, true] {
            projectiles.active_impact = Some(Impact {
                headshot: physical_head,
                ..impact
            });
            for current_kind in [0, 1, 2, 3] {
                damage.weapon_kind = current_kind;
                damage.traced_head = !physical_head;
                damage.hit_group = if physical_head { 0 } else { 1 };
                let impact = projectiles.attribute_synthetic_impact(&mut damage).unwrap();
                use funrounds_core::v2::HeadshotsMode as Headshots;
                assert_eq!(damage.headshot_policy(Headshots::Disabled, true, true).0, i32::from(physical_head));
                let rule = damage.headshot_policy(Headshots::Only, true, true);
                assert_eq!(rule, if physical_head { (0, 1.0, true) } else { (1, 1.0, false) });
                assert_eq!(damage.headshot_policy(Headshots::Normal, true, true), (0, 1.0, physical_head));
                assert_eq!(impact.headshot, physical_head);
                assert_eq!(damage.has_head_contact(), physical_head);
            }
        }
        projectiles.active_impact = Some(impact);
        projectiles.attribute_synthetic_impact(&mut damage).unwrap();
        let source = LivePlayer {
            slot: task.player.slot,
            controller_handle: 0x1200,
            pawn_handle: task.player.pawn_handle as i32,
        };
        let delayed = crate::damage::DelayedDamage::new(
            victim_task,
            task,
            victim,
            source,
            &damage,
            crate::damage::DamageOutcome {
                amount: impact.amount,
                headshot: impact.headshot,
            },
            10.0,
        );
        assert_eq!(delayed.weapon_class.as_deref(), Some("weapon_knife_projectile"));
        assert_eq!(crate::damage::event_weapon(delayed.weapon_class.as_deref()).as_deref(), Some("knife"));

        damage.victim += 1;
        assert_eq!(projectiles.attribute_synthetic_impact(&mut damage), None);
        damage.victim = impact.victim.pawn_handle;
        damage.attacker += 1;
        assert_eq!(projectiles.attribute_synthetic_impact(&mut damage), None);
        damage.attacker = task.player.pawn_handle as i32;
        damage.inflictor += 1;
        assert_eq!(projectiles.attribute_synthetic_impact(&mut damage), None);
        damage.inflictor = impact.projectile;
        damage.amount += 0.02;
        assert_eq!(projectiles.attribute_synthetic_impact(&mut damage), None);

        let mut ordinary_smoke = Damage {
            inflictor: 0x4400,
            amount: impact.amount,
            weapon_class: Some("smokegrenade_projectile".into()),
            ..damage
        };
        assert_eq!(projectiles.attribute_synthetic_impact(&mut ordinary_smoke), None);
        assert_eq!(ordinary_smoke.weapon_class.as_deref(), Some("smokegrenade_projectile"));

        projectiles.active_impact = Some(Impact {
            kind: Kind::Dodgeball,
            ..impact
        });
        assert!(!projectiles.active_knife_death(victim.slot, task.player.slot));
        projectiles.active_impact = None;
        assert!(!projectiles.active_knife_death(victim.slot, task.player.slot));
        assert!(players.validates(task, task.round, task.player.pawn_handle));
        assert!(players.validates(victim_task, task.round, victim.pawn_handle as u32));
    }

    #[test]
    fn projectile_task_rejects_old_round_and_life_generations() {
        let (players, mut rounds, _, task) = sample_task();
        assert!(task_matches_tracker(task, rounds.generation(), &players));
        rounds.reset();
        assert!(!task_matches_tracker(task, rounds.generation(), &players));

        let (mut players, rounds, _, task) = sample_task();
        assert!(players.death(task.player.slot));
        assert!(players.spawn(task.player.slot, 2, 0x1101).is_some());
        assert!(!task_matches_tracker(task, rounds.generation(), &players));
    }

    #[test]
    fn queued_impact_rejects_victim_death_and_same_pawn_respawn() {
        let (mut players, rounds, _, attacker_task) = sample_task();
        let victim = LivePlayer {
            slot: 2,
            controller_handle: 0x2200,
            pawn_handle: 0x2201,
        };
        let victim_task = sample_victim_task(&mut players, rounds.generation(), victim);
        let impact = knife_impact(
            ThrowingKnivesSettings::default(),
            attacker_task,
            0x3300,
            (victim, victim_task),
            Vec3 { x: 118.0, y: 0.0, z: 0.0 },
            Vec3 { x: 3500.0, y: 0.0, z: 0.0 },
            true,
        )
        .unwrap();
        assert!(players.validates(impact.victim_task, rounds.generation(), victim.pawn_handle as u32));

        assert!(players.death(victim.slot));
        assert!(players.spawn(victim.slot, 2, victim.pawn_handle as u32).is_some());
        assert!(!players.validates(impact.victim_task, rounds.generation(), victim.pawn_handle as u32));

        let current = players.identity(victim.slot).unwrap();
        assert_ne!(current, impact.victim_task.player);
        let current_task = PlayerTask {
            round: rounds.generation(),
            player: current,
        };
        assert!(players.validates(current_task, rounds.generation(), victim.pawn_handle as u32));
    }

    #[test]
    fn death_and_same_pawn_respawn_cannot_reauthorize_an_old_decoy() {
        let (mut players, rounds, _, old_task) = sample_task();
        let mut projectiles = Projectiles::default();
        let _ = projectiles.observe_decoy_throw(old_task, 0.0);
        assert_eq!(
            projectiles.pending_decoy_task(old_task.player.pawn_handle as i32, rounds.generation(), &players),
            Some(old_task)
        );
        assert!(
            projectiles
                .pending_decoy_task(old_task.player.slot, rounds.generation(), &players)
                .is_none()
        );
        projectiles.recent_decoys.push(RecentDecoy {
            handle: 0x3300,
            task: old_task,
            seen_at: 0.0,
        });

        // The native retirement scan also supplies a projectile not yet discovered by the frame loop.
        projectiles.retire_decoys(old_task.player.slot, [0x4400]);
        assert!(players.death(old_task.player.slot));
        let new_player = players.spawn(old_task.player.slot, 2, old_task.player.pawn_handle).unwrap();
        assert_ne!(new_player, old_task.player);
        assert!(
            projectiles
                .pending_decoy_task(new_player.pawn_handle as i32, rounds.generation(), &players)
                .is_none()
        );
        let _ = projectiles.observe_decoy_throw_with(
            PlayerTask {
                player: new_player,
                round: rounds.generation(),
            },
            0.1,
            |_| true,
        );
        assert!(projectiles.retired.contains(&0x3300));
        assert!(projectiles.retired.contains(&0x4400));
        assert!(projectiles.recent_decoys.is_empty());
        assert!(!projectiles.tracked.contains_key(&0x3300));
        assert!(!projectiles.tracked.contains_key(&0x4400));
    }

    #[test]
    fn map_discard_drops_all_old_handle_state_without_engine_calls() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let (mut players, _, _, task) = sample_task();
        let victim = LivePlayer {
            slot: 2,
            controller_handle: 0x2200,
            pawn_handle: 0x2201,
        };
        let victim_task = sample_victim_task(&mut players, task.round, victim);
        let impact = Impact {
            task,
            projectile: 0x3300,
            victim,
            victim_task,
            kind: Kind::Knife,
            amount: 80.0,
            headshot: false,
            force: Vec3 { x: 1.0, y: 0.0, z: 0.0 },
            hit_position: Vec3 { x: 10.0, y: 20.0, z: 30.0 },
        };
        let mut projectiles = Projectiles::default();
        projectiles.tracked.insert(
            impact.projectile,
            Tracked {
                task,
                kind: TrackedKind::Knife {
                    fan: false,
                    settings: ThrowingKnivesSettings::default(),
                },
                expires_at: Some(1.0),
                claimed: true,
                last_velocity: None,
            },
        );
        projectiles.retired.insert(0x4400);
        projectiles.baseline_decoys.insert(0x5500);
        projectiles.schedule_knife(task, 1, ThrowingKnivesSettings::default());
        projectiles.seen_decoys.insert(0x6600);
        projectiles.pending_decoys.push(PendingDecoy { task, expires_at: 1.0 });
        projectiles.recent_decoys.push(RecentDecoy {
            handle: 0x7700,
            task,
            seen_at: 0.0,
        });
        projectiles.active_impact = Some(impact);

        crate::touch::track(impact.projectile);
        assert!(crate::touch::owns_projectile(impact.projectile));
        assert!(!crate::touch::owns_projectile(impact.projectile + (1 << 15)));
        crate::touch::forget(impact.projectile);
        assert!(!crate::touch::owns_projectile(impact.projectile));
        crate::touch::track(impact.projectile);
        projectiles.discard_map_state();

        assert!(!crate::touch::owns_projectile(impact.projectile));
        assert!(projectiles.tracked.is_empty());
        assert!(projectiles.retired.is_empty());
        assert!(projectiles.baseline_decoys.is_empty());
        assert!(projectiles.pending_knives.is_empty());
        assert!(projectiles.seen_decoys.is_empty());
        assert!(projectiles.pending_decoys.is_empty());
        assert!(projectiles.recent_decoys.is_empty());
        assert!(projectiles.active_impact.is_none());
    }
}
