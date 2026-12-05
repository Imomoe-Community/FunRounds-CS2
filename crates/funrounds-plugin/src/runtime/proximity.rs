// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use funrounds_core::{GrenadeKind, RandomGrenadeFuseKind};
use plugify::Vec3;
use std::cmp::Ordering;

mod random_fuse;
use random_fuse::{Plan as RandomGrenadeFusePlan, State as RandomFuse};
pub(crate) use random_fuse::{RandomFuseRelease, RandomGrenadeFuseAction, execute_random_fuse_release, execute_random_grenade_fuse};

const PROJECTILE_CLASS: &str = "CBaseCSGrenadeProjectile";
const TRACE_MASK: i32 = 798785;
const GUIDANCE_FUSE_HOLD_GRACE_SECONDS: f64 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Source {
    task: PlayerTask,
    player: LivePlayer,
    kind: GrenadeKind,
    tick: i32,
    team: i32,
    random_grenade_fuse: Option<RandomGrenadeFusePlan>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct GuidanceSpawn {
    handle: i32,
    class: &'static str,
    tick: i32,
    epoch: u64,
    game_time: f32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct GuidanceThrow {
    source: Source,
    epoch: u64,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SpawnObservation {
    pub(crate) handle: i32,
    pub(crate) tick: i32,
    pub(crate) epoch: u64,
    pub(crate) game_time: f32,
}
impl GuidanceSpawn {
    fn from_observation(observation: SpawnObservation, class: &'static str) -> Self {
        Self {
            handle: observation.handle,
            class,
            tick: observation.tick,
            epoch: observation.epoch,
            game_time: observation.game_time,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct GuidanceFusePause {
    native_deadline: f64,
    held_deadline: f64,
    remaining_seconds: f64,
    confirmed: bool,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Seeker {
    Searching,
    Tracking(LivePlayer, PlayerTask),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Guidance {
    seeker: Seeker,
    spawned_at: f32,
    last_game_time: f32,
    force_retarget: bool,
}
#[derive(Clone, Copy)]
struct WaitingTarget {
    player: LivePlayer,
    task: PlayerTask,
    started_at: f32,
}
#[derive(Clone)]
struct Grenade {
    source: Source,
    waiting: Option<WaitingTarget>,
    claimed: bool,
    guidance: Option<Guidance>,
    guidance_fuse: Option<GuidanceFusePause>,
    random_fuse: Option<RandomFuse>,
}

fn merge_proximity_grenade(grenades: &mut HashMap<i32, Grenade>, handle: i32, source: Source) -> bool {
    match grenades.entry(handle) {
        std::collections::hash_map::Entry::Vacant(entry) => {
            entry.insert(Grenade {
                source,
                waiting: None,
                claimed: false,
                guidance: None,
                guidance_fuse: None,
                random_fuse: source.random_grenade_fuse.map(RandomFuse::new),
            });
            true
        }
        std::collections::hash_map::Entry::Occupied(entry) => {
            let existing = entry.get();
            existing.source.task == source.task && existing.source.player == source.player && existing.source.kind == source.kind
        }
    }
}

fn merge_guidance_association(grenades: &mut HashMap<i32, Grenade>, handle: i32, source: Source, spawned_at: f32, game_time: f32) -> bool {
    let entry = grenades.entry(handle).or_insert_with(|| Grenade {
        source,
        waiting: None,
        claimed: false,
        guidance: None,
        guidance_fuse: None,
        random_fuse: source.random_grenade_fuse.map(RandomFuse::new),
    });
    if entry.source.task != source.task || entry.source.player != source.player || entry.source.kind != source.kind {
        return false;
    }
    if !entry.claimed {
        entry.guidance = Some(Guidance {
            seeker: Seeker::Searching,
            spawned_at,
            last_game_time: game_time,
            force_retarget: false,
        });
    }
    true
}

fn relinquish_stale_proximity_ownership(grenade: &mut Grenade) -> Option<GuidanceFusePause> {
    let fuse_pause = grenade.guidance_fuse?;
    grenade.guidance = None;
    Some(fuse_pause)
}

fn guidance_fuse_pause(native_deadline: f64, now: f64, remaining_guidance_seconds: f64) -> Option<GuidanceFusePause> {
    if !native_deadline.is_finite()
        || !now.is_finite()
        || !remaining_guidance_seconds.is_finite()
        || native_deadline <= now
        || remaining_guidance_seconds <= 0.0
    {
        return None;
    }
    let remaining_seconds = native_deadline - now;
    let held_deadline = f64::from((now + remaining_seconds + remaining_guidance_seconds + GUIDANCE_FUSE_HOLD_GRACE_SECONDS) as f32);
    (remaining_seconds.is_finite() && remaining_seconds > 0.0 && held_deadline.is_finite() && held_deadline > native_deadline).then_some(
        GuidanceFusePause {
            native_deadline,
            held_deadline,
            remaining_seconds,
            confirmed: false,
        },
    )
}

fn same_fuse_deadline(actual: f64, expected: f64) -> bool {
    actual.is_finite() && expected.is_finite() && actual == expected
}

fn guidance_deadline_owned(fuse_pause: GuidanceFusePause, deadline: f64, now: f64, pause_fuse: bool) -> bool {
    deadline.is_finite()
        && deadline > now
        && if fuse_pause.confirmed {
            !pause_fuse && same_fuse_deadline(deadline, fuse_pause.held_deadline)
        } else {
            pause_fuse && same_fuse_deadline(deadline, fuse_pause.native_deadline)
        }
}

fn remaining_guidance_budget(spawned_at: f32, now: f32, max_guidance_seconds: f32) -> Option<f64> {
    if !spawned_at.is_finite() || !now.is_finite() || !max_guidance_seconds.is_finite() || max_guidance_seconds <= 0.0 {
        return None;
    }
    let elapsed = f64::from(now) - f64::from(spawned_at);
    let remaining = f64::from(max_guidance_seconds) - elapsed;
    (elapsed >= 0.0 && remaining.is_finite() && remaining > 0.0).then_some(remaining)
}

impl Guidance {
    fn matches_action(self, action: GuidanceAction) -> bool {
        self.seeker == Seeker::Tracking(action.target, action.target_task) && self.last_game_time == action.game_time
    }
}

fn request_guidance_retarget(grenades: &mut HashMap<i32, Grenade>, action: GuidanceAction) -> bool {
    if let Some(grenade) = grenades.get_mut(&action.handle)
        && grenade.source == action.source
        && grenade.guidance.is_some_and(|guidance| guidance.matches_action(action))
    {
        grenade.guidance.as_mut().expect("matched guidance").force_retarget = true;
        return true;
    }
    false
}
#[derive(Default)]
pub(super) struct State {
    round: Option<RoundGeneration>,
    known: HashSet<i32>,
    recent: HashMap<i32, (PlayerTask, i32)>,
    pending: Vec<Source>,
    guidance_spawns: Vec<GuidanceSpawn>,
    guidance_throws: Vec<GuidanceThrow>,
    grenades: HashMap<i32, Grenade>,
    native_releases: Vec<RandomFuseRelease>,
    impulse_hits: HashMap<i32, Vec<PlayerIdentity>>,
}

#[derive(Clone, Copy)]
pub(crate) struct Action {
    source: Source,
    handle: i32,
    target: LivePlayer,
    target_task: PlayerTask,
    radius: f32,
}

#[derive(Clone, Copy)]
pub(crate) struct GuidanceAction {
    source: Source,
    handle: i32,
    target: LivePlayer,
    target_task: PlayerTask,
    settings: funrounds_core::GrenadeGuidanceSettings,
    delta_seconds: f32,
    game_time: f32,
    fuse_pause: Option<GuidanceFusePause>,
    pause_fuse: bool,
    random_hold_deadline: Option<f64>,
}
impl GuidanceAction {
    pub(super) fn involves(self, slots: &[i32]) -> bool {
        slots.contains(&self.source.player.slot) || slots.contains(&self.target.slot)
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GuidanceFuseRestoreAction {
    source: Source,
    handle: i32,
    fuse_pause: GuidanceFusePause,
    restore_deadline: Option<f64>,
}
impl Action {
    pub(super) fn involves(self, slots: &[i32]) -> bool {
        slots.contains(&self.source.player.slot) || slots.contains(&self.target.slot)
    }
}

pub(super) fn probe(events: &EventCapabilities, caps: &mut funrounds_core::Capabilities, reasons: &mut Vec<String>) {
    let mut common = crate::capability::Probe::default();
    common.require(events.grenade_thrown && events.combat_events, "events:grenade_thrown/lifecycle");
    crate::capability::imports!(common; __s2sdk_GetFirstActiveEntity, __s2sdk_GetNextActiveEntity, __s2sdk_IsValidEntHandle,
        __s2sdk_GetEntityClassname, __s2sdk_EntHandleToEntPointer, __s2sdk_GetEntSchemaEnt2, __s2sdk_GetEntityAbsOrigin,
        __s2sdk_GetClientAbsOrigin, __s2sdk_GetClientEyePosition, __s2sdk_TraceLine, __s2sdk_GetClientTeam,
        __s2sdk_FindConVar, __s2sdk_GetConVarValue, __s2sdk_GetGameTickCount, __s2sdk_GetGameTime);
    common.require(
        super::shooting::teammates_are_friendly().is_ok(),
        "convar:mp_teammates_are_enemies (readable boolean)",
    );
    common.schema("CBaseGrenade", "m_hThrower");
    let mut deadline = common.clone();
    crate::capability::imports!(deadline; __s2sdk_GetEntSchemaFloat2, __s2sdk_SetEntSchemaFloat2);
    deadline.schema(PROJECTILE_CLASS, "m_flDetonateTime");
    let mut impulse = crate::capability::Probe::default();
    impulse.require(events.combat_events && events.damage, "hooks:damage/lifecycle");
    crate::capability::imports!(impulse; __s2sdk_IsValidEntHandle, __s2sdk_GetEntityClassname,
        __s2sdk_GetEntityAbsOrigin, __s2sdk_GetEntityAbsVelocity, __s2sdk_SetEntityAbsVelocity);
    caps.hegrenade_impulse = impulse.record("hegrenade_impulse", reasons);
    caps.proximity_he = deadline.clone().record("proximity_he", reasons);
    let mut flash = deadline;
    crate::capability::imports!(flash; __s2sdk_GetClientEyeAngles);
    caps.proximity_flash = flash.record("proximity_flash", reasons);

    let mut guidance = crate::capability::Probe::default();
    guidance.require(events.grenade_thrown && events.combat_events, "events:grenade_thrown/lifecycle");
    guidance.require(events.spawn_listener_available, "event_listener:OnEntitySpawned");
    crate::capability::imports!(guidance;
        __s2sdk_IsClientInGame, __s2sdk_IsClientAlive, __s2sdk_GetClientHealth, __s2sdk_GetMaxClients,
        __s2sdk_IsValidEntHandle, __s2sdk_GetEntityClassname, __s2sdk_EntHandleToEntPointer,
        __s2sdk_GetEntSchemaEnt2, __s2sdk_GetEntityAbsOrigin, __s2sdk_GetClientAbsOrigin,
        __s2sdk_GetClientEyePosition, __s2sdk_GetClientEyeAngles, __s2sdk_TraceLine, __s2sdk_GetClientTeam, __s2sdk_GetGameTickCount,
        __s2sdk_GetGameTime, __s2sdk_FindConVar, __s2sdk_GetConVarValue, __s2sdk_PlayerSlotToEntHandle,
        __s2sdk_GetClientPawn, __s2sdk_EntPointerToEntHandle,
        __s2sdk_GetEntSchema2, __s2sdk_GetEntSchemaFloat2, __s2sdk_GetEntityAbsVelocity, __s2sdk_SetEntityAbsVelocity,
    );
    guidance.require(
        super::shooting::teammates_are_friendly().is_ok(),
        "convar:mp_teammates_are_enemies (readable boolean)",
    );
    guidance.schema("CBaseGrenade", "m_hThrower");
    guidance.schema("CBasePlayerPawn", "m_hController");
    guidance.schema(PROJECTILE_CLASS, "m_flDetonateTime");
    caps.grenade_guidance = guidance.record("grenade_guidance", reasons);
    let mut random_he = common.clone();
    crate::capability::imports!(random_he; __s2sdk_GetEntSchemaFloat2, __s2sdk_SetEntSchemaFloat2);
    random_he.schema(PROJECTILE_CLASS, "m_flDetonateTime");
    random_he.require(
        unsafe { crate::imomoe_native_base::__imomoe_native_base_HasGrenadeDetonateSupport }.is_some_and(|query| unsafe { query(4) }),
        "native:typed_he_detonation",
    );
    random_he.require(
        unsafe { crate::imomoe_native_base::__imomoe_native_base_DetonateGrenade }.is_some(),
        "native:DetonateGrenade",
    );
    random_he.require(
        unsafe { crate::imomoe_native_base::__imomoe_native_base_GetGrenadeDetonationState }.is_some(),
        "native:GetGrenadeDetonationState",
    );
    caps.random_grenade_fuse = random_he.record("random_grenade_fuse", reasons);
    let support = unsafe { crate::imomoe_native_base::__imomoe_native_base_HasGrenadeDetonateSupport };
    let state = unsafe { crate::imomoe_native_base::__imomoe_native_base_GetGrenadeDetonationState };
    let hold = unsafe { crate::imomoe_native_base::__imomoe_native_base_SetGrenadeDetonationHold };
    for kind in [
        GrenadeKind::Flash,
        GrenadeKind::Smoke,
        GrenadeKind::Molotov,
        GrenadeKind::Incendiary,
        GrenadeKind::Decoy,
    ] {
        if state.is_some() && support.is_some_and(|query| unsafe { query(typed_grenade_kind(kind)) }) {
            caps.guidance_terminal_observers.insert(kind);
            if caps.random_grenade_fuse && (uses_schema_deadline(kind) || hold.is_some()) {
                caps.extended_random_fuse.insert(kind);
            }
        }
    }
    caps.typed_grenade_duds = unsafe { crate::imomoe_native_base::__imomoe_native_base_CreateGrenadeDud }.is_some();
    let mut dud = crate::capability::Probe::default();
    crate::capability::imports!(dud; __s2sdk_IsValidEntHandle, __s2sdk_EntHandleToEntPointer,
        __s2sdk_GetEntSchemaEnt2, __s2sdk_GetEntSchema2, __s2sdk_GetEntityAbsOrigin, __s2sdk_GetGameTime, __s2sdk_RemoveEntity);
    dud.schema("CBaseEntity", "m_hGroundEntity");
    dud.schema("CEntityInstance", "m_pEntity");
    dud.schema("CEntityIdentity", "m_flags");
    caps.he_dud_conversion = dud.record("he_dud_landing", reasons);
    for (kind, capability, name) in [
        (1, &mut caps.proximity_smoke, "proximity_smoke"),
        (2, &mut caps.proximity_molotov, "proximity_molotov"),
        (3, &mut caps.proximity_incendiary, "proximity_incendiary"),
        (6, &mut caps.proximity_decoy, "proximity_decoy"),
    ] {
        let mut probe = common.clone();
        probe.require(
            unsafe { crate::imomoe_native_base::__imomoe_native_base_HasGrenadeDetonateSupport }.is_some_and(|query| unsafe { query(kind) }),
            "native:typed_grenade_detonation",
        );
        if matches!(kind, 1 | 6) {
            probe.require(
                unsafe { crate::imomoe_native_base::__imomoe_native_base_DetonateGrenade }.is_some(),
                "native:DetonateGrenade",
            );
        } else {
            probe.require(
                unsafe { crate::imomoe_native_base::__imomoe_native_base_GetGrenadeDetonationState }.is_some(),
                "native:GetGrenadeDetonationState",
            );
            crate::capability::imports!(probe; __s2sdk_GetEntityAbsVelocity, __s2sdk_SetEntityAbsVelocity);
        }
        *capability = probe.record(name, reasons);
    }
}

fn classname(kind: GrenadeKind) -> &'static str {
    match kind {
        GrenadeKind::He => "hegrenade_projectile",
        GrenadeKind::Flash => "flashbang_projectile",
        GrenadeKind::Smoke => "smokegrenade_projectile",
        GrenadeKind::Molotov | GrenadeKind::Incendiary => "molotov_projectile",
        GrenadeKind::Decoy => "decoy_projectile",
    }
}

fn projectile_class(name: &str) -> Option<&'static str> {
    match name {
        "hegrenade_projectile" => Some("hegrenade_projectile"),
        "flashbang_projectile" => Some("flashbang_projectile"),
        "smokegrenade_projectile" => Some("smokegrenade_projectile"),
        "molotov_projectile" => Some("molotov_projectile"),
        "decoy_projectile" => Some("decoy_projectile"),
        _ => None,
    }
}

pub(super) fn typed_grenade_kind(kind: GrenadeKind) -> i32 {
    match kind {
        GrenadeKind::Smoke => 1,
        GrenadeKind::Molotov => 2,
        GrenadeKind::Incendiary => 3,
        GrenadeKind::He => 4,
        GrenadeKind::Flash => 5,
        GrenadeKind::Decoy => 6,
    }
}

fn native_detonation_state(handle: i32, kind: GrenadeKind) -> Option<i32> {
    let query = unsafe { crate::imomoe_native_base::__imomoe_native_base_GetGrenadeDetonationState }?;
    Some(unsafe { query(handle, typed_grenade_kind(kind)) })
}

fn thrower(handle: i32) -> i32 {
    s2sdk::GetEntSchemaEnt2(
        s2sdk::EntHandleToEntPointer(handle),
        &Str::from_str("CBaseGrenade"),
        &Str::from_str("m_hThrower"),
        0,
    )
}

fn all_projectiles() -> impl Iterator<Item = i32> {
    std::iter::successors(Some(s2sdk::GetFirstActiveEntity()), |&handle| {
        s2sdk::IsValidEntHandle(handle).then(|| s2sdk::GetNextActiveEntity(handle))
    })
    .take_while(|&handle| s2sdk::IsValidEntHandle(handle))
    .filter(|&handle| projectile_class(s2sdk::GetEntityClassname(handle).as_str()).is_some())
}

fn guidance_tick_pair(throw_tick: i32, spawn_tick: i32) -> bool {
    throw_tick.abs_diff(spawn_tick) <= 1
}

#[derive(Default)]
struct GuidanceResolution {
    pairs: Vec<(usize, usize)>,
    discard_throws: HashSet<usize>,
    discard_spawns: HashSet<usize>,
    ambiguous_components: Vec<(usize, usize)>,
}

fn resolve_guidance_candidates(
    candidates: &[(usize, usize)],
    throws: &[GuidanceThrow],
    spawns: &[GuidanceSpawn],
    current_tick: i32,
) -> GuidanceResolution {
    let mut throw_edges = HashMap::<usize, Vec<usize>>::new();
    let mut spawn_edges = HashMap::<usize, Vec<usize>>::new();
    for &(throw_index, spawn_index) in candidates {
        throw_edges.entry(throw_index).or_default().push(spawn_index);
        spawn_edges.entry(spawn_index).or_default().push(throw_index);
    }

    let mut resolution = GuidanceResolution::default();
    let mut visited_throws = HashSet::new();
    let mut visited_spawns = HashSet::new();
    for &first_throw in throw_edges.keys() {
        if !visited_throws.insert(first_throw) {
            continue;
        }
        let mut component_throws = vec![first_throw];
        let mut component_spawns = Vec::new();
        let mut pending_throws = vec![first_throw];
        while let Some(throw_index) = pending_throws.pop() {
            for &spawn_index in throw_edges.get(&throw_index).into_iter().flatten() {
                if visited_spawns.insert(spawn_index) {
                    component_spawns.push(spawn_index);
                    for &neighbor_throw in spawn_edges.get(&spawn_index).into_iter().flatten() {
                        if visited_throws.insert(neighbor_throw) {
                            component_throws.push(neighbor_throw);
                            pending_throws.push(neighbor_throw);
                        }
                    }
                }
            }
        }

        let closed = component_throws
            .iter()
            .all(|index| current_tick > throws[*index].source.tick.saturating_add(1))
            && component_spawns.iter().all(|index| current_tick > spawns[*index].tick.saturating_add(1));
        if !closed {
            continue;
        }
        if let ([throw_index], [spawn_index]) = (component_throws.as_slice(), component_spawns.as_slice()) {
            resolution.pairs.push((*throw_index, *spawn_index));
        } else {
            resolution.discard_throws.extend(component_throws.iter().copied());
            resolution.discard_spawns.extend(component_spawns.iter().copied());
            resolution.ambiguous_components.push((component_throws.len(), component_spawns.len()));
        }
    }

    for (index, throw) in throws.iter().enumerate() {
        if !throw_edges.contains_key(&index) && current_tick > throw.source.tick.saturating_add(1) {
            resolution.discard_throws.insert(index);
        }
    }
    for (index, spawn) in spawns.iter().enumerate() {
        if !spawn_edges.contains_key(&index) && current_tick > spawn.tick.saturating_add(1) {
            resolution.discard_spawns.insert(index);
        }
    }
    resolution
}

fn guidance_candidate_pairs(
    throws: &[GuidanceThrow],
    spawns: &[GuidanceSpawn],
    owners: &HashMap<usize, i32>,
    round: RoundGeneration,
    epoch: u64,
) -> Vec<(usize, usize)> {
    let mut candidates = Vec::new();
    for (throw_index, source) in throws.iter().enumerate() {
        for (spawn_index, spawn) in spawns.iter().enumerate() {
            if spawn.class == classname(source.source.kind)
                && source.epoch == epoch
                && source.source.task.round == round
                && spawn.epoch == epoch
                && guidance_tick_pair(source.source.tick, spawn.tick)
                && owners.get(&spawn_index) == Some(&source.source.player.pawn_handle)
            {
                candidates.push((throw_index, spawn_index));
            }
        }
    }
    candidates
}

fn guidance_target_order(left: (f64, i32, i32), right: (f64, i32, i32)) -> Ordering {
    left.0
        .total_cmp(&right.0)
        .then_with(|| left.1.cmp(&right.1))
        .then_with(|| left.2.cmp(&right.2))
}

fn uses_schema_deadline(kind: GrenadeKind) -> bool {
    matches!(kind, GrenadeKind::He | GrenadeKind::Flash)
}

fn grenade_detonate_deadline(handle: i32) -> f64 {
    let pointer = s2sdk::EntHandleToEntPointer(handle);
    s2sdk::GetEntSchemaFloat2(pointer, &Str::from_str(PROJECTILE_CLASS), &Str::from_str("m_flDetonateTime"), 0)
}

fn set_grenade_detonate_deadline(handle: i32, deadline: f64) {
    let pointer = s2sdk::EntHandleToEntPointer(handle);
    s2sdk::SetEntSchemaFloat2(
        pointer,
        &Str::from_str(PROJECTILE_CLASS),
        &Str::from_str("m_flDetonateTime"),
        deadline,
        true,
        0,
    );
}

fn he_damage_is_detonation(damage_type: u32, skip_plugin_rules: bool) -> bool {
    !skip_plugin_rules && damage_type & crate::damage::DMG_BLAST != 0
}

impl Runtime {
    fn proximity_active(&self) -> bool {
        self.classic_round()
            && active_combat_phase(self.controller.phase())
            && self.controller.current_mode().is_some_and(|m| m.proximity_fuse.is_some())
    }

    fn proximity_source_current(&self, source: Source) -> bool {
        self.proximity_active()
            && self.controllers.get(&source.player.slot) == Some(&source.player.controller_handle)
            && LivePlayer::resolve_present(source.player.slot) == Some(source.player)
            && s2sdk::GetClientTeam(source.player.slot) as i32 == source.team
            && self
                .players
                .validates_damage_source(source.task, self.controller.generation(), source.player.pawn_handle as u32)
            && source.player.pawn_controller().is_some()
    }

    fn guidance_source_current(&self, source: Source) -> bool {
        self.grenade_guidance_active()
            && self
                .controller
                .current_mode()
                .and_then(|mode| mode.grenade_guidance)
                .is_some_and(|settings| settings.grenades.contains(source.kind))
            && self.controllers.get(&source.player.slot) == Some(&source.player.controller_handle)
            && LivePlayer::resolve(source.player.slot) == Some(source.player)
            && s2sdk::GetClientTeam(source.player.slot) as i32 == source.team
            && self.combat_task(source.player) == Some(source.task)
            && self
                .players
                .validates(source.task, self.controller.generation(), source.player.pawn_handle as u32)
            && source.player.pawn_controller().is_some()
    }

    pub(super) fn observe_proximity_throw(&mut self, slot: i32, kind: Option<GrenadeKind>) {
        if kind == Some(GrenadeKind::Decoy) && self.controller.current_mode().is_some_and(|mode| mode.dodgeball) {
            return;
        }
        self.sync_grenade_guidance_spawn_epoch();
        let guidance_enabled = self.grenade_guidance_active();
        let proximity_enabled = self.proximity_active();
        let random_enabled = self.random_fuse_active()
            && kind.is_some_and(|kind| {
                self.controller
                    .current_mode()
                    .and_then(|mode| mode.random_grenade_fuse.as_ref())
                    .is_some_and(|settings| settings.grenades.contains(kind))
            });
        let old_path_kind = kind.filter(|kind| {
            (proximity_enabled
                && self
                    .controller
                    .current_mode()
                    .is_some_and(|mode| mode.proximity_fuse.as_ref().is_some_and(|settings| settings.grenades.contains(kind))))
                || random_enabled
        });
        let guided_kind = kind.filter(|kind| {
            guidance_enabled
                && self
                    .controller
                    .current_mode()
                    .and_then(|mode| mode.grenade_guidance)
                    .is_some_and(|settings| settings.grenades.contains(*kind))
        });
        let Some(kind) = old_path_kind.or(guided_kind) else {
            return;
        };
        let Some(player) = LivePlayer::resolve(slot) else { return };
        let Some(task) = self.combat_task(player) else { return };
        let tick = s2sdk::GetGameTickCount();
        if tick < 0 {
            return;
        }
        let source = Source {
            task,
            player,
            kind,
            tick,
            team: s2sdk::GetClientTeam(slot) as i32,
            random_grenade_fuse: if random_enabled {
                self.controller
                    .current_mode()
                    .and_then(|mode| mode.random_grenade_fuse.as_ref())
                    .and_then(|settings| {
                        let choice = settings.sample(&mut self.rng)?;
                        let now = f64::from(s2sdk::GetGameTime());
                        let deadline = f64::from((now + f64::from(choice.seconds)) as f32);
                        (now.is_finite() && deadline.is_finite()).then_some(RandomGrenadeFusePlan {
                            choice,
                            started_at: now,
                            deadline,
                            guidance_first: settings.guidance_first,
                            dud_after_landing_seconds: settings.dud_after_landing_seconds,
                        })
                    })
            } else {
                None
            },
        };
        if old_path_kind.is_some() {
            if let Some(handle) = self.match_proximity_throw(source) {
                if let Some(plan) = source.random_grenade_fuse.filter(|plan| plan.choice.seconds == 0.0) {
                    let priority = self.random_he_has_ready_priority(source, handle, plan);
                    match priority {
                        Ok(true) => {}
                        Ok(false) => {
                            if let Some(mut grenade) = self.proximity.grenades.remove(&handle) {
                                self.queue_random_terminal_action(&mut grenade, handle, plan.started_at as f32, false, true);
                                self.proximity.grenades.insert(handle, grenade);
                            }
                        }
                        Err(error) => self.handle_fault(Fault::mechanism(Mechanism::RandomGrenadeFuse, error)),
                    }
                }
                if source.random_grenade_fuse.is_some()
                    && let Some(mut grenade) = self.proximity.grenades.remove(&handle)
                {
                    let extension = self.random_fuse_extension(&mut grenade, handle, s2sdk::GetGameTime(), true, None);
                    self.engine_actions.extend(extension);
                    self.proximity.grenades.insert(handle, grenade);
                }
            } else {
                self.proximity.pending.push(source);
            }
        }
        if guided_kind.is_some() {
            self.proximity.guidance_throws.push(GuidanceThrow {
                source,
                epoch: crate::GRENADE_GUIDANCE_SPAWN_EPOCH.load(std::sync::atomic::Ordering::Acquire),
            });
        }
    }

    fn match_proximity_throw(&mut self, source: Source) -> Option<i32> {
        let candidates: Vec<_> = game::entity_handles(classname(source.kind))
            .into_iter()
            .filter(|handle| {
                (!self.proximity.known.contains(handle)
                    || self
                        .proximity
                        .recent
                        .get(handle)
                        .is_some_and(|(task, tick)| *task == source.task && source.tick >= *tick && source.tick <= tick.saturating_add(1)))
                    && !self.projectiles.manages_projectile(*handle)
                    && thrower(*handle) == source.player.pawn_handle
            })
            .collect();
        if let [handle] = candidates.as_slice() {
            self.proximity.known.insert(*handle);
            self.proximity.recent.remove(handle);
            if merge_proximity_grenade(&mut self.proximity.grenades, *handle, source) {
                Some(*handle)
            } else {
                crate::logging::player_warning(
                    "grenade",
                    source.task.player,
                    "proximity_owner_conflict",
                    &format!(
                        "proximity association conflicts with existing projectile owner: handle={handle} slot={}",
                        source.player.slot
                    ),
                );
                None
            }
        } else {
            // Multiple unclaimed projectiles cannot be attributed to one real
            // throw. Never choose an arbitrary entity or infer its grenade kind.
            if candidates.len() > 1 {
                self.proximity.known.extend(candidates);
                self.handle_fault(Fault::mechanism(
                    Mechanism::ProximityFuse(source.kind),
                    "ambiguous projectile source; native grenades left unchanged",
                ));
            }
            None
        }
    }

    fn queue_guidance_fuse_restore(&mut self, handle: i32, source: Source, fuse_pause: GuidanceFusePause, restore_deadline: Option<f64>) {
        let action = GuidanceFuseRestoreAction {
            source,
            handle,
            fuse_pause,
            restore_deadline,
        };
        if !self
            .engine_actions
            .iter()
            .any(|queued| matches!(queued, EngineAction::GrenadeGuidanceFuseRestore(existing) if *existing == action))
        {
            self.engine_actions.push(EngineAction::GrenadeGuidanceFuseRestore(action));
        }
    }

    fn stop_grenade_guidance(&mut self, handle: i32, restore_original: bool) {
        let Some((source, fuse_pause, had_guidance, release)) = self.proximity.grenades.get_mut(&handle).map(|grenade| {
            let had_guidance = grenade.guidance.take().is_some();
            let release = restore_original.then(|| grenade.take_native_hold(handle)).flatten();
            (grenade.source, grenade.guidance_fuse, had_guidance, release)
        }) else {
            return;
        };
        if let Some(release) = release {
            self.queue_random_fuse_release(release);
        }
        if let Some(fuse_pause) = fuse_pause.filter(|_| restore_original || had_guidance) {
            self.release_guidance_fuse(handle, source, fuse_pause, restore_original);
        }
    }

    fn release_guidance_fuse(&mut self, handle: i32, source: Source, fuse_pause: GuidanceFusePause, restore_original: bool) {
        if !restore_original && self.random_fuse_current(source) {
            if let Some(fuse) = self.proximity.grenades.get_mut(&handle).and_then(|grenade| grenade.random_fuse.as_mut()) {
                fuse.release_guidance_hold();
            }
        } else {
            let restore_deadline = source.random_grenade_fuse.map(|_| fuse_pause.native_deadline);
            self.queue_guidance_fuse_restore(handle, source, fuse_pause, restore_deadline);
        }
    }

    fn stop_all_guidance(&mut self, restore_original: bool) {
        self.proximity.guidance_throws.clear();
        self.proximity.guidance_spawns.clear();
        let handles = self.proximity.grenades.keys().copied().collect::<Vec<_>>();
        for handle in handles {
            self.stop_grenade_guidance(handle, restore_original);
        }
    }

    fn reset_proximity_preserving_fuse_recovery(&mut self) {
        self.stop_all_guidance(true);
        self.proximity.pending.clear();
        self.proximity.known.clear();
        self.proximity.recent.clear();
        self.proximity.guidance_throws.clear();
        self.proximity.guidance_spawns.clear();
        self.proximity.round = None;
        self.proximity.grenades.retain(|_, grenade| grenade.guidance_fuse.is_some());
    }

    pub(super) fn stop_grenade_guidance_for_cleanup(&mut self) {
        self.proximity.impulse_hits.clear();
        self.reset_proximity_preserving_fuse_recovery();
    }

    pub(super) fn has_guidance_fuse_recovery(&self) -> bool {
        !self.proximity.native_releases.is_empty() || self.proximity.grenades.values().any(|grenade| grenade.guidance_fuse.is_some())
    }

    #[cfg(test)]
    pub(super) fn update_proximity(&mut self, tick: i32) {
        self.update_proximity_with_spawned_entities(tick, &[]);
    }

    pub(super) fn update_proximity_with_spawned_entities(&mut self, tick: i32, spawned_entities: &[SpawnObservation]) {
        self.sync_grenade_guidance_spawn_epoch();
        self.proximity.impulse_hits.retain(|handle, _| s2sdk::IsValidEntHandle(*handle));
        let proximity_active = self.proximity_active();
        let fuse_tracking_active = proximity_active || self.random_fuse_active();
        let guidance_active = self.grenade_guidance_active();
        let guidance_epoch = crate::GRENADE_GUIDANCE_SPAWN_EPOCH.load(std::sync::atomic::Ordering::Acquire);
        let mut random_handles = Vec::new();
        if !fuse_tracking_active && !guidance_active {
            self.reset_proximity_preserving_fuse_recovery();
            return;
        }
        let round = self.controller.generation();
        let new_round = self.proximity.round != Some(round);
        if new_round {
            let stale_handles = self
                .proximity
                .grenades
                .iter()
                .filter_map(|(handle, grenade)| (grenade.source.task.round != round).then_some(*handle))
                .collect::<Vec<_>>();
            for handle in stale_handles {
                self.stop_grenade_guidance(handle, true);
            }
            self.proximity.round = Some(round);
            self.proximity
                .grenades
                .retain(|_, grenade| grenade.source.task.round == round || grenade.guidance_fuse.is_some());
            self.proximity.pending.retain(|source| source.task.round == round);
            self.proximity
                .guidance_throws
                .retain(|throw| throw.source.task.round == round && throw.epoch == guidance_epoch);
            self.proximity.guidance_spawns.clear();
            self.proximity.known.clear();
            self.proximity.recent.clear();
        }
        if guidance_active {
            for spawn in spawned_entities.iter().filter(|spawn| spawn.epoch == guidance_epoch && spawn.tick >= 0) {
                if !self
                    .proximity
                    .guidance_spawns
                    .iter()
                    .any(|existing| existing.handle == spawn.handle && existing.epoch == spawn.epoch)
                    && s2sdk::IsValidEntHandle(spawn.handle)
                    && let Some(class) = projectile_class(s2sdk::GetEntityClassname(spawn.handle).as_str())
                {
                    self.proximity.guidance_spawns.push(GuidanceSpawn::from_observation(*spawn, class));
                }
            }
            self.proximity.guidance_spawns.retain(|spawn| {
                spawn.epoch == guidance_epoch
                    && s2sdk::IsValidEntHandle(spawn.handle)
                    && !self.projectiles.manages_projectile(spawn.handle)
                    && s2sdk::GetEntityClassname(spawn.handle).as_str() == spawn.class
            });
            let throws = std::mem::take(&mut self.proximity.guidance_throws);
            self.proximity.guidance_throws = throws
                .into_iter()
                .filter(|throw| throw.epoch == guidance_epoch && self.guidance_source_current(throw.source))
                .collect();
            self.associate_grenade_guidance_throws(tick);
        } else {
            self.proximity.guidance_spawns.clear();
            self.proximity.guidance_throws.clear();
            self.stop_all_guidance(false);
        }

        if !fuse_tracking_active {
            let releases = self
                .proximity
                .grenades
                .iter_mut()
                .filter_map(|(handle, grenade)| grenade.take_native_hold(*handle))
                .collect::<Vec<_>>();
            for release in releases {
                self.queue_random_fuse_release(release);
            }
            self.proximity.pending.clear();
            self.proximity.known.clear();
            self.proximity.recent.clear();
        } else {
            for source in std::mem::take(&mut self.proximity.pending) {
                if (self.proximity_source_current(source) || self.random_fuse_current(source))
                    && tick >= source.tick
                    && tick <= source.tick.saturating_add(1)
                    && self.match_proximity_throw(source).is_none()
                    && tick == source.tick
                {
                    self.proximity.pending.push(source);
                }
            }
            self.proximity.known.retain(|handle| s2sdk::IsValidEntHandle(*handle));
            self.proximity
                .recent
                .retain(|handle, (_, seen)| s2sdk::IsValidEntHandle(*handle) && tick >= *seen && tick <= seen.saturating_add(1));
            for handle in all_projectiles() {
                if self.proximity.known.insert(handle) && !new_round && !self.projectiles.manages_projectile(handle) {
                    let owner = thrower(handle);
                    if let Some(task) = (0..s2sdk::GetMaxClients()).find_map(|slot| {
                        let player = LivePlayer::resolve(slot)?;
                        (player.pawn_handle == owner).then(|| self.combat_task(player)).flatten()
                    }) {
                        self.proximity.recent.insert(handle, (task, tick));
                    }
                }
            }
            let settings = self.controller.current_mode().and_then(|m| m.proximity_fuse.clone());
            let now = s2sdk::GetGameTime();
            let mut team_relation_fault = None;
            for (handle, mut grenade) in std::mem::take(&mut self.proximity.grenades) {
                if !s2sdk::IsValidEntHandle(handle) || s2sdk::GetEntityClassname(handle).as_str() != classname(grenade.source.kind) {
                    continue;
                }
                if self.projectiles.manages_projectile(handle) {
                    if let Some(release) = grenade.take_native_hold(handle) {
                        self.queue_random_fuse_release(release);
                    }
                    continue;
                }
                let proximity_current = self.proximity_source_current(grenade.source) && thrower(handle) == grenade.source.player.pawn_handle;
                let random_current = self.random_fuse_current(grenade.source);
                if !random_current && let Some(release) = grenade.take_native_hold(handle) {
                    self.queue_random_fuse_release(release);
                }
                if !proximity_current && !random_current {
                    // Guidance alone can still own a live projectile or a native
                    // deadline to restore. Do not discard either with the near fuse.
                    if self.guidance_source_current(grenade.source) && thrower(handle) == grenade.source.player.pawn_handle {
                        self.proximity.grenades.insert(handle, grenade);
                    } else if let Some(fuse_pause) = relinquish_stale_proximity_ownership(&mut grenade) {
                        self.queue_guidance_fuse_restore(
                            handle,
                            grenade.source,
                            fuse_pause,
                            grenade.source.random_grenade_fuse.is_some().then_some(fuse_pause.native_deadline),
                        );
                        self.proximity.grenades.insert(handle, grenade);
                    }
                    continue;
                }
                if random_current {
                    random_handles.push(handle);
                }
                let Some(settings) = settings
                    .as_ref()
                    .filter(|settings| proximity_current && settings.grenades.contains(&grenade.source.kind))
                else {
                    self.proximity.grenades.insert(handle, grenade);
                    continue;
                };
                if !grenade.claimed {
                    // A delayed fuse uses the game's clock and one target identity.
                    // If that player ceases to qualify, discard the timer before
                    // selecting any other currently eligible enemy.
                    if settings.delay_seconds > 0.0 && !now.is_finite() {
                        grenade.waiting = None;
                        self.proximity.grenades.insert(handle, grenade);
                        continue;
                    }
                    grenade.waiting = grenade.waiting.filter(|waiting| {
                        if self.combat_task(waiting.player) != Some(waiting.task) || LivePlayer::resolve(waiting.player.slot) != Some(waiting.player)
                        {
                            return false;
                        }
                        match qualifies(grenade.source.player, waiting.player, grenade.source.kind, handle, settings.radius) {
                            Ok(qualifies) => qualifies,
                            Err(error) => {
                                team_relation_fault.get_or_insert((Mechanism::ProximityFuse(grenade.source.kind), error));
                                false
                            }
                        }
                    });
                    if grenade.waiting.is_none() {
                        grenade.waiting = (0..s2sdk::GetMaxClients()).find_map(|slot| {
                            let player = LivePlayer::resolve(slot)?;
                            let task = self.combat_task(player)?;
                            match qualifies(grenade.source.player, player, grenade.source.kind, handle, settings.radius) {
                                Ok(true) => Some(WaitingTarget {
                                    player,
                                    task,
                                    started_at: now,
                                }),
                                Ok(false) => None,
                                Err(error) => {
                                    team_relation_fault.get_or_insert((Mechanism::ProximityFuse(grenade.source.kind), error));
                                    None
                                }
                            }
                        });
                    }
                    if let Some(waiting) = grenade.waiting
                        && elapsed(now, waiting.started_at, settings.delay_seconds)
                    {
                        let action = Action {
                            source: grenade.source,
                            handle,
                            target: waiting.player,
                            target_task: waiting.task,
                            radius: settings.radius,
                        };
                        grenade.claimed = true;
                        self.engine_actions.push(EngineAction::Proximity(action));
                    }
                }
                self.proximity.grenades.insert(handle, grenade);
            }
            if let Some((mechanism, error)) = team_relation_fault {
                self.handle_fault(Fault::mechanism(mechanism, error));
                return;
            }
        }
        let before_guidance = self.engine_actions.len();
        if guidance_active {
            self.update_grenade_guidance();
        }
        if !fuse_tracking_active {
            self.proximity
                .grenades
                .retain(|_, grenade| grenade.guidance.is_some() || grenade.guidance_fuse.is_some());
        }
        if random_handles.is_empty() || !self.random_fuse_active() {
            return;
        }
        // Only steering selected this frame (including retarget and budget)
        // pauses a short fuse. A terminal claim invalidates queued steering.
        let guided: HashMap<_, _> = self
            .engine_actions
            .get(before_guidance..)
            .unwrap_or_default()
            .iter()
            .filter_map(|action| match action {
                EngineAction::GrenadeGuidance(action) if action.source.random_grenade_fuse.is_some() => {
                    Some((action.handle, action.random_hold_deadline))
                }
                _ => None,
            })
            .collect();
        let now = s2sdk::GetGameTime();
        for handle in random_handles {
            let Some(mut grenade) = self.proximity.grenades.remove(&handle) else {
                continue;
            };
            let guidance = guided.get(&handle);
            let paused = match self.update_random_fuse_clock(&mut grenade, handle, now, guidance.is_some()) {
                Ok(paused) => paused,
                Err(error) => {
                    self.proximity.grenades.insert(handle, grenade);
                    self.handle_fault(Fault::mechanism(Mechanism::RandomGrenadeFuse, error));
                    return;
                }
            };
            self.queue_random_terminal_action(&mut grenade, handle, now, paused, false);
            // Steering must consume the existing lease before its deadline is extended.
            let hold_deadline = guidance.copied().flatten().filter(|_| paused);
            let extension = self.random_fuse_extension(&mut grenade, handle, now, false, hold_deadline);
            self.engine_actions.extend(extension);
            self.proximity.grenades.insert(handle, grenade);
        }
    }

    fn associate_grenade_guidance_throws(&mut self, tick: i32) {
        let round = self.controller.generation();
        let epoch = crate::GRENADE_GUIDANCE_SPAWN_EPOCH.load(std::sync::atomic::Ordering::Acquire);
        let throws = self.proximity.guidance_throws.clone();
        let spawns = self.proximity.guidance_spawns.clone();
        let owners = spawns
            .iter()
            .enumerate()
            .map(|(index, spawn)| (index, thrower(spawn.handle)))
            .collect::<HashMap<_, _>>();
        let candidates = guidance_candidate_pairs(&throws, &spawns, &owners, round, epoch);
        let resolution = resolve_guidance_candidates(&candidates, &throws, &spawns, tick);
        let now = s2sdk::GetGameTime();
        let mut discard_throws = resolution.discard_throws;
        let mut discard_spawns = resolution.discard_spawns;
        for (throw_count, spawn_count) in resolution.ambiguous_components {
            crate::logging::repeatable_warning(
                "grenade",
                "guidance_ambiguous",
                &format!("grenade guidance association ambiguous; native trajectory retained: throws={throw_count} projectiles={spawn_count}"),
            );
        }
        for (throw_index, spawn_index) in resolution.pairs {
            let source = throws[throw_index].source;
            let spawn = spawns[spawn_index];
            let handle = spawn.handle;
            discard_throws.insert(throw_index);
            discard_spawns.insert(spawn_index);
            if !now.is_finite() || !spawn.game_time.is_finite() || now < spawn.game_time {
                continue;
            }
            if !merge_guidance_association(&mut self.proximity.grenades, handle, source, spawn.game_time, now) {
                crate::logging::player_warning(
                    "grenade",
                    source.task.player,
                    "guidance_owner_conflict",
                    &format!(
                        "grenade guidance association conflicts with existing projectile owner: handle={handle} slot={}",
                        source.player.slot
                    ),
                );
            }
        }

        for (index, throw) in throws.iter().enumerate() {
            if discard_throws.contains(&index)
                && !candidates.iter().any(|(throw_index, _)| *throw_index == index)
                && self.guidance_source_current(throw.source)
            {
                crate::logging::player_warning(
                    "grenade",
                    throw.source.task.player,
                    "guidance_projectile_missing",
                    &format!(
                        "grenade guidance source has no matching projectile; native trajectory retained: slot={} pawn={} tick={}",
                        throw.source.player.slot, throw.source.player.pawn_handle, throw.source.tick
                    ),
                );
            }
        }
        self.proximity.guidance_throws = throws
            .into_iter()
            .enumerate()
            .filter_map(|(index, source)| {
                (!discard_throws.contains(&index) && source.epoch == epoch && self.guidance_source_current(source.source)).then_some(source)
            })
            .collect();
        self.proximity.guidance_spawns = spawns
            .into_iter()
            .enumerate()
            .filter_map(|(index, spawn)| {
                (!discard_spawns.contains(&index) && spawn.epoch == epoch && s2sdk::IsValidEntHandle(spawn.handle)).then_some(spawn)
            })
            .collect();
    }

    fn select_grenade_guidance_target(
        &self,
        source: Source,
        handle: i32,
        settings: funrounds_core::GrenadeGuidanceSettings,
    ) -> Result<Option<(LivePlayer, PlayerTask)>, &'static str> {
        let origin = s2sdk::GetEntityAbsOrigin(handle);
        if ![origin.x, origin.y, origin.z].iter().all(|value| value.is_finite()) {
            return Ok(None);
        }
        let mut nearest: Option<(f64, LivePlayer, PlayerTask)> = None;
        for slot in 0..s2sdk::GetMaxClients() {
            let Some(target) = LivePlayer::resolve(slot) else { continue };
            let Some(task) = self.combat_task(target) else { continue };
            if !qualifies(source.player, target, source.kind, handle, settings.range)? {
                continue;
            }
            let feet = s2sdk::GetClientAbsOrigin(slot);
            let eyes = s2sdk::GetClientEyePosition(slot);
            let center = Vec3 {
                x: feet.x + (eyes.x - feet.x) * 0.5,
                y: feet.y + (eyes.y - feet.y) * 0.5,
                z: feet.z + (eyes.z - feet.z) * 0.5,
            };
            let distance_squared =
                f64::from(origin.x - center.x).powi(2) + f64::from(origin.y - center.y).powi(2) + f64::from(origin.z - center.z).powi(2);
            if distance_squared.is_finite()
                && nearest.is_none_or(|(distance, player, _)| {
                    guidance_target_order(
                        (distance_squared, target.slot, target.pawn_handle),
                        (distance, player.slot, player.pawn_handle),
                    )
                    .is_lt()
                })
            {
                nearest = Some((distance_squared, target, task));
            }
        }
        Ok(nearest.map(|(_, player, task)| (player, task)))
    }

    fn update_grenade_guidance(&mut self) {
        let Some(settings) = self.controller.current_mode().and_then(|mode| mode.grenade_guidance) else {
            self.stop_all_guidance(false);
            return;
        };
        let now = s2sdk::GetGameTime();
        if !now.is_finite() {
            return;
        }
        let handles = self.proximity.grenades.keys().copied().collect::<Vec<_>>();
        for handle in handles {
            let Some(grenade) = self.proximity.grenades.get(&handle).cloned() else {
                continue;
            };
            let Some(mut guidance) = grenade.guidance else { continue };
            let projectile_valid = s2sdk::IsValidEntHandle(handle)
                && !self.projectiles.manages_projectile(handle)
                && s2sdk::GetEntityClassname(handle).as_str() == classname(grenade.source.kind)
                && thrower(handle) == grenade.source.player.pawn_handle
                && (uses_schema_deadline(grenade.source.kind) || native_detonation_state(handle, grenade.source.kind) == Some(0));
            if !self.guidance_source_current(grenade.source) || !projectile_valid || grenade.claimed {
                self.stop_grenade_guidance(handle, false);
                continue;
            }

            let Some(remaining_budget) = remaining_guidance_budget(guidance.spawned_at, now, settings.max_guidance_seconds) else {
                self.stop_grenade_guidance(handle, false);
                continue;
            };

            if guidance.seeker == Seeker::Searching && grenade.guidance_fuse.is_some() && !self.random_fuse_current(grenade.source) {
                // Recovery must finish before borrowing the native deadline again.
                continue;
            }

            // A foreign deadline wins even when the target is lost on this tick.
            // Relinquish the whole seeker rather than reacquiring that deadline later.
            if let Some(pause) = grenade.guidance_fuse
                && !guidance_deadline_owned(pause, grenade_detonate_deadline(handle), f64::from(now), !pause.confirmed)
            {
                let entry = self.proximity.grenades.get_mut(&handle).expect("current grenade");
                entry.guidance = None;
                entry.guidance_fuse = None;
                continue;
            }

            let target_result = (|| {
                if let Seeker::Tracking(target, task) = guidance.seeker
                    && !guidance.force_retarget
                    && self.combat_task(target) == Some(task)
                    && LivePlayer::resolve(target.slot) == Some(target)
                    && qualifies(grenade.source.player, target, grenade.source.kind, handle, settings.range)?
                {
                    return Ok(Some((target, task)));
                }
                self.select_grenade_guidance_target(grenade.source, handle, settings)
            })();
            let selected = match target_result {
                Ok(selected) => selected,
                Err(error) => {
                    self.handle_fault(Fault::mechanism(Mechanism::GrenadeGuidance, error));
                    return;
                }
            };
            let delta = now - guidance.last_game_time;
            if !delta.is_finite() || delta < 0.0 {
                self.stop_grenade_guidance(handle, false);
                continue;
            }
            guidance.last_game_time = now;
            guidance.force_retarget = false;
            let Some((target, target_task)) = selected else {
                let was_tracking = matches!(guidance.seeker, Seeker::Tracking(..));
                guidance.seeker = Seeker::Searching;
                self.proximity.grenades.get_mut(&handle).expect("current grenade").guidance = Some(guidance);
                if was_tracking && let Some(fuse_pause) = grenade.guidance_fuse {
                    self.release_guidance_fuse(handle, grenade.source, fuse_pause, false);
                }
                continue;
            };
            let acquiring = guidance.seeker == Seeker::Searching;
            guidance.seeker = Seeker::Tracking(target, target_task);

            // Only timer-backed projectiles have a native countdown to pause.
            // Impact/rest-driven projectiles retain that trigger unless random fuse owns it.
            let (fuse_pause, pause_fuse) = if !uses_schema_deadline(grenade.source.kind) {
                (None, false)
            } else if let Some(mut fuse_pause) = grenade.guidance_fuse {
                if acquiring && fuse_pause.confirmed {
                    fuse_pause.remaining_seconds = fuse_pause.held_deadline - f64::from(now);
                }
                (Some(fuse_pause), !fuse_pause.confirmed)
            } else {
                let deadline = grenade_detonate_deadline(handle);
                if !deadline.is_finite() {
                    self.handle_fault(Fault::mechanism(
                        Mechanism::GrenadeGuidance,
                        "native grenade fuse deadline is unavailable",
                    ));
                    self.stop_grenade_guidance(handle, false);
                    continue;
                }
                if deadline <= f64::from(now) {
                    self.stop_grenade_guidance(handle, false);
                    continue;
                }
                if grenade
                    .source
                    .random_grenade_fuse
                    .is_some_and(|plan| plan.choice.kind == RandomGrenadeFuseKind::Long)
                {
                    (
                        Some(GuidanceFusePause {
                            native_deadline: deadline,
                            held_deadline: deadline,
                            remaining_seconds: deadline - f64::from(now),
                            confirmed: true,
                        }),
                        false,
                    )
                } else {
                    let Some(fuse_pause) = guidance_fuse_pause(deadline, f64::from(now), remaining_budget) else {
                        self.handle_fault(Fault::mechanism(
                            Mechanism::GrenadeGuidance,
                            "grenade guidance fuse hold deadline cannot be represented",
                        ));
                        self.stop_grenade_guidance(handle, false);
                        continue;
                    };
                    (Some(fuse_pause), true)
                }
            };

            // An already owned random deadline still runs natively. Install
            // the new hold this tick, before a late acquisition can lose it.
            let random_hold_deadline = fuse_pause
                .filter(|pause| pause.confirmed && (acquiring || pause.held_deadline - f64::from(now) <= GUIDANCE_FUSE_HOLD_GRACE_SECONDS))
                .and_then(|pause| guidance_fuse_pause(pause.held_deadline, f64::from(now), remaining_budget))
                .map(|pause| pause.held_deadline);
            if let Some(entry) = self.proximity.grenades.get_mut(&handle) {
                entry.guidance = Some(guidance);
                entry.guidance_fuse = fuse_pause;
            }
            self.engine_actions.push(EngineAction::GrenadeGuidance(GuidanceAction {
                source: grenade.source,
                handle,
                target,
                target_task,
                settings,
                delta_seconds: delta,
                game_time: now,
                fuse_pause,
                pause_fuse,
                random_hold_deadline,
            }));
        }
    }

    pub(crate) fn begin_proximity_action(&mut self, action: Action, active: bool) -> bool {
        if active && self.on_game_thread() && self.proximity_action_valid(action) {
            return true;
        }
        if let Some(grenade) = self.proximity.grenades.get_mut(&action.handle)
            && grenade.source.task == action.source.task
            && grenade.source.kind == action.source.kind
        {
            grenade.claimed = false;
            grenade.waiting = None;
        }
        false
    }

    pub(super) fn proximity_action_valid(&self, action: Action) -> bool {
        self.proximity_active()
            && self.proximity_source_current(action.source)
            && self.combat_task(action.target) == Some(action.target_task)
            && LivePlayer::resolve(action.target.slot) == Some(action.target)
            && s2sdk::IsValidEntHandle(action.handle)
            && !self.projectiles.manages_projectile(action.handle)
            && thrower(action.handle) == action.source.player.pawn_handle
            && s2sdk::GetEntityClassname(action.handle).as_str() == classname(action.source.kind)
            && qualifies(action.source.player, action.target, action.source.kind, action.handle, action.radius).is_ok_and(|qualifies| qualifies)
    }

    pub(crate) fn mark_grenade_guidance_detonated(&mut self, inflictor: i32, damage_type: u32, skip_plugin_rules: bool) {
        if !he_damage_is_detonation(damage_type, skip_plugin_rules) {
            return;
        }
        if let Some(grenade) = self.proximity.grenades.get_mut(&inflictor)
            && grenade.source.kind == GrenadeKind::He
        {
            grenade.guidance = None;
            // The native detonation already owns this entity. Do not restore a
            // held fuse after its real blast has started.
            grenade.guidance_fuse = None;
        }
    }

    pub(crate) fn check_grenade_guidance_action(&mut self, action: GuidanceAction, active: bool) -> bool {
        let projectile_current = active && self.grenade_guidance_action_base_valid(action);
        if projectile_current && self.grenade_guidance_target_valid(action) {
            return true;
        }
        let matches = self.proximity.grenades.get(&action.handle).is_some_and(|grenade| {
            grenade.source == action.source
                && grenade.guidance_fuse == action.fuse_pause
                && grenade.guidance.is_some_and(|guidance| guidance.matches_action(action))
        });
        if !matches {
            return false;
        }
        if let Some(fuse) = self
            .proximity
            .grenades
            .get_mut(&action.handle)
            .and_then(|grenade| grenade.random_fuse.as_mut())
        {
            fuse.resume_clock();
        }
        if projectile_current {
            request_guidance_retarget(&mut self.proximity.grenades, action);
        } else {
            self.stop_grenade_guidance(action.handle, false);
        }
        false
    }

    fn grenade_guidance_action_base_valid(&self, action: GuidanceAction) -> bool {
        if !self.on_game_thread() {
            return false;
        }
        let now = s2sdk::GetGameTime();
        self.grenade_guidance_active()
            && action.settings.grenades.contains(action.source.kind)
            && action.delta_seconds.is_finite()
            && action.delta_seconds >= 0.0
            && action.game_time.is_finite()
            && self.controller.current_mode().and_then(|mode| mode.grenade_guidance) == Some(action.settings)
            && now.is_finite()
            && self.guidance_source_current(action.source)
            && s2sdk::IsValidEntHandle(action.handle)
            && !self.projectiles.manages_projectile(action.handle)
            && s2sdk::GetEntityClassname(action.handle).as_str() == classname(action.source.kind)
            && thrower(action.handle) == action.source.player.pawn_handle
            && (uses_schema_deadline(action.source.kind) || native_detonation_state(action.handle, action.source.kind) == Some(0))
            && self.proximity.grenades.get(&action.handle).is_some_and(|grenade| {
                !grenade.claimed
                    && grenade.source == action.source
                    && grenade.guidance_fuse == action.fuse_pause
                    && grenade.guidance.is_some_and(|guidance| {
                        !guidance.force_retarget
                            && guidance.matches_action(action)
                            && remaining_guidance_budget(guidance.spawned_at, now, action.settings.max_guidance_seconds).is_some()
                    })
            })
            && action.fuse_pause.is_none_or(|fuse_pause| {
                let deadline = grenade_detonate_deadline(action.handle);
                guidance_deadline_owned(fuse_pause, deadline, f64::from(now), action.pause_fuse)
            })
    }

    fn grenade_guidance_target_valid(&self, action: GuidanceAction) -> bool {
        self.combat_task(action.target) == Some(action.target_task)
            && LivePlayer::resolve(action.target.slot) == Some(action.target)
            && qualifies(
                action.source.player,
                action.target,
                action.source.kind,
                action.handle,
                action.settings.range,
            )
            .is_ok_and(|qualifies| qualifies)
    }

    pub(super) fn grenade_guidance_action_valid(&self, action: GuidanceAction) -> bool {
        self.grenade_guidance_action_base_valid(action) && self.grenade_guidance_target_valid(action)
    }

    pub(crate) fn confirm_grenade_guidance_fuse_pause(&mut self, action: GuidanceAction) -> bool {
        let Some(fuse_pause) = action.fuse_pause else { return false };
        if !action.pause_fuse
            || fuse_pause.confirmed
            || !self.on_game_thread()
            || !s2sdk::IsValidEntHandle(action.handle)
            || s2sdk::GetEntityClassname(action.handle).as_str() != classname(action.source.kind)
            || thrower(action.handle) != action.source.player.pawn_handle
            || !same_fuse_deadline(grenade_detonate_deadline(action.handle), fuse_pause.held_deadline)
        {
            return false;
        }
        let Some(grenade) = self.proximity.grenades.get_mut(&action.handle) else {
            return false;
        };
        if grenade.source != action.source
            || grenade.guidance_fuse != Some(fuse_pause)
            || !grenade.guidance.is_some_and(|guidance| guidance.matches_action(action))
        {
            return false;
        }
        grenade.guidance_fuse.as_mut().expect("matched fuse snapshot").confirmed = true;
        true
    }

    pub(crate) fn grenade_guidance_fuse_restore_action_valid(&self, action: GuidanceFuseRestoreAction) -> bool {
        self.on_game_thread()
            && self.proximity.grenades.get(&action.handle).is_some_and(|grenade| {
                grenade.source == action.source
                    && grenade.guidance.is_none_or(|guidance| guidance.seeker == Seeker::Searching)
                    && grenade.guidance_fuse == Some(action.fuse_pause)
            })
            && s2sdk::IsValidEntHandle(action.handle)
            && !self.projectiles.manages_projectile(action.handle)
            && s2sdk::GetEntityClassname(action.handle).as_str() == classname(action.source.kind)
            && (action.source.random_grenade_fuse.is_some() || thrower(action.handle) == action.source.player.pawn_handle)
    }

    pub(crate) fn complete_grenade_guidance_fuse_restore(&mut self, action: GuidanceFuseRestoreAction) {
        let keep_for_fuses = self.proximity_active() || self.random_fuse_current(action.source);
        let remove = self.proximity.grenades.get_mut(&action.handle).is_some_and(|grenade| {
            if grenade.source != action.source || grenade.guidance_fuse != Some(action.fuse_pause) {
                return false;
            }
            grenade.guidance_fuse = None;
            grenade.guidance.is_none() && !keep_for_fuses
        });
        if remove {
            self.proximity.grenades.remove(&action.handle);
        }
    }

    pub(crate) fn take_grenade_guidance_fuse_restore_actions(&mut self) -> Vec<GuidanceFuseRestoreAction> {
        let mut actions = Vec::new();
        self.engine_actions.retain(|action| {
            if let EngineAction::GrenadeGuidanceFuseRestore(action) = action {
                actions.push(*action);
                false
            } else {
                true
            }
        });
        actions
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ShockwaveAction {
    task: PlayerTask,
    player: LivePlayer,
    delta: Vec3,
}
impl ShockwaveAction {
    pub(super) fn involves(self, slots: &[i32]) -> bool {
        slots.contains(&self.player.slot)
    }

    pub(crate) fn player(self) -> LivePlayer {
        self.player
    }
}

impl Runtime {
    fn he_impulse_strength(&self) -> Option<f32> {
        if !self.classic_round() || !active_combat_phase(self.controller.phase()) {
            return None;
        }
        self.controller.current_mode()?.hegrenade_impulse.map(|settings| settings.impulse)
    }

    pub(crate) fn observe_he_blast(&mut self, damage: &crate::damage::Damage, victim: Option<LivePlayer>) {
        if damage.damage_type & crate::damage::DMG_BLAST == 0 || damage.amount <= 0.0 {
            return;
        }
        let Some(impulse) = self.he_impulse_strength().filter(|strength| *strength > 0.0) else {
            return;
        };
        let Some(player) = victim.filter(|player| LivePlayer::resolve(player.slot) == Some(*player)) else {
            return;
        };
        let Some(task) = self.combat_task(player) else { return };
        let victims = self.proximity.impulse_hits.entry(damage.inflictor).or_default();
        if victims.contains(&task.player) {
            return;
        }
        victims.push(task.player);
        let origin = s2sdk::GetEntityAbsOrigin(damage.inflictor);
        let mut center = s2sdk::GetEntityAbsOrigin(player.pawn_handle);
        center.z += 36.0;
        if let Some(delta) = funrounds_core::shockwave_impulse([origin.x, origin.y, origin.z], [center.x, center.y, center.z], impulse) {
            self.engine_actions.push(EngineAction::Shockwave(ShockwaveAction {
                task,
                player,
                delta: Vec3 {
                    x: delta[0],
                    y: delta[1],
                    z: delta[2],
                },
            }));
        } else {
            crate::logging::player_warning(
                "grenade",
                task.player,
                "invalid_shockwave_direction",
                &format!(
                    "HE shockwave has no finite direction: projectile={} victim={}",
                    damage.inflictor, player.pawn_handle
                ),
            );
        }
    }

    pub(super) fn takeover_shockwave_targets(&mut self, owners: &[i32], task: PlayerTask) {
        for victims in self.proximity.impulse_hits.values_mut() {
            for victim in victims {
                if owners.contains(&victim.slot) && victim.pawn_handle == task.player.pawn_handle {
                    *victim = task.player;
                }
            }
        }
    }

    pub(super) fn shockwave_action_valid(&self, action: ShockwaveAction) -> bool {
        self.he_impulse_strength().is_some()
            && self.combat_task(action.player) == Some(action.task)
            && LivePlayer::resolve(action.player.slot) == Some(action.player)
            && action.player.pawn_controller().is_some()
    }
}

pub(crate) fn execute_shockwave(action: ShockwaveAction) -> Result<(), Fault> {
    let before = s2sdk::GetEntityAbsVelocity(action.player.pawn_handle);
    let after = Vec3 {
        x: before.x + action.delta.x,
        y: before.y + action.delta.y,
        z: before.z + action.delta.z,
    };
    if ![before.x, before.y, before.z, after.x, after.y, after.z].iter().all(|v| v.is_finite()) {
        return Err(Fault::mechanism(Mechanism::HeGrenadeImpulse, "HE shockwave velocity unavailable"));
    }
    s2sdk::SetEntityAbsVelocity(action.player.pawn_handle, &after);
    if s2sdk::IsValidEntHandle(action.player.pawn_handle) {
        let actual = s2sdk::GetEntityAbsVelocity(action.player.pawn_handle);
        if ![(actual.x, after.x), (actual.y, after.y), (actual.z, after.z)]
            .iter()
            .all(|(a, b)| a.is_finite() && (a - b).abs() <= 0.1)
        {
            return Err(Fault::mechanism(
                Mechanism::HeGrenadeImpulse,
                "HE shockwave velocity write/readback failed",
            ));
        }
    }
    Ok(())
}

pub(crate) fn execute_guidance(
    mut action: GuidanceAction,
    current: impl Fn(GuidanceAction) -> bool,
    confirm_fuse_pause: impl FnOnce() -> bool,
) -> Result<(), Fault> {
    let fault = |reason| Fault::mechanism(Mechanism::GrenadeGuidance, reason);
    if !current(action) {
        return Ok(());
    }
    if let Some(mut fuse_pause) = action.fuse_pause
        && action.pause_fuse
    {
        // The entry check matched the live projectile and native deadline.
        // Runtime confirms the new deadline against the lease that requested it.
        set_grenade_detonate_deadline(action.handle, fuse_pause.held_deadline);
        if !confirm_fuse_pause() {
            return Ok(());
        }
        fuse_pause.confirmed = true;
        action.fuse_pause = Some(fuse_pause);
        action.pause_fuse = false;
        if !current(action) {
            return Ok(());
        }
    }
    if action.delta_seconds == 0.0 {
        return Ok(());
    }
    let velocity = s2sdk::GetEntityAbsVelocity(action.handle);
    let origin = s2sdk::GetEntityAbsOrigin(action.handle);
    let feet = s2sdk::GetClientAbsOrigin(action.target.slot);
    let eyes = s2sdk::GetClientEyePosition(action.target.slot);
    let target = Vec3 {
        x: feet.x + (eyes.x - feet.x) * 0.5,
        y: feet.y + (eyes.y - feet.y) * 0.5,
        z: feet.z + (eyes.z - feet.z) * 0.5,
    };
    let direction = [target.x - origin.x, target.y - origin.y, target.z - origin.z];
    let velocity = [velocity.x, velocity.y, velocity.z];
    if velocity.iter().chain(direction.iter()).any(|value| !value.is_finite()) {
        return Err(fault("grenade guidance projectile velocity or target direction is unavailable"));
    }
    let desired = funrounds_core::turn_projectile_velocity(velocity, direction, action.delta_seconds, action.settings)
        .ok_or_else(|| fault("grenade guidance velocity calculation rejected current motion"))?;
    let output = Vec3 {
        x: desired[0],
        y: desired[1],
        z: desired[2],
    };
    s2sdk::SetEntityAbsVelocity(action.handle, &output);
    if !s2sdk::IsValidEntHandle(action.handle)
        || s2sdk::GetEntityClassname(action.handle).as_str() != classname(action.source.kind)
        || thrower(action.handle) != action.source.player.pawn_handle
    {
        return Err(fault("grenade guidance projectile identity changed after velocity write"));
    }
    let actual = s2sdk::GetEntityAbsVelocity(action.handle);
    if ![(actual.x, output.x), (actual.y, output.y), (actual.z, output.z)]
        .iter()
        .all(|(actual, expected)| actual.is_finite() && (actual - expected).abs() <= 0.1)
    {
        return Err(fault("grenade guidance velocity write/readback failed"));
    }
    Ok(())
}

pub(crate) fn execute_guidance_fuse_restore(action: GuidanceFuseRestoreAction, current: impl Fn() -> bool) -> Result<(), Fault> {
    let fault = |reason| Fault::mechanism(Mechanism::GrenadeGuidance, reason);
    if !current() {
        return Ok(());
    }
    if !s2sdk::IsValidEntHandle(action.handle)
        || s2sdk::GetEntityClassname(action.handle).as_str() != classname(action.source.kind)
        || (action.source.random_grenade_fuse.is_none() && thrower(action.handle) != action.source.player.pawn_handle)
    {
        return Ok(());
    }
    let now = s2sdk::GetGameTime();
    if !now.is_finite() {
        return Err(fault("grenade guidance fuse restore has no finite game time"));
    }
    let deadline = grenade_detonate_deadline(action.handle);
    // A randomized fuse can start with the native deadline already held.
    // Only restore if guidance actually moved it and still owns the live value.
    if same_fuse_deadline(deadline, action.fuse_pause.native_deadline)
        || !same_fuse_deadline(deadline, action.fuse_pause.held_deadline)
        || action.fuse_pause.held_deadline <= f64::from(now)
    {
        return Ok(());
    }
    let resume_deadline = action
        .restore_deadline
        .unwrap_or_else(|| f64::from((f64::from(now) + action.fuse_pause.remaining_seconds) as f32));
    if !resume_deadline.is_finite() || (action.restore_deadline.is_none() && resume_deadline <= f64::from(now)) {
        return Err(fault("grenade guidance fuse remaining time cannot be represented"));
    }
    if !current()
        || !s2sdk::IsValidEntHandle(action.handle)
        || s2sdk::GetEntityClassname(action.handle).as_str() != classname(action.source.kind)
        || (action.source.random_grenade_fuse.is_none() && thrower(action.handle) != action.source.player.pawn_handle)
        || !same_fuse_deadline(grenade_detonate_deadline(action.handle), action.fuse_pause.held_deadline)
    {
        return Ok(());
    }
    set_grenade_detonate_deadline(action.handle, resume_deadline);
    let actual = grenade_detonate_deadline(action.handle);
    if !s2sdk::IsValidEntHandle(action.handle)
        || s2sdk::GetEntityClassname(action.handle).as_str() != classname(action.source.kind)
        || (action.source.random_grenade_fuse.is_none() && thrower(action.handle) != action.source.player.pawn_handle)
        || !same_fuse_deadline(actual, resume_deadline)
    {
        return Err(fault("grenade guidance native fuse restore write/readback failed"));
    }
    Ok(())
}

fn clear_line(start: Vec3, end: Vec3, ignore: i32, target: Option<i32>) -> bool {
    let mut position = Vec3 {
        x: f32::NAN,
        y: f32::NAN,
        z: f32::NAN,
    };
    let mut fraction = f64::NAN;
    let mut hit = true;
    let mut entity = -1;
    let mut solid = false;
    let _ = s2sdk::TraceLine(
        &start,
        &end,
        TRACE_MASK,
        ignore,
        &mut position,
        &mut fraction,
        &mut hit,
        &mut entity,
        &mut solid,
    );
    fraction.is_finite()
        && (0.0..=1.0).contains(&fraction)
        && [position.x, position.y, position.z].iter().all(|v| v.is_finite())
        && !solid
        && (target.is_some_and(|target| hit && target == entity) || !hit && fraction >= 0.999)
}

fn qualifies(source: LivePlayer, target: LivePlayer, kind: GrenadeKind, handle: i32, radius: f32) -> Result<bool, &'static str> {
    let source_team = s2sdk::GetClientTeam(source.slot) as i32;
    if source == target || !matches!(source_team, 2 | 3) {
        return Ok(false);
    }
    if s2sdk::GetClientTeam(target.slot) as i32 == source_team && super::shooting::teammates_are_friendly()? {
        return Ok(false);
    }
    let origin = s2sdk::GetEntityAbsOrigin(handle);
    let feet = s2sdk::GetClientAbsOrigin(target.slot);
    let eyes = s2sdk::GetClientEyePosition(target.slot);
    let body = Vec3 {
        x: feet.x + (eyes.x - feet.x) * 0.5,
        y: feet.y + (eyes.y - feet.y) * 0.5,
        z: feet.z + (eyes.z - feet.z) * 0.5,
    };
    let distance = f64::from(origin.x - body.x).powi(2) + f64::from(origin.y - body.y).powi(2) + f64::from(origin.z - body.z).powi(2);
    if !distance.is_finite() || distance > f64::from(radius).powi(2) {
        return Ok(false);
    }
    if needs_facing(kind) {
        // Flash proximity is only useful while the target faces the flash and
        // its eyes have a clear path to the projectile.
        Ok(faces_point(eyes, s2sdk::GetClientEyeAngles(target.slot), origin) && clear_line(eyes, origin, target.pawn_handle, Some(handle)))
    } else {
        Ok(clear_line(origin, body, handle, Some(target.pawn_handle)))
    }
}

fn elapsed(now: f32, started_at: f32, delay_seconds: f32) -> bool {
    delay_seconds == 0.0 || now.is_finite() && started_at.is_finite() && f64::from(now) - f64::from(started_at) >= f64::from(delay_seconds)
}

fn needs_facing(kind: GrenadeKind) -> bool {
    kind == GrenadeKind::Flash
}

fn faces_point(eyes: Vec3, angles: Vec3, point: Vec3) -> bool {
    if ![eyes.x, eyes.y, eyes.z, angles.x, angles.y, angles.z, point.x, point.y, point.z]
        .iter()
        .all(|value| value.is_finite())
    {
        return false;
    }
    let forward = crate::projectiles::forward(angles);
    let toward_point = [
        f64::from(point.x) - f64::from(eyes.x),
        f64::from(point.y) - f64::from(eyes.y),
        f64::from(point.z) - f64::from(eyes.z),
    ];
    let dot = f64::from(forward.x) * toward_point[0] + f64::from(forward.y) * toward_point[1] + f64::from(forward.z) * toward_point[2];
    dot.is_finite() && dot > 0.0
}

pub(crate) fn execute(action: Action) -> Result<(), Fault> {
    if matches!(action.source.kind, GrenadeKind::Molotov | GrenadeKind::Incendiary) {
        if action.source.random_grenade_fuse.is_some() {
            random_fuse::set_native_hold(action.handle, action.source.kind, random_fuse::NativeHold::Release)?;
        }
        return descend(action.handle, action.source.kind);
    }
    if matches!(action.source.kind, GrenadeKind::Smoke | GrenadeKind::Decoy) {
        let kind = typed_grenade_kind(action.source.kind);
        let Some(request) = (unsafe { crate::imomoe_native_base::__imomoe_native_base_DetonateGrenade }) else {
            return Err(Fault::mechanism(
                Mechanism::ProximityFuse(action.source.kind),
                "native grenade detonation unavailable",
            ));
        };
        if !matches!(unsafe { request(action.handle, kind) }, 0 | 1) {
            return Err(Fault::mechanism(
                Mechanism::ProximityFuse(action.source.kind),
                "native grenade detonation rejected",
            ));
        }
    } else {
        let pointer = s2sdk::EntHandleToEntPointer(action.handle);
        let now = f64::from(s2sdk::GetGameTime());
        let previous = s2sdk::GetEntSchemaFloat2(pointer, &Str::from_str(PROJECTILE_CLASS), &Str::from_str("m_flDetonateTime"), 0);
        // Do not revive or delay an already due natural detonation.
        if previous.is_finite() && previous > now {
            s2sdk::SetEntSchemaFloat2(
                pointer,
                &Str::from_str(PROJECTILE_CLASS),
                &Str::from_str("m_flDetonateTime"),
                now,
                true,
                0,
            );
            if s2sdk::IsValidEntHandle(action.handle)
                && s2sdk::GetEntSchemaFloat2(pointer, &Str::from_str(PROJECTILE_CLASS), &Str::from_str("m_flDetonateTime"), 0) != now
            {
                return Err(Fault::mechanism(
                    Mechanism::ProximityFuse(action.source.kind),
                    "grenade deadline write/readback failed",
                ));
            }
        }
    }
    Ok(())
}
// One velocity impulse: keep horizontal travel, original fuse and collision
// handling. A committed impulse is not a property lease to restore on disable.
fn descend(handle: i32, kind: GrenadeKind) -> Result<(), Fault> {
    let fault = |reason| Fault::mechanism(Mechanism::ProximityFuse(kind), reason);
    match native_detonation_state(handle, kind) {
        Some(1) => return Ok(()), // Natural collision/detonation already owns this entity.
        Some(0) => {}
        _ => return Err(fault("native grenade state rejected")),
    }
    let previous = s2sdk::GetEntityAbsVelocity(handle);
    if ![previous.x, previous.y, previous.z].iter().all(|value| value.is_finite()) {
        return Err(fault("grenade velocity read failed"));
    }
    let desired = Vec3 {
        z: previous.z.min(-1200.0),
        ..previous
    };
    s2sdk::SetEntityAbsVelocity(handle, &desired);
    if s2sdk::IsValidEntHandle(handle) {
        let actual = s2sdk::GetEntityAbsVelocity(handle);
        if ![(actual.x, desired.x), (actual.y, desired.y), (actual.z, desired.z)]
            .iter()
            .all(|(actual, desired)| actual.is_finite() && (actual - desired).abs() <= 0.1)
        {
            return Err(fault("grenade descent write/readback failed"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
