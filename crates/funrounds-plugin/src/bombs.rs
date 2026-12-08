// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

mod properties;
mod quick_defuse;
#[cfg(test)]
mod tests;

use properties::*;
pub use quick_defuse::WirePolicy;
use quick_defuse::*;
pub(crate) use quick_defuse::{PlantWireSelection, QuickCutError, QuickCutOutcome, QuickCutRequest, WireColor};

use crate::{
    capability::{Probe, imports},
    chicken_entities::C4_BACK_OFFSET,
    fault::{Fault, Mechanism},
    game::{LivePlayer, entity_handles},
    imomoe_native_base as native, s2sdk,
};
use funrounds_core::v2::{
    BombSettingsV2, Capabilities, DrawValue,
    world::{BombBounceSettings, BombMobileBlastSettings},
};
use funrounds_core::{BombKind, PlayerIdentity, PlayerTask, PlayerTracker, RoundGeneration};
use plugify::{Str, Vec3};
use rand::{Rng, RngExt};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

const PLANTED: &str = "CPlantedC4";
// The normal post-event update and one further tick for a late entity.
const PLANT_ENTITY_WINDOW_TICKS: i32 = 2;
const C4: &str = "CC4";
const ZERO: Vec3 = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
const BLAST: &str = "CEnvExplosion";

#[derive(Clone, Copy, PartialEq)]
pub struct Explosion {
    bomb: i32,
    map_epoch: u64,
    round: RoundGeneration,
    position: Vec3,
    blast: BombMobileBlastSettings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CarryPose {
    World,
    Hand,
    Back,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PlantingSide {
    Terrorist,
    CounterTerrorist,
}

impl PlantingSide {
    fn from_team(team: i32) -> Option<Self> {
        match team {
            2 => Some(Self::Terrorist),
            3 => Some(Self::CounterTerrorist),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CarryPlacement {
    pub player: Option<LivePlayer>,
    pub pose: CarryPose,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActionKind {
    SpawnChicken {
        round: RoundGeneration,
        bomb: i32,
    },
    SpawnProxy {
        round: RoundGeneration,
        bomb: i32,
        carrier: PlayerTask,
    },
    PlaceCarry {
        round: RoundGeneration,
        bomb: i32,
        proxy: i32,
        target: CarryPlacement,
        previous_owner: Option<LivePlayer>,
    },
    Cleanup {
        round: RoundGeneration,
        bomb: i32,
        chicken: Option<i32>,
        proxy: Option<i32>,
    },
    RemoveEntity {
        handle: i32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Action {
    id: u64,
    map_epoch: u64,
    kind: ActionKind,
}

impl Action {
    pub(crate) fn cleanup_chicken(self) -> Option<i32> {
        match self.kind {
            ActionKind::Cleanup { chicken, .. } => chicken,
            _ => None,
        }
    }

    pub fn is_cleanup(self) -> bool {
        matches!(self.kind, ActionKind::Cleanup { .. } | ActionKind::RemoveEntity { .. })
    }
}

pub enum ActionResult {
    Chicken(i32),
    Proxy(i32),
    Placed(CarryPlacement),
    Cleaned(Vec<i32>),
    ScaleRestorePending,
    Removed(i32),
    CreationFailed { created: Option<i32>, error: Fault },
}

pub fn capabilities(
    events: Probe,
    plant_tracking_events: Probe,
    explosion_event: Probe,
    round_prestart: bool,
    reasons: &mut Vec<String>,
) -> Capabilities {
    let mut entity_iteration = Probe::default();
    imports!(entity_iteration;
        __s2sdk_GetFirstActiveEntity, __s2sdk_GetNextActiveEntity,
        __s2sdk_GetEntityClassname, __s2sdk_IsValidEntHandle,
    );
    let mut timing = entity_iteration.clone();
    timing.include(events.clone());
    for (class, field) in [
        (C4, "m_fArmedTime"),
        (C4, "m_bStartedArming"),
        (PLANTED, "m_flC4Blow"),
        (PLANTED, "m_flTimerLength"),
        (PLANTED, "m_flDefuseLength"),
        (PLANTED, "m_flDefuseCountDown"),
        (PLANTED, "m_hBombDefuser"),
        (PLANTED, "m_bBeingDefused"),
        (PLANTED, "m_bCannotBeDefused"),
        (PLANTED, "m_bBombTicking"),
        (PLANTED, "m_bBombDefused"),
        ("CCSPlayerPawn", "m_iProgressBarDuration"),
        ("CCSPlayerPawn", "m_flProgressBarStartTime"),
    ] {
        timing.schema(class, field);
    }
    imports!(timing;
        __s2sdk_GetEntSchema2, __s2sdk_GetEntSchemaEnt2, __s2sdk_SetEntSchema2,
        __s2sdk_GetEntSchemaFloat2, __s2sdk_SetEntSchemaFloat2,
    );
    let mut bomb_tracking = entity_iteration.clone();
    bomb_tracking.include(plant_tracking_events);
    bomb_tracking.schema(PLANTED, "m_bBombTicking");
    bomb_tracking.schema(PLANTED, "m_bBombDefused");
    imports!(bomb_tracking; __s2sdk_GetEntSchema2, __s2sdk_EntHandleToEntPointer, __s2sdk_EntPointerToEntHandle);
    let mut owned_removal = Probe::default();
    owned_removal.schema("CEntityInstance", "m_pEntity");
    owned_removal.schema("CEntityIdentity", "m_flags");
    imports!(owned_removal; __s2sdk_EntHandleToEntPointer);
    let mut moving_explosion = explosion_event;
    for (class, field) in [
        (BLAST, "m_iMagnitude"),
        (BLAST, "m_flPlayerDamage"),
        (BLAST, "m_iRadiusOverride"),
        (BLAST, "m_hInflictor"),
        ("CBaseEntity", "m_spawnflags"),
    ] {
        moving_explosion.schema(class, field);
    }
    imports!(moving_explosion; __s2sdk_SetEntSchemaEnt2, __s2sdk_SetEntityOwner, __s2sdk_GetEntityOwner);
    let mut chicken = timing.clone();
    chicken.require(round_prestart, "event:round_prestart");
    chicken.include(moving_explosion.clone());
    chicken.include(owned_removal.clone());
    chicken.schema("CBaseEntity", "m_bTakesDamage");
    chicken.schema("CBaseEntity", "m_fEffects");
    chicken.require(
        unsafe {
            let set = native::__imomoe_native_base_SetChickenUseBlocked;
            set.is_some() && native::__imomoe_native_base_HasChickenFollowBlockSupport.is_some_and(|probe| probe())
        },
        "native:scoped chicken use blocking",
    );
    imports!(chicken;
        __s2sdk_CreateEntityByName, __s2sdk_DispatchSpawn, __s2sdk_SetEntityParent,
        __s2sdk_AcceptEntityInput, __s2sdk_GetEntityParent, __s2sdk_SetEntityLocalOrigin,
        __s2sdk_GetEntityModelScale, __s2sdk_SetEntityModelScale,
        __s2sdk_GetEntityAngRotation, __s2sdk_GetEntityAbsOrigin, __s2sdk_SetEntityAbsOrigin,
        __s2sdk_TeleportEntity, __s2sdk_RemoveEntity,
    );
    let mut carry = timing.clone();
    carry.include(moving_explosion);
    carry.include(owned_removal);
    carry.schema(C4, "m_bBombPlacedAnimation");
    carry.schema("CBaseEntity", "m_hOwnerEntity");
    carry.schema("CBaseEntity", "m_fEffects");
    carry.require(crate::parameters::has_convar("mp_anyone_can_pickup_c4"), "convar:mp_anyone_can_pickup_c4");
    imports!(carry;
        __s2sdk_GiveNamedItem, __s2sdk_SetEntSchemaEnt2, __s2sdk_DropWeapon,
        __s2sdk_SetEntityOwner, __s2sdk_GetEntityOwner, __s2sdk_SetEntityParent,
        __s2sdk_AcceptEntityInput, __s2sdk_GetEntityParent, __s2sdk_GetEntityAbsOrigin,
        __s2sdk_SetEntityAbsOrigin, __s2sdk_TeleportEntity, __s2sdk_ScriptLookupAttachment,
        __s2sdk_GetEntityAttachmentOrigin, __s2sdk_GetEntityAttachmentAngles,
        __s2sdk_RemoveEntity, __s2sdk_IsClientInGame,
    );
    let mut bounce = entity_iteration;
    imports!(bounce; __s2sdk_GetEntityOwner, __s2sdk_SetEntityAbsVelocity);
    Capabilities {
        bomb_tracking: bomb_tracking.record("bomb_tracking", reasons),
        bomb_timing: timing.record("bomb_timing", reasons),
        chicken_bomb: chicken.record("chicken_bomb", reasons),
        carry_bomb: carry.record("carry_bomb", reasons),
        bomb_bounce: bounce.record("bomb_bounce", reasons),
        ..Capabilities::default()
    }
}

#[derive(Default)]
struct Planting {
    task: Option<PlayerTask>,
    weapon: Option<i32>,
    arming_tick: Option<i32>,
    wire_open: bool,
    wire: Option<WireColor>,
}

#[derive(Clone, Copy)]
struct DefuseCandidate {
    task: PlayerTask,
    tick: i32,
    origin: Option<Vec3>,
    kit: bool,
}

const DEFUSE_SETTLE_TICKS: i32 = 16;

struct DefuseAction {
    pawn: i32,
    task: Option<PlayerTask>,
    kit: bool,
    quick: bool,
    present_pending: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CleanupState {
    Ready,
    Queued,
    Finished,
}

#[derive(Clone)]
struct Planted {
    handle: i32,
    round: RoundGeneration,
    planted_tick: i32,
    kind: BombKind,
    mobile_blast: Option<BombMobileBlastSettings>,
    chicken_scale: Option<DrawValue<f32>>,
    planter: Option<PlayerTask>,
    planter_slot: i32,
    planting_side: Option<PlantingSide>,
    chicken: Option<i32>,
    proxy: Option<i32>,
    placement: Option<CarryPlacement>,
    spawn_pending: bool,
    placement_pending: bool,
    cleanup: CleanupState,
    quick_bomb: Option<QuickBomb>,
    instant_carrier_drop: bool,
    applied_fuse: Option<AppliedFuse>,
}

pub(super) struct PlantCompletion {
    pub slot: i32,
    pub round: RoundGeneration,
    pub task: Option<PlayerTask>,
    pub origin: Option<Vec3>,
    pub event_handle: Option<i32>,
    pub team: i32,
    pub tick: i32,
    pub kind: BombKind,
    pub chicken_scale: Option<DrawValue<f32>>,
}

#[derive(Clone)]
struct PendingPlant {
    pending_id: u64,
    round: RoundGeneration,
    tick: i32,
    planter: Option<PlayerTask>,
    planter_slot: i32,
    planter_origin: Option<Vec3>,
    event_handle: Option<i32>,
    saw_multiple_handles: bool,
    planting_side: Option<PlantingSide>,
    kind: BombKind,
    chicken_scale: Option<DrawValue<f32>>,
    wire: Option<WireColor>,
}

impl PendingPlant {
    fn last_tick(&self) -> i32 {
        self.tick.saturating_add(PLANT_ENTITY_WINDOW_TICKS)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct PlantTiming {
    timer_length: f32,
    blow_time: f32,
}

#[derive(Clone, Copy)]
struct AppliedFuse {
    held_after_round: bool,
}

fn plant_timing(settings: Option<&BombSettingsV2>, now: f32) -> Option<PlantTiming> {
    settings.map(|settings| PlantTiming {
        timer_length: settings.explode_time,
        blow_time: now + settings.explode_time,
    })
}

fn should_bounce_dropped_c4(configured: Option<bool>, available: bool) -> bool {
    // Legacy C4 bounce applied globally. A mode with explicit bomb settings can
    // still opt into or out of the behavior.
    available && configured.unwrap_or(true)
}

fn dropped_native_c4(classname: &str, valid: bool, has_owner: bool, tracked_carry_proxy: bool) -> bool {
    valid && classname == "weapon_c4" && !has_owner && !tracked_carry_proxy
}

fn defuse_duration(settings: Option<&BombSettingsV2>, kit: bool) -> Option<f32> {
    settings.map(|settings| if kit { settings.defuse_kit_time } else { settings.defuse_time })
}

fn native_model_scale_candidate(kind: BombKind, handle: i32) -> Option<i32> {
    (kind == BombKind::Native).then_some(handle)
}

struct RandomPlantTimes {
    round: RoundGeneration,
    by_slot: HashMap<i32, (PlayerIdentity, f32)>,
}

#[derive(Default)]
pub(super) struct BombUpdate {
    pub retired: Vec<i32>,
    pub replaced_defuses: Vec<i32>,
    pub faults: Vec<Fault>,
}

#[derive(Default)]
pub struct Bombs {
    planting: BTreeMap<i32, Planting>,
    applied_plant_time: VecDeque<(i32, f32)>,
    random_plant_times: Option<RandomPlantTimes>,
    plant_graces: BTreeMap<i32, PlantWireGrace>,
    closed_plant_slots: Vec<i32>,
    defuse_candidates: Vec<DefuseCandidate>,
    defusing: BTreeMap<i32, DefuseAction>,
    known_round: Option<RoundGeneration>,
    known_planted: HashSet<i32>,
    ambiguous_plant_handles: HashSet<i32>,
    pending_plants: Vec<PendingPlant>,
    next_pending_id: u64,
    newly_planted_native_scale: VecDeque<i32>,
    newly_created_chicken_scale: Option<(i32, i32, Option<DrawValue<f32>>)>,
    native_model_scale_restores: HashSet<i32>,
    planted: BTreeMap<i32, Planted>,
    completed_display: BTreeMap<i32, Planted>,
    retiring_bombs: BTreeMap<i32, Planted>,
    display_generation: Option<RoundGeneration>,
    bouncing: HashMap<i32, f32>,
    retiring: HashSet<i32>,
    chicken_use_blocks: HashMap<i32, bool>,
    retiring_pending: HashSet<i32>,
    prestart_cleanup: bool,
    prestart_retiring: HashSet<i32>,
    properties: Vec<OwnedProperty>,
    next_action: u64,
    map_epoch: u64,
    queued: Vec<Action>,
    pending_actions: HashMap<u64, Action>,
    pending_explosion: VecDeque<Explosion>,
    exploded: HashSet<i32>,
    suppressed_explosions: HashSet<i32>,
    active_explosion: Option<i32>,
}

impl Bombs {
    #[cfg(test)]
    pub(crate) fn seed_round_end_display_fixture(&mut self, round: RoundGeneration, bomb: i32, chicken: i32) {
        self.planted.insert(
            bomb,
            Planted {
                handle: bomb,
                round,
                planted_tick: 0,
                kind: BombKind::Chicken,
                mobile_blast: Some(BombMobileBlastSettings::default()),
                chicken_scale: None,
                planter: None,
                planter_slot: -1,
                planting_side: None,
                chicken: Some(chicken),
                proxy: None,
                placement: None,
                spawn_pending: false,
                placement_pending: false,
                cleanup: CleanupState::Ready,
                quick_bomb: None,
                instant_carrier_drop: false,
                applied_fuse: None,
            },
        );
    }

    pub fn begin_round_prestart_cleanup(&mut self) {
        self.prestart_cleanup = true;
        self.prestart_retiring.clear();
        self.newly_planted_native_scale.clear();
        self.newly_created_chicken_scale = None;
    }

    pub fn finish_round_prestart_cleanup(&mut self) {
        self.prestart_cleanup = false;
    }

    pub fn refresh_prestart_retirements(&mut self) -> Result<(), Fault> {
        self.retiring.retain(|handle| s2sdk::IsValidEntHandle(*handle));
        self.retiring_pending.retain(|handle| self.retiring.contains(handle));
        self.prestart_retiring.retain(|handle| self.retiring.contains(handle));
        self.release_chicken_use_blocks(|handle| !s2sdk::IsValidEntHandle(handle))
    }

    pub fn prestart_removals_ready(&self) -> bool {
        !self.prestart_cleanup
            && !self.retiring.is_empty()
            && self.retiring == self.prestart_retiring
            && self.tracking_is_clean()
            && self.retiring_pending.is_empty()
    }

    pub fn confirm_prestart_removals_after_round_reset(&mut self) -> Result<(), Fault> {
        let released = self.refresh_prestart_retirements();
        self.prestart_cleanup = false;
        self.prestart_retiring.clear();
        self.retire_finished_entities();
        released
    }

    pub fn excludes_suicide_c4(&self, player: LivePlayer, weapon: i32) -> bool {
        self.planted
            .values()
            .chain(self.completed_display.values())
            .chain(self.retiring_bombs.values())
            .any(|bomb| bomb.proxy == Some(weapon) || bomb.placement.is_some_and(|placement| placement.player == Some(player)))
    }

    pub fn wire_policy(&self, round: RoundGeneration, handle: i32) -> WirePolicy {
        let Some(planted) = self.planted.get(&handle).filter(|bomb| bomb.round == round) else {
            return if !self.known_planted.contains(&handle) && self.pending_plants.iter().any(|pending| pending.round == round) {
                WirePolicy::Unknown
            } else {
                WirePolicy::Untracked
            };
        };
        match planted.planting_side {
            Some(_) => WirePolicy::Allowed,
            None => WirePolicy::Unknown,
        }
    }

    pub fn capture_explosion(&mut self, round: RoundGeneration, event_handle: Option<i32>, planter_slot: i32) -> Option<i32> {
        let bomb = match event_handle {
            Some(handle) => self.tracked_planted(round, handle)?.clone(),
            None => self.fallback_exploded_bomb(round, planter_slot)?,
        };

        if bomb.planting_side.is_some()
            && matches!(bomb.kind, BombKind::Chicken | BombKind::Carry)
            && let Some(blast) = bomb.mobile_blast
            && !self.exploded.contains(&bomb.handle)
            && s2sdk::IsValidEntHandle(bomb.handle)
        {
            self.remember_explosion(Explosion {
                bomb: bomb.handle,
                map_epoch: self.map_epoch,
                round,
                position: s2sdk::GetEntityAbsOrigin(bomb.handle),
                blast,
            });
        }
        self.close_grace(GraceTarget::Planted(bomb.handle));
        Some(bomb.handle)
    }

    fn fallback_exploded_bomb(&self, round: RoundGeneration, planter_slot: i32) -> Option<Planted> {
        let in_event_scope = |bomb: &Planted| {
            (bomb.round == round || self.display_generation == Some(round)) && (planter_slot < 0 || bomb.planter_slot == planter_slot)
        };
        let bombs = self.planted.values().chain(self.completed_display.values());
        let tracked: Vec<_> = bombs
            .clone()
            .filter(|&bomb| {
                in_event_scope(bomb)
                    && !self.exploded.contains(&bomb.handle)
                    && s2sdk::IsValidEntHandle(bomb.handle)
                    && integer(bomb.handle, PLANTED, "m_bBombDefused") == 0
            })
            .cloned()
            .collect();
        if tracked.is_empty() {
            return None;
        }
        let stopped = |handle| integer(handle, PLANTED, "m_bBombTicking") == 0;
        let terminal: Vec<_> = tracked.iter().filter(|bomb| stopped(bomb.handle)).collect();
        let untracked: Vec<_> = live_planted_handles()
            .into_iter()
            .filter(|handle| {
                !self.planted.contains_key(handle)
                    && !self.completed_display.contains_key(handle)
                    && !self.exploded.contains(handle)
                    && integer(*handle, PLANTED, "m_bBombDefused") == 0
            })
            .collect();
        if untracked.iter().any(|&handle| stopped(handle)) {
            return None;
        }
        match terminal.as_slice() {
            [bomb] => return Some((**bomb).clone()),
            [] => {}
            _ => return None,
        }

        // An earlier blast can emit a duplicate event before the next bomb stops.
        if bombs.filter(|bomb| in_event_scope(bomb)).any(|bomb| self.exploded.contains(&bomb.handle)) {
            return None;
        }
        // A pre-stop event can be attributed by the fuse only if no other C4 is due.
        let now = s2sdk::GetGameTime();
        let due = |handle| float(handle, PLANTED, "m_flC4Blow") <= now;
        if untracked.into_iter().any(due) {
            return None;
        }
        let mut matches = tracked.into_iter().filter(|bomb| due(bomb.handle));
        let only = matches.next()?;
        matches.next().is_none().then_some(only)
    }

    pub(crate) fn player_carrier_bomb(&self, round: RoundGeneration, preferred: Option<i32>, spent: &HashSet<i32>) -> Option<(i32, PlayerTask)> {
        let eligible = |bomb: &Planted| {
            if bomb.round != round
                || bomb.kind != BombKind::Native
                || bomb.planting_side != Some(PlantingSide::Terrorist)
                || bomb.instant_carrier_drop
                || spent.contains(&bomb.handle)
            {
                return None;
            }
            carrier_fuse(bomb.handle).and(bomb.planter).map(|planter| (bomb.handle, planter))
        };
        preferred
            .and_then(|handle| self.planted.get(&handle))
            .and_then(eligible)
            .or_else(|| self.planted.values().find_map(eligible))
    }

    pub(crate) fn arm_carrier_drop(&mut self, round: RoundGeneration, handle: i32) -> Result<(), Fault> {
        let Some(bomb) = self.planted.get_mut(&handle).filter(|bomb| bomb.round == round) else {
            return Ok(());
        };
        bomb.instant_carrier_drop = true;
        bomb.quick_bomb = None;
        self.close_grace(GraceTarget::Planted(handle));
        if let Some(defuse) = self.defusing.get_mut(&handle) {
            defuse.quick = false;
            defuse.present_pending = false;
        }
        if s2sdk::IsValidEntHandle(handle)
            && let Some(pawn) = defusing_pawn(handle)
        {
            if let Some(previous) = self
                .defusing
                .iter()
                .find_map(|(&other, action)| (other != handle && action.pawn == pawn).then_some(other))
            {
                self.abort_defuse_for_bomb(previous)?;
            }
            if self.defusing.get(&handle).is_some_and(|action| action.pawn != pawn) {
                self.abort_defuse_for_bomb(handle)?;
            }
            if let std::collections::btree_map::Entry::Vacant(entry) = self.defusing.entry(handle) {
                // Native can bind the pawn before FunRounds can resolve its player task.
                let candidate = self
                    .defuse_candidates
                    .extract_if(.., |candidate| {
                        candidate.task.round == round && candidate.task.player.pawn_handle as i32 == pawn
                    })
                    .next();
                entry.insert(DefuseAction {
                    pawn,
                    task: candidate.map(|candidate| candidate.task),
                    kit: candidate.is_some_and(|candidate| candidate.kit),
                    quick: false,
                    present_pending: false,
                });
            }
            self.write_defuse_timing(handle, pawn, 0.0, s2sdk::GetGameTime())?;
        }
        Ok(())
    }

    fn remember_explosion(&mut self, explosion: Explosion) {
        if self.exploded.insert(explosion.bomb) {
            self.suppressed_explosions.insert(explosion.bomb);
            self.pending_explosion.push_back(explosion);
        }
    }

    pub fn take_explosion(&mut self, round: RoundGeneration) -> Option<Explosion> {
        if self.active_explosion.is_some() {
            return None;
        }
        while let Some(explosion) = self.pending_explosion.pop_front() {
            if (explosion.round == round || self.display_generation == Some(round)) && s2sdk::IsValidEntHandle(explosion.bomb) {
                self.active_explosion = Some(explosion.bomb);
                return Some(explosion);
            }
            self.suppressed_explosions.remove(&explosion.bomb);
        }
        None
    }

    pub fn finish_explosion(&mut self, explosion: Explosion, temporary: i32, succeeded: bool) -> bool {
        if explosion.map_epoch != self.map_epoch || self.active_explosion != Some(explosion.bomb) {
            return false;
        }
        self.active_explosion = None;
        if !succeeded {
            self.suppressed_explosions.remove(&explosion.bomb);
        }
        if s2sdk::IsValidEntHandle(temporary) {
            self.retiring.insert(temporary);
        }
        true
    }

    pub fn blocks_native_explosion(&self, inflictor: i32) -> bool {
        self.suppressed_explosions.contains(&inflictor) && self.active_explosion != Some(inflictor)
    }

    pub fn prepare_carrier_disconnect(&mut self, round: RoundGeneration, player: LivePlayer) -> Vec<Action> {
        let candidates: Vec<_> = self
            .planted
            .values()
            .chain(self.completed_display.values())
            .filter_map(|bomb| {
                let proxy = bomb.proxy.filter(|&proxy| s2sdk::IsValidEntHandle(proxy))?;
                Some((bomb.handle, s2sdk::GetEntityOwner(proxy)))
            })
            .collect();
        candidates
            .into_iter()
            .filter_map(|(bomb, owner)| self.queue_carrier_release(round, bomb, player, owner))
            .collect()
    }

    fn queue_carrier_release(&mut self, round: RoundGeneration, handle: i32, player: LivePlayer, owner: i32) -> Option<Action> {
        let bomb = self.tracked_planted(round, handle)?;
        let proxy = bomb.proxy?;
        if bomb.placement_pending || owner != player.pawn_handle {
            return None;
        }
        self.queue(ActionKind::PlaceCarry {
            round,
            bomb: handle,
            proxy,
            target: CarryPlacement {
                player: None,
                pose: CarryPose::World,
            },
            previous_owner: Some(player),
        });
        self.tracked_planted_mut(round, handle).expect("tracked carry bomb").placement_pending = true;
        // Execute this release before the native disconnect resumes, not on the next frame.
        self.queued.pop()
    }

    pub fn seed_random_plant_times(
        &mut self,
        round: RoundGeneration,
        setting: &DrawValue<f32>,
        identities: impl Iterator<Item = PlayerIdentity>,
        rng: &mut impl Rng,
    ) {
        self.random_plant_times = Some(RandomPlantTimes {
            round,
            by_slot: identities.map(|player| (player.slot, (player, setting.sample(rng)))).collect(),
        });
    }

    pub fn plant_duration(&mut self, setting: &DrawValue<f32>, task: PlayerTask, players: &PlayerTracker, rng: &mut impl Rng) -> f32 {
        if let DrawValue::Fixed(value) = setting {
            return *value;
        }
        if self.random_plant_times.as_ref().is_none_or(|times| times.round != task.round) {
            self.seed_random_plant_times(task.round, setting, std::iter::empty(), rng);
        }
        let times = self.random_plant_times.as_mut().expect("plant durations belong to the current round");
        let (connection, seconds) = times
            .by_slot
            .entry(task.player.slot)
            .or_insert_with(|| (task.player, setting.sample(rng)));
        if !players.validates_connection(*connection) {
            (*connection, *seconds) = (task.player, setting.sample(rng));
        }
        *seconds
    }

    pub fn begin_plant(&mut self, round: RoundGeneration, slot: i32, task: Option<PlayerTask>) -> Result<(), String> {
        self.abort_plant(slot)?;
        // Snapshot once, before any tracked C4 is installed. A takeover with no
        // resolved player or weapon still produces an authoritative plant.
        if self.known_round != Some(round) {
            self.known_round = Some(round);
            self.known_planted.clear();
            self.ambiguous_plant_handles.clear();
        }
        if self.planting.is_empty() && self.pending_plants.is_empty() {
            // A C4 that appears after a lost/expired event cannot belong to
            // a later plant that has not started yet.
            self.known_planted.extend(live_planted_handles());
        }
        let task = task.filter(|task| task.round == round);
        let weapon = task
            .map(|_| s2sdk::GetClientActiveWeapon(slot))
            .filter(|&handle| s2sdk::IsValidEntHandle(handle) && s2sdk::GetEntityClassname(handle).as_str() == "weapon_c4");
        self.planting.insert(
            slot,
            Planting {
                task,
                weapon,
                arming_tick: weapon.map(|_| s2sdk::GetGameTickCount()),
                wire_open: true,
                wire: None,
            },
        );
        Ok(())
    }

    pub(crate) fn is_carrier_chicken(&self, handle: i32) -> bool {
        self.planted
            .values()
            .chain(self.completed_display.values())
            .chain(self.retiring_bombs.values())
            .any(|bomb| bomb.chicken == Some(handle))
            || self.retiring.contains(&handle)
            || self.pending_actions.values().any(|action| action.cleanup_chicken() == Some(handle))
    }

    pub(crate) fn take_chicken_model_scale_candidate(&mut self) -> Option<(i32, i32, Option<DrawValue<f32>>)> {
        self.newly_created_chicken_scale.take()
    }

    pub(super) fn is_live_planted(&self, handle: i32) -> bool {
        self.planted.contains_key(&handle)
    }

    pub fn take_native_model_scale_candidate(&mut self) -> Option<i32> {
        self.newly_planted_native_scale.pop_front()
    }

    pub(super) fn take_applied_plant_time(&mut self) -> Option<(i32, f32)> {
        self.applied_plant_time.pop_front()
    }

    pub fn take_native_model_scale_restores(&mut self) -> Vec<i32> {
        self.native_model_scale_restores.drain().collect()
    }

    pub fn abort_plant(&mut self, slot: i32) -> Result<(), String> {
        self.plant_graces.remove(&slot);
        if let Some(weapon) = self.planting.get(&slot).and_then(|plant| plant.weapon) {
            self.restore_properties(|property| property.handle == weapon && property.class == C4)?;
        }
        self.planting.remove(&slot);
        Ok(())
    }

    pub(super) fn planted(&mut self, completion: PlantCompletion, rng: &mut impl Rng) -> Result<(), String> {
        let PlantCompletion {
            slot,
            round,
            task,
            origin,
            event_handle,
            team,
            tick,
            kind,
            chicken_scale,
        } = completion;
        let plant = self.planting.remove(&slot).unwrap_or_default();
        self.plant_graces.remove(&slot);
        // A respawn can change the life, but a replacement connection cannot supply the old plant's side.
        let completed_by = task.filter(|task| task.round == round);
        let same_planter = plant
            .task
            .is_none_or(|start| completed_by.is_some_and(|end| start.player.same_connection(end.player)));
        let planting_side = PlantingSide::from_team(team).filter(|_| same_planter);
        let wire = planting_side.map(|_| plant.wire.unwrap_or_else(|| WireColor::random(rng)));
        self.next_pending_id = self.next_pending_id.checked_add(1).expect("pending plant sequence exhausted");
        let pending_id = self.next_pending_id;
        self.pending_plants.push(PendingPlant {
            pending_id,
            round,
            tick,
            planter: plant.task.or(completed_by),
            planter_slot: slot,
            planter_origin: origin,
            event_handle,
            saw_multiple_handles: false,
            planting_side,
            kind,
            chicken_scale,
            wire,
        });
        if plant.wire_open
            && plant.task == completed_by
            && wire.is_some()
            && let Some(planter) = completed_by
        {
            self.plant_graces.insert(
                slot,
                PlantWireGrace {
                    planter,
                    target: GraceTarget::Pending(pending_id),
                    deadline: s2sdk::GetGameTime() + 5.0,
                    deferred: None,
                },
            );
        }
        if let Some(weapon) = plant.weapon {
            self.restore_properties(|property| property.handle == weapon && property.class == C4)?;
        }
        if planting_side.is_none() {
            return Err(format!(
                "bomb_planted completion has unknown planting side: team={team} same_planter={same_planter}"
            ));
        }
        Ok(())
    }

    pub fn begin_defuse(&mut self, task: PlayerTask, kit: bool, origin: Option<Vec3>) {
        if self.planted.values().any(|bomb| bomb.round == task.round) || self.pending_plants.iter().any(|bomb| bomb.round == task.round) {
            self.defuse_candidates.retain(|candidate| candidate.task.player.slot != task.player.slot);
            self.defuse_candidates.push(DefuseCandidate {
                task,
                kit,
                tick: s2sdk::GetGameTickCount(),
                origin,
            });
        }
    }

    pub fn take_defuse_presentations(&mut self) -> Vec<(PlayerTask, i32, bool)> {
        self.defusing
            .iter_mut()
            .filter_map(|(&handle, defuse)| std::mem::take(&mut defuse.present_pending).then_some((defuse.task?, handle, defuse.kit)))
            .collect()
    }

    pub fn abort_defuse_for_slot(&mut self, slot: i32) -> Result<(), Fault> {
        self.defuse_candidates.retain(|candidate| candidate.task.player.slot != slot);
        let handle = self
            .defusing
            .iter()
            .find_map(|(&handle, defuse)| defuse.task.is_some_and(|task| task.player.slot == slot).then_some(handle))
            .or_else(|| {
                let mut unsettled = self.defusing.iter().filter(|(_, defuse)| defuse.task.is_none()).peekable();
                unsettled.peek()?;
                let pawn = LivePlayer::resolve_present(slot)?.pawn_handle;
                unsettled.find_map(|(&handle, defuse)| (defuse.pawn == pawn).then_some(handle))
            });
        if let Some(handle) = handle {
            self.abort_defuse_for_bomb(handle)?;
        }
        Ok(())
    }

    pub fn abort_defuse_for_bomb(&mut self, handle: i32) -> Result<(), Fault> {
        if let Some(defuse) = self.defusing.get_mut(&handle) {
            let pawn = defuse.pawn;
            defuse.quick = false;
            defuse.present_pending = false;
            self.restore_properties(|property| is_defuse_property(property, handle, pawn))
                .map_err(|error| Fault::operation("bomb_tracking.defuse_restore", error).context(format!("bomb={handle} pawn={pawn}")))?;
            self.defusing.remove(&handle);
        }
        Ok(())
    }

    pub(super) fn update(
        &mut self,
        settings: Option<&BombSettingsV2>,
        bounce_available: bool,
        round: RoundGeneration,
        players: &PlayerTracker,
        rng: &mut impl Rng,
    ) -> BombUpdate {
        let mut update = BombUpdate::default();
        let retain_bomb =
            |handle: &i32| self.planted.contains_key(handle) || self.completed_display.contains_key(handle) || s2sdk::IsValidEntHandle(*handle);
        self.exploded.retain(retain_bomb);
        self.suppressed_explosions.retain(retain_bomb);
        self.retire_finished_entities();
        update
            .faults
            .extend(self.release_chicken_use_blocks(|handle| !s2sdk::IsValidEntHandle(handle)).err());
        self.release_terminal_fuses();
        self.queue_retiring_bombs();

        if self.display_generation == Some(round) {
            self.update_bomb_models(round, players);
            return update;
        }

        let tick = s2sdk::GetGameTickCount();
        let now = s2sdk::GetGameTime();
        if let Some(settings) = settings {
            update.faults.extend(self.update_arming(settings, tick, now, round, players, rng));
        } else {
            for plant in self.planting.values_mut() {
                plant.arming_tick = None;
            }
        }

        self.install_planted_bombs(settings, round, tick, now, &mut update.faults);
        let finished: Vec<_> = self
            .planted
            .values()
            .filter(|bomb| {
                bomb.round != round
                    || !s2sdk::IsValidEntHandle(bomb.handle)
                    || integer(bomb.handle, PLANTED, "m_bBombTicking") == 0
                    || integer(bomb.handle, PLANTED, "m_bBombDefused") != 0
            })
            .map(|bomb| bomb.handle)
            .collect();
        for handle in finished {
            let bomb = self.planted[&handle].clone();
            let defused = s2sdk::IsValidEntHandle(handle) && integer(handle, PLANTED, "m_bBombDefused") != 0;
            let display = bomb.round == round && should_keep_special_display(bomb.kind, defused);
            update.retired.push(handle);
            update.faults.extend(self.finish_planted_bomb(handle, defused, display).err());
        }
        self.update_defuse(settings, tick, now, round, players, &mut update);
        if settings.is_some() {
            self.update_bomb_models(round, players);
        }
        let configured_bounce = settings.map(|settings| match settings.bounce {
            funrounds_core::v2::BoolOrStruct::Unset | funrounds_core::v2::BoolOrStruct::Value(_) => true,
            funrounds_core::v2::BoolOrStruct::Clear => false,
        });
        if should_bounce_dropped_c4(configured_bounce, bounce_available) {
            let default = BombBounceSettings::default();
            let bounce = match settings.map(|settings| &settings.bounce) {
                Some(funrounds_core::v2::BoolOrStruct::Value(bounce)) => bounce,
                _ => &default,
            };
            self.update_bounce(now, bounce, rng);
        } else {
            self.bouncing.clear();
        }
        update
    }

    fn update_arming(
        &mut self,
        settings: &BombSettingsV2,
        tick: i32,
        now: f32,
        round: RoundGeneration,
        players: &PlayerTracker,
        rng: &mut impl Rng,
    ) -> Vec<Fault> {
        let mut faults = Vec::new();
        let ready: Vec<_> = self
            .planting
            .values_mut()
            .filter_map(|plant| {
                if tick <= plant.arming_tick? {
                    return None;
                }
                plant.arming_tick = None;
                Some((plant.task?, plant.weapon?))
            })
            .collect();
        for (task, weapon) in ready {
            let slot = task.player.slot;
            if valid_player(task, round, players)
                && s2sdk::IsValidEntHandle(weapon)
                && s2sdk::GetClientActiveWeapon(slot) == weapon
                && integer(weapon, C4, "m_bStartedArming") != 0
            {
                let duration = self.plant_duration(&settings.plant_time, task, players, rng);
                match self.write_property(weapon, C4, "m_fArmedTime", PropertyValue::Float(now + duration)) {
                    Ok(()) => self.applied_plant_time.push_back((slot, duration)),
                    Err(fault) => faults.push(fault),
                }
            }
        }
        faults
    }

    fn install_planted_bombs(&mut self, settings: Option<&BombSettingsV2>, round: RoundGeneration, tick: i32, now: f32, faults: &mut Vec<Fault>) {
        if self.pending_plants.is_empty() {
            return;
        }
        let eligible: Vec<_> = self
            .pending_plants
            .iter()
            .filter(|&pending| pending.round == round && tick >= pending.tick && tick <= pending.last_tick())
            .cloned()
            .collect();
        let mut heuristic = Vec::new();
        for pending in eligible {
            if let Some(handle) = pending.event_handle {
                if !self.known_planted.contains(&handle)
                    && !self.planted.contains_key(&handle)
                    && s2sdk::IsValidEntHandle(handle)
                    && s2sdk::GetEntityClassname(handle).as_str() == "planted_c4"
                {
                    self.install_correlated_bomb(pending, handle, settings, now, faults);
                }
            } else {
                heuristic.push(pending);
            }
        }

        let deadline = heuristic.iter().any(|pending| tick == pending.last_tick());
        // At an older request's deadline a current-tick completion can own
        // an already-visible entity. Include it before expiring the older request.
        if self.known_round == Some(round) && (deadline || (!heuristic.is_empty() && heuristic.iter().all(|pending| tick > pending.tick))) {
            let handles: Vec<_> = live_planted_handles()
                .into_iter()
                .filter(|handle| !self.known_planted.contains(handle) && !self.ambiguous_plant_handles.contains(handle))
                .collect();
            if let [only] = heuristic.as_slice()
                && handles.len() > 1
                && let Some(pending) = self.pending_plants.iter_mut().find(|pending| pending.pending_id == only.pending_id)
            {
                pending.saw_multiple_handles = true;
            }
            if deadline || handles.len() >= heuristic.len() {
                let pairs = correlate_installations(&heuristic, &handles, s2sdk::GetEntityAbsOrigin);
                if heuristic
                    .iter()
                    .any(|pending| tick == pending.last_tick() && !pairs.iter().any(|(matched, _)| matched.pending_id == pending.pending_id))
                {
                    // Expiry is not new identity evidence. A competing request
                    // may not claim a survivor of this unresolved batch next tick.
                    self.ambiguous_plant_handles
                        .extend(handles.into_iter().filter(|handle| !pairs.iter().any(|(_, matched)| matched == handle)));
                }
                for (pending, handle) in pairs {
                    self.install_correlated_bomb(pending, handle, settings, now, faults);
                }
            }
        }
        let expired: Vec<_> = self
            .pending_plants
            .extract_if(.., |pending| pending.round != round || tick >= pending.last_tick())
            .collect();
        for pending in expired {
            self.close_grace(GraceTarget::Pending(pending.pending_id));
            if pending.round == round {
                faults.push(Fault::operation(
                    "bomb_tracking.installation",
                    format!(
                        "no matching planted C4: completion_tick={} last_tick={} planter={:?}",
                        pending.tick,
                        pending.last_tick(),
                        pending.planter
                    ),
                ));
            }
        }
    }

    fn install_correlated_bomb(&mut self, pending: PendingPlant, handle: i32, settings: Option<&BombSettingsV2>, now: f32, faults: &mut Vec<Fault>) {
        self.known_planted.insert(handle);
        self.pending_plants.retain(|plant| plant.pending_id != pending.pending_id);
        for grace in self
            .plant_graces
            .values_mut()
            .filter(|grace| grace.target == GraceTarget::Pending(pending.pending_id))
        {
            grace.target = GraceTarget::Planted(handle);
        }
        faults.extend(self.install_bomb(pending, handle, settings, now).err());
    }

    fn install_bomb(&mut self, pending: PendingPlant, handle: i32, settings: Option<&BombSettingsV2>, now: f32) -> Result<(), Fault> {
        self.planted.insert(
            handle,
            Planted {
                handle,
                round: pending.round,
                planted_tick: pending.tick,
                kind: pending.kind,
                mobile_blast: settings.map(|settings| settings.mobile_blast),
                chicken_scale: pending.chicken_scale,
                planter: pending.planter,
                planter_slot: pending.planter_slot,
                planting_side: pending.planting_side,
                chicken: None,
                proxy: None,
                placement: None,
                spawn_pending: false,
                placement_pending: false,
                cleanup: CleanupState::Ready,
                quick_bomb: pending.wire.map(|wire| QuickBomb {
                    wire,
                    cut_consumed: false,
                    no_kit_chance: settings.map_or(0.5, |settings| settings.quick_defuse_no_kit_chance),
                }),
                instant_carrier_drop: false,
                applied_fuse: None,
            },
        );
        if pending.planting_side.is_none() {
            return Ok(());
        }
        self.newly_planted_native_scale.extend(native_model_scale_candidate(pending.kind, handle));
        if let Some(timing) = plant_timing(settings, now) {
            self.write_property(handle, PLANTED, "m_flTimerLength", PropertyValue::Float(timing.timer_length))?;
            self.write_property(handle, PLANTED, "m_flC4Blow", PropertyValue::Float(timing.blow_time))?;
            self.planted.get_mut(&handle).expect("installed bomb").applied_fuse = Some(AppliedFuse { held_after_round: false });
            if pending.kind == BombKind::Carry {
                // The native weapon supplies view/world models; keep the ticking C4 for effects and rules only.
                self.write_property(
                    handle,
                    "CBaseEntity",
                    "m_fEffects",
                    PropertyValue::Integer(integer(handle, "CBaseEntity", "m_fEffects") | 32),
                )?;
            }
            crate::logging::emit!(Info, "c4", "planted bomb={handle} kind={:?} deadline={}", pending.kind, timing.blow_time);
        }
        Ok(())
    }

    fn update_defuse(
        &mut self,
        settings: Option<&BombSettingsV2>,
        tick: i32,
        now: f32,
        round: RoundGeneration,
        players: &PlayerTracker,
        update: &mut BombUpdate,
    ) {
        if self.defuse_candidates.is_empty() {
            return;
        }
        let handles: Vec<_> = self.planted.keys().copied().collect();
        for handle in handles {
            let Some(pawn) = defusing_pawn(handle) else { continue };
            self.close_grace(GraceTarget::Planted(handle));
            let Some(index) = self.defuse_candidates.iter().position(|candidate| {
                tick > candidate.tick
                    && tick <= candidate.tick.saturating_add(DEFUSE_SETTLE_TICKS)
                    && candidate.tick >= self.planted[&handle].planted_tick
                    && candidate.task.player.pawn_handle as i32 == pawn
                    && valid_player(candidate.task, round, players)
            }) else {
                continue;
            };
            let candidate = self.defuse_candidates.remove(index);
            update
                .faults
                .extend(self.confirm_defuse(handle, candidate, settings, now, &mut update.replaced_defuses).err());
        }

        // Untracked C4s can still receive native defuse events; they do not keep a
        // held click waiting once the engine identifies the candidate's target.
        if !self.defuse_candidates.is_empty() && self.plant_graces.values().any(|grace| grace.deferred.is_some()) {
            for handle in live_planted_handles().into_iter().filter(|handle| !self.planted.contains_key(handle)) {
                if let Some(pawn) = defusing_pawn(handle) {
                    self.defuse_candidates
                        .retain(|candidate| tick <= candidate.tick || candidate.task.player.pawn_handle as i32 != pawn);
                }
            }
        }
        let unresolved_expired: Vec<_> = self
            .defuse_candidates
            .extract_if(.., |candidate| {
                candidate.task.round == round && tick > candidate.tick.saturating_add(DEFUSE_SETTLE_TICKS)
            })
            .collect();
        self.defuse_candidates
            .retain(|candidate| candidate.task.round == round && players.identity(candidate.task.player.slot) == Some(candidate.task.player));
        let discarded: Vec<_> = self
            .plant_graces
            .iter()
            .filter_map(|(&slot, grace)| {
                (grace.deferred.is_some()
                    && unresolved_expired
                        .iter()
                        .any(|candidate| self.candidate_may_target(candidate, grace.target)))
                .then_some(slot)
            })
            .collect();
        for slot in discarded {
            self.plant_graces.remove(&slot);
            self.closed_plant_slots.push(slot);
        }
    }

    fn confirm_defuse(
        &mut self,
        handle: i32,
        candidate: DefuseCandidate,
        settings: Option<&BombSettingsV2>,
        now: f32,
        replaced: &mut Vec<i32>,
    ) -> Result<(), Fault> {
        let DefuseCandidate { task, kit, .. } = candidate;
        let pawn = task.player.pawn_handle as i32;
        // A begin event alone cannot evict an owner; the engine has now bound this pawn to this handle.
        if let Some(previous) = self.defusing.iter().find_map(|(&other, action)| {
            (other != handle && (action.pawn == pawn || action.task.is_some_and(|previous| previous.player.slot == task.player.slot)))
                .then_some(other)
        }) {
            replaced.push(previous);
            self.abort_defuse_for_bomb(previous)?;
        }
        if self.defusing.contains_key(&handle) {
            replaced.push(handle);
        }
        self.abort_defuse_for_bomb(handle)?;
        let bomb = self.planted[&handle].clone();
        if bomb.planting_side.is_none() {
            return Ok(());
        }
        let duration = if bomb.instant_carrier_drop {
            Some(0.0)
        } else {
            defuse_duration(settings, kit)
        };
        self.defusing.insert(
            handle,
            DefuseAction {
                pawn,
                task: Some(task),
                kit,
                quick: false,
                present_pending: false,
            },
        );
        if let Some(duration) = duration {
            self.write_defuse_timing(handle, pawn, duration, now)?;
        }
        if duration.is_none_or(|duration| duration > 0.0) && bomb.quick_bomb.is_some_and(|quick| !quick.cut_consumed) {
            let action = self.defusing.get_mut(&handle).expect("confirmed defuse");
            action.quick = true;
            action.present_pending = true;
        }
        Ok(())
    }

    fn write_defuse_timing(&mut self, handle: i32, pawn: i32, duration: f32, now: f32) -> Result<(), Fault> {
        self.write_property(handle, PLANTED, "m_flDefuseLength", PropertyValue::Float(duration))?;
        self.write_property(handle, PLANTED, "m_flDefuseCountDown", PropertyValue::Float(now + duration))?;
        let seconds = duration.ceil().clamp(0.0, i32::MAX as f32) as i64;
        self.write_property(pawn, "CCSPlayerPawn", "m_iProgressBarDuration", PropertyValue::Integer(seconds))?;
        self.write_property(pawn, "CCSPlayerPawn", "m_flProgressBarStartTime", PropertyValue::Float(now))?;
        Ok(())
    }

    fn update_bomb_models(&mut self, round: RoundGeneration, players: &PlayerTracker) {
        let models: Vec<_> = self
            .planted
            .values()
            .chain(self.completed_display.values())
            .filter(|bomb| bomb.planting_side.is_some() && (bomb.round == round || self.display_generation == Some(round)))
            .cloned()
            .collect();
        for bomb in models {
            match bomb.kind {
                BombKind::Chicken if bomb.chicken.is_none() && !bomb.spawn_pending && s2sdk::IsValidEntHandle(bomb.handle) => {
                    self.queue(ActionKind::SpawnChicken { round, bomb: bomb.handle });
                    self.tracked_planted_mut(round, bomb.handle).expect("tracked chicken bomb").spawn_pending = true;
                }
                BombKind::Carry => self.update_carry_placement(bomb, round, players),
                _ => {}
            }
        }
    }

    fn update_carry_placement(&mut self, bomb: Planted, round: RoundGeneration, players: &PlayerTracker) {
        if !s2sdk::IsValidEntHandle(bomb.handle) {
            return;
        }
        if !bomb.spawn_pending && bomb.proxy.is_none() {
            let carrier = bomb.planter.filter(|task| valid_player(*task, round, players)).or_else(|| {
                (0..s2sdk::GetMaxClients()).find_map(|slot| {
                    let player = LivePlayer::resolve(slot)?;
                    let identity = players.identity(slot)?;
                    let task = PlayerTask { player: identity, round };
                    players.validates(task, round, player.pawn_handle as u32).then_some(task)
                })
            });
            if let Some(carrier) = carrier {
                self.queue(ActionKind::SpawnProxy {
                    round,
                    bomb: bomb.handle,
                    carrier,
                });
                self.tracked_planted_mut(round, bomb.handle).expect("tracked carry bomb").spawn_pending = true;
            }
        }
        if let Some(proxy) = bomb.proxy
            && !bomb.placement_pending
            && s2sdk::IsValidEntHandle(proxy)
        {
            let owner = s2sdk::GetEntityOwner(proxy);
            let live = (0..s2sdk::GetMaxClients())
                .filter_map(LivePlayer::resolve)
                .find(|player| player.pawn_handle == owner);
            let present = if live.is_none() && s2sdk::IsValidEntHandle(owner) {
                (0..s2sdk::GetMaxClients())
                    .filter_map(LivePlayer::resolve_present)
                    .find(|player| player.pawn_handle == owner)
            } else {
                None
            };
            let previous_owner = live.or(present).or_else(|| {
                bomb.placement
                    .and_then(|placement| placement.player.filter(|player| player.pawn_handle == owner))
            });
            let target = if let Some(player) = live {
                let pose = if s2sdk::GetClientActiveWeapon(player.slot) == proxy {
                    CarryPose::Hand
                } else {
                    CarryPose::Back
                };
                CarryPlacement { player: Some(player), pose }
            } else {
                CarryPlacement {
                    player: None,
                    pose: CarryPose::World,
                }
            };
            self.queue(ActionKind::PlaceCarry {
                round,
                bomb: bomb.handle,
                proxy,
                target,
                previous_owner,
            });
            self.tracked_planted_mut(round, bomb.handle)
                .expect("tracked carry bomb")
                .placement_pending = true;
        }
    }

    fn update_bounce(&mut self, now: f32, settings: &BombBounceSettings, rng: &mut impl Rng) {
        let dropped = entity_handles("weapon_c4")
            .into_iter()
            .filter(|handle| {
                if !s2sdk::IsValidEntHandle(*handle) {
                    return false;
                }
                dropped_native_c4(
                    s2sdk::GetEntityClassname(*handle).as_str(),
                    true,
                    s2sdk::IsValidEntHandle(s2sdk::GetEntityOwner(*handle)),
                    self.is_tracked_carry_proxy(*handle),
                )
            })
            .collect::<HashSet<_>>();
        self.bouncing.retain(|handle, _| dropped.contains(handle));
        for handle in dropped {
            let due = self.bouncing.entry(handle).or_insert(now);
            if now >= *due && s2sdk::IsValidEntHandle(handle) && !s2sdk::IsValidEntHandle(s2sdk::GetEntityOwner(handle)) {
                let horizontal = settings.horizontal_speed;
                let [minimum, maximum] = settings.vertical_speed;
                let velocity = Vec3 {
                    x: rng.random_range(-horizontal..=horizontal),
                    y: rng.random_range(-horizontal..=horizontal),
                    z: rng.random_range(minimum..=maximum),
                };
                s2sdk::SetEntityAbsVelocity(handle, &velocity);
                *due = now + settings.interval_seconds;
            }
        }
    }

    fn is_tracked_carry_proxy(&self, handle: i32) -> bool {
        self.planted
            .values()
            .chain(self.completed_display.values())
            .chain(self.retiring_bombs.values())
            .any(|bomb| bomb.proxy == Some(handle))
            || self.retiring.contains(&handle)
            || self.pending_actions.values().any(|action| match action.kind {
                ActionKind::PlaceCarry { proxy, .. } => proxy == handle,
                ActionKind::Cleanup { proxy: Some(proxy), .. } => proxy == handle,
                ActionKind::RemoveEntity { handle: removing } => removing == handle,
                _ => false,
            })
    }

    fn write_property(&mut self, handle: i32, class: &'static str, field: &'static str, value: PropertyValue) -> Result<(), Fault> {
        let owned = self
            .properties
            .iter_mut()
            .find(|property| property.handle == handle && property.class == class && property.field == field);
        let previous = owned
            .as_ref()
            .map_or_else(|| value.read(handle, class, field), |property| property.previous);
        value.write(handle, class, field).map_err(|error| {
            let mechanism = if field == "m_fEffects" {
                if self.completed_display.contains_key(&handle) {
                    Mechanism::ChickenBomb
                } else {
                    Mechanism::CarryBomb
                }
            } else {
                Mechanism::BombTiming
            };
            Fault::operation("bomb_tracking.property", error).context(format!("mechanism={mechanism:?} handle={handle} property={class}.{field}"))
        })?;
        if let Some(property) = owned {
            property.written = value;
        } else {
            self.properties.push(OwnedProperty {
                handle,
                class,
                field,
                previous,
                written: value,
            });
        }
        Ok(())
    }

    fn restore_properties(&mut self, should_restore: impl Fn(&OwnedProperty) -> bool) -> Result<(), String> {
        let mut failures = Vec::new();
        for index in (0..self.properties.len()).rev() {
            if should_restore(&self.properties[index]) {
                match self.properties[index].restore() {
                    Ok(()) => {
                        self.properties.remove(index);
                    }
                    Err(error) => failures.push(error),
                }
            }
        }
        if failures.is_empty() { Ok(()) } else { Err(failures.join("; ")) }
    }

    fn release_completed_defuse(&mut self, handle: i32) {
        let pawn = self.defusing.remove(&handle).map(|defuse| defuse.pawn);
        // Native completion consumes these snapshots; replaying them revives the HUD and hidden Carry model.
        self.properties.retain(|property| !is_consumed_defuse_property(property, handle, pawn));
    }

    fn finish_planted_bomb(&mut self, handle: i32, defused: bool, display: bool) -> Result<(), Fault> {
        let restore = if defused {
            self.release_completed_defuse(handle);
            Ok(())
        } else {
            self.abort_defuse_for_bomb(handle)
        };
        self.close_grace(GraceTarget::Planted(handle));
        let mut bomb = self.planted.remove(&handle).expect("finishing tracked bomb");
        bomb.quick_bomb = None;
        bomb.applied_fuse = None;
        // A terminal bomb's native timers have been consumed. Preserve the display
        // lease for a Carry model, but never restore the old deadline.
        self.properties
            .retain(|property| property.handle != handle || !is_fuse_property(property));
        let visibility = if display {
            self.completed_display.insert(handle, bomb.clone());
            if defused && bomb.kind == BombKind::Chicken && bomb.chicken.is_some() {
                self.write_property(
                    handle,
                    "CBaseEntity",
                    "m_fEffects",
                    PropertyValue::Integer(integer(handle, "CBaseEntity", "m_fEffects") | 32),
                )
            } else {
                Ok(())
            }
        } else {
            self.retire_bomb(bomb);
            self.restore_properties(|property| property.handle == handle)
                .map_err(|error| Fault::operation("bomb_tracking.cleanup", error).context(format!("bomb={handle}")))
        };
        restore.and(visibility)
    }

    fn retire_completed_display(&mut self, valid: impl Fn(i32) -> bool) {
        let handles: Vec<_> = self.completed_display.keys().copied().collect();
        for handle in handles {
            let bomb = self.completed_display[&handle].clone();
            // Query before moving ownership so a failed engine call leaves the display recoverable.
            let chicken = bomb.chicken.filter(|&chicken| valid(chicken));
            let proxy = bomb.proxy.filter(|&proxy| valid(proxy));
            self.completed_display.remove(&handle);
            if chicken.is_some() || proxy.is_some() || bomb.spawn_pending || bomb.applied_fuse.is_some() {
                self.retire_bomb(Planted { chicken, proxy, ..bomb });
            }
        }
    }

    fn retire_finished_entities(&mut self) {
        self.retiring.retain(|handle| s2sdk::IsValidEntHandle(*handle));
        self.retiring_pending.retain(|handle| self.retiring.contains(handle));
        self.prestart_retiring.retain(|handle| self.retiring.contains(handle));
        let handles = self.retiring.iter().copied().collect::<Vec<_>>();
        for handle in handles {
            self.queue_remove(handle);
        }
    }

    pub fn acknowledge_shutdown_removals(&mut self) -> Result<(), Fault> {
        self.retain_unacknowledged_removals(crate::game::engine_removal_acknowledged);
        self.release_chicken_use_blocks(crate::game::engine_removal_acknowledged)
    }

    fn release_chicken_use_blocks(&mut self, mut retired: impl FnMut(i32) -> bool) -> Result<(), Fault> {
        let mut failed = None;
        self.chicken_use_blocks.retain(|&handle, retiring| {
            *retiring |= retired(handle);
            if !*retiring {
                return true;
            }
            if unsafe { native::__imomoe_native_base_SetChickenUseBlocked.is_some_and(|set| set(handle, false)) } {
                return false;
            }
            failed = Some(handle);
            true
        });
        failed.map_or(Ok(()), |handle| {
            Err(Fault::global(format!("chicken={handle}: native use-block release is unconfirmed")))
        })
    }

    fn retain_unacknowledged_removals(&mut self, mut acknowledged: impl FnMut(i32) -> bool) {
        self.retiring.retain(|handle| !acknowledged(*handle));
        self.retiring_pending.retain(|handle| self.retiring.contains(handle));
        self.prestart_retiring.retain(|handle| self.retiring.contains(handle));
    }

    fn queue_remove(&mut self, handle: i32) {
        if !s2sdk::IsValidEntHandle(handle) {
            self.retiring.remove(&handle);
            self.retiring_pending.remove(&handle);
        } else if self.retiring_pending.insert(handle) {
            self.queue(ActionKind::RemoveEntity { handle });
        }
    }

    fn queue(&mut self, kind: ActionKind) -> u64 {
        self.next_action = self.next_action.checked_add(1).expect("bomb action sequence exhausted");
        let action = Action {
            id: self.next_action,
            map_epoch: self.map_epoch,
            kind,
        };
        self.pending_actions.insert(action.id, action);
        self.queued.push(action);
        action.id
    }

    fn retire_bomb(&mut self, bomb: Planted) {
        let handle = bomb.handle;
        self.queue_native_model_scale_restore(bomb.clone());
        self.retiring_bombs.insert(handle, bomb);
        self.queue_bomb_cleanup(handle);
    }

    fn queue_retiring_bombs(&mut self) {
        let handles: Vec<_> = self.retiring_bombs.keys().copied().collect();
        for handle in handles {
            self.queue_bomb_cleanup(handle);
        }
    }

    fn queue_bomb_cleanup(&mut self, handle: i32) {
        let bomb = self.retiring_bombs.get_mut(&handle).expect("retiring bomb");
        if bomb.cleanup != CleanupState::Ready || bomb.spawn_pending {
            return;
        }
        bomb.cleanup = CleanupState::Queued;
        let action = ActionKind::Cleanup {
            round: bomb.round,
            bomb: handle,
            chicken: bomb.chicken,
            proxy: bomb.proxy,
        };
        self.queue(action);
    }

    pub fn take_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.queued)
    }

    pub fn action_valid(&self, action: Action, round: RoundGeneration, players: &PlayerTracker) -> bool {
        if action.map_epoch != self.map_epoch || self.pending_actions.get(&action.id) != Some(&action) {
            return false;
        }
        match action.kind {
            ActionKind::SpawnChicken { round: action_round, bomb } => self.tracked_planted(action_round, bomb).is_some_and(|planted| {
                action_round == round && planted.kind == BombKind::Chicken && planted.chicken.is_none() && planted.spawn_pending
            }),
            ActionKind::SpawnProxy {
                round: action_round,
                bomb,
                carrier,
            } => self.tracked_planted(action_round, bomb).is_some_and(|planted| {
                action_round == round
                    && planted.kind == BombKind::Carry
                    && planted.proxy.is_none()
                    && planted.spawn_pending
                    && valid_player(carrier, action_round, players)
            }),
            ActionKind::PlaceCarry {
                round: action_round,
                bomb,
                proxy,
                ..
            } => self.tracked_planted(action_round, bomb).is_some_and(|planted| {
                action_round == round && planted.kind == BombKind::Carry && planted.proxy == Some(proxy) && planted.placement_pending
            }),
            ActionKind::Cleanup { bomb, .. } => !self.completed_display.contains_key(&bomb),
            ActionKind::RemoveEntity { handle } => self.retiring.contains(&handle) && self.retiring_pending.contains(&handle),
        }
    }

    fn tracked_planted(&self, round: RoundGeneration, handle: i32) -> Option<&Planted> {
        self.planted.get(&handle).filter(|bomb| bomb.round == round).or_else(|| {
            self.completed_display
                .get(&handle)
                .filter(|bomb| bomb.round == round || self.display_generation == Some(round))
        })
    }

    fn tracked_planted_mut(&mut self, round: RoundGeneration, handle: i32) -> Option<&mut Planted> {
        self.planted.get_mut(&handle).filter(|bomb| bomb.round == round).or_else(|| {
            self.completed_display
                .get_mut(&handle)
                .filter(|bomb| bomb.round == round || self.display_generation == Some(round))
        })
    }

    fn action_bomb_mut(&mut self, round: RoundGeneration, handle: i32) -> Option<&mut Planted> {
        if self.retiring_bombs.contains_key(&handle) {
            // A display action can complete after prestart moved its bomb to retirement.
            self.retiring_bombs.get_mut(&handle)
        } else {
            self.tracked_planted_mut(round, handle)
        }
    }

    pub fn action_cancelled(&mut self, action: Action) {
        if action.map_epoch != self.map_epoch || self.pending_actions.get(&action.id) != Some(&action) {
            return;
        }
        self.pending_actions.remove(&action.id);
        self.release_action(action.kind);
    }

    fn release_action(&mut self, kind: ActionKind) {
        match kind {
            ActionKind::SpawnChicken { round, bomb } | ActionKind::SpawnProxy { round, bomb, .. } => {
                if let Some(planted) = self.action_bomb_mut(round, bomb) {
                    planted.spawn_pending = false;
                }
            }
            ActionKind::PlaceCarry { round, bomb, .. } => {
                if let Some(planted) = self.action_bomb_mut(round, bomb) {
                    planted.placement_pending = false;
                }
            }
            ActionKind::Cleanup { round, bomb, .. } => {
                if let Some(planted) = self.action_bomb_mut(round, bomb) {
                    planted.cleanup = CleanupState::Ready;
                }
            }
            ActionKind::RemoveEntity { handle } => {
                self.retiring_pending.remove(&handle);
            }
        }
    }

    pub fn action_finished(&mut self, action: Action, result: Result<ActionResult, Fault>, accept_business: bool) -> Result<(), Fault> {
        if action.map_epoch != self.map_epoch || self.pending_actions.get(&action.id) != Some(&action) {
            return Ok(());
        }
        self.pending_actions.remove(&action.id);
        let (result, creation_error) = match result {
            Ok(ActionResult::CreationFailed {
                created: Some(handle),
                error,
            }) => {
                let result = match action.kind {
                    ActionKind::SpawnChicken { .. } => ActionResult::Chicken(handle),
                    ActionKind::SpawnProxy { .. } => ActionResult::Proxy(handle),
                    _ => {
                        self.release_action(action.kind);
                        self.retiring.insert(handle);
                        let context = format!("bomb action {:?} reported partial creation handle={handle}", action.kind);
                        return Err(if error.scope == crate::fault::Scope::Global {
                            error.context(context)
                        } else {
                            Fault::round(error.to_string()).context(context)
                        });
                    }
                };
                (Ok(result), Some(error))
            }
            Ok(ActionResult::CreationFailed { created: None, error }) => (Err(error), None),
            result => (result, None),
        };
        let completed = match (action.kind, result) {
            (ActionKind::SpawnChicken { round, bomb }, Ok(ActionResult::Chicken(chicken))) => {
                // A partial creation may have installed the block before attachment failed.
                let set = unsafe { native::__imomoe_native_base_SetChickenUseBlocked };
                if set.is_some() {
                    self.chicken_use_blocks.insert(chicken, false);
                }
                let retiring = self.retiring_bombs.contains_key(&bomb);
                let display = self.completed_display.contains_key(&bomb);
                if let Some(planted) = self.action_bomb_mut(round, bomb).filter(|planted| planted.kind == BombKind::Chicken) {
                    planted.chicken = Some(chicken);
                    planted.spawn_pending = false;
                    let scale = planted.chicken_scale.clone();
                    if accept_business && !retiring && creation_error.is_none() {
                        self.newly_created_chicken_scale = Some((bomb, chicken, scale));
                    }
                    if retiring || (!accept_business && !display) || creation_error.is_some() {
                        self.include_in_queued_cleanup(round, bomb, Some(chicken), None);
                    }
                    Ok(())
                } else {
                    self.queue(ActionKind::Cleanup {
                        round,
                        bomb,
                        chicken: Some(chicken),
                        proxy: None,
                    });
                    Ok(())
                }
            }
            (ActionKind::SpawnProxy { round, bomb, .. }, Ok(ActionResult::Proxy(proxy))) => {
                let retiring = self.retiring_bombs.contains_key(&bomb);
                let display = self.completed_display.contains_key(&bomb);
                if let Some(planted) = self.action_bomb_mut(round, bomb).filter(|planted| planted.kind == BombKind::Carry) {
                    planted.proxy = Some(proxy);
                    planted.placement = Some(CarryPlacement {
                        player: None,
                        pose: CarryPose::World,
                    });
                    planted.spawn_pending = false;
                    if retiring || (!accept_business && !display) || creation_error.is_some() {
                        self.include_in_queued_cleanup(round, bomb, None, Some(proxy));
                    }
                    Ok(())
                } else {
                    self.queue(ActionKind::Cleanup {
                        round,
                        bomb,
                        chicken: None,
                        proxy: Some(proxy),
                    });
                    Ok(())
                }
            }
            (ActionKind::PlaceCarry { round, bomb, proxy, .. }, Ok(ActionResult::Placed(placement))) => {
                if let Some(planted) = self.tracked_planted_mut(round, bomb).filter(|planted| planted.proxy == Some(proxy)) {
                    planted.placement = Some(placement);
                    planted.placement_pending = false;
                }
                Ok(())
            }
            (ActionKind::Cleanup { round, bomb, chicken, proxy }, Ok(ActionResult::Cleaned(retiring))) => {
                if self.prestart_cleanup {
                    self.prestart_retiring.extend(retiring.iter().copied());
                }
                self.retiring.extend(retiring);
                if let Some(planted) = self.action_bomb_mut(round, bomb) {
                    if planted.chicken == chicken {
                        planted.chicken = None;
                    }
                    if planted.proxy == proxy {
                        planted.proxy = None;
                    }
                    planted.cleanup = CleanupState::Ready;
                }
                if let Some(retiring) = self.retiring_bombs.get_mut(&bomb) {
                    if retiring.chicken.is_none() && retiring.proxy.is_none() && !retiring.spawn_pending {
                        retiring.cleanup = CleanupState::Finished;
                        if retiring.applied_fuse.is_none() {
                            self.retiring_bombs.remove(&bomb);
                        }
                    } else {
                        retiring.cleanup = CleanupState::Ready;
                    }
                }
                Ok(())
            }
            (ActionKind::SpawnChicken { round, bomb } | ActionKind::SpawnProxy { round, bomb, .. }, Err(error)) => {
                if let Some(planted) = self.action_bomb_mut(round, bomb) {
                    planted.spawn_pending = false;
                }
                Err(error)
            }
            (ActionKind::PlaceCarry { round, bomb, .. }, Err(error)) => {
                if let Some(planted) = self.action_bomb_mut(round, bomb) {
                    planted.placement_pending = false;
                }
                Err(error)
            }
            (ActionKind::Cleanup { .. }, result @ (Ok(ActionResult::ScaleRestorePending) | Err(_))) => {
                self.prestart_retiring.clear();
                self.queue(action.kind);
                result.map(|_| ())
            }
            (ActionKind::RemoveEntity { handle }, Ok(ActionResult::Removed(removed))) if handle == removed => {
                self.retiring_pending.remove(&handle);
                if !s2sdk::IsValidEntHandle(handle) {
                    self.retiring.remove(&handle);
                    self.prestart_retiring.remove(&handle);
                } else if self.prestart_cleanup {
                    self.prestart_retiring.insert(handle);
                }
                Ok(())
            }
            (ActionKind::RemoveEntity { handle }, Err(error)) => {
                self.retiring_pending.remove(&handle);
                self.prestart_retiring.remove(&handle);
                Err(error)
            }
            (kind, result) => {
                self.release_action(kind);
                match result {
                    Ok(ActionResult::Chicken(handle) | ActionResult::Proxy(handle)) => {
                        self.retiring.insert(handle);
                    }
                    Ok(ActionResult::Cleaned(handles)) => self.retiring.extend(handles),
                    _ => {}
                }
                return Err(Fault::round(format!("bomb action {kind:?} returned an unexpected result")));
            }
        };
        let completed = creation_error.map_or(completed, Err);
        if accept_business || matches!(action.kind, ActionKind::Cleanup { .. } | ActionKind::RemoveEntity { .. }) {
            return completed;
        }
        match completed {
            Err(error) if error.scope == crate::fault::Scope::Global => Err(error),
            Err(error) if error.scope == crate::fault::Scope::Mechanism(Mechanism::CarryBomb) => {
                // A superseded action cannot quarantine the current round, but its failed native grant is still useful.
                Err(Fault::operation("carry_bomb.cancelled_action", error.to_string()).context(format!("{:?}", action.kind)))
            }
            _ => Ok(()),
        }
    }

    fn include_in_queued_cleanup(&mut self, round: RoundGeneration, bomb: i32, chicken: Option<i32>, proxy: Option<i32>) {
        for action in &mut self.queued {
            if let ActionKind::Cleanup {
                round: action_round,
                bomb: action_bomb,
                chicken: current_chicken,
                proxy: current_proxy,
            } = action.kind
                && action_round == round
                && action_bomb == bomb
            {
                action.kind = ActionKind::Cleanup {
                    round,
                    bomb,
                    chicken: chicken.or(current_chicken),
                    proxy: proxy.or(current_proxy),
                };
                self.pending_actions.insert(action.id, *action);
                return;
            }
        }
        if self.retiring_bombs.contains_key(&bomb) {
            self.queue_bomb_cleanup(bomb);
        } else {
            if let Some(planted) = self.tracked_planted_mut(round, bomb) {
                planted.cleanup = CleanupState::Queued;
            }
            self.queue(ActionKind::Cleanup { round, bomb, chicken, proxy });
        }
    }

    pub fn cleanup(&mut self) -> Result<(), String> {
        self.display_generation = None;
        self.cleanup_active(false)
    }

    pub fn cleanup_after_round_end(&mut self, display_generation: RoundGeneration) -> Result<(), String> {
        let handles: Vec<_> = self.planted.keys().copied().collect();
        let mut failures = Vec::new();
        for handle in handles {
            let valid = s2sdk::IsValidEntHandle(handle);
            let defused = valid && integer(handle, PLANTED, "m_bBombDefused") != 0;
            let bomb = self.planted[&handle].clone();
            if defused || !valid || integer(handle, PLANTED, "m_bBombTicking") == 0 {
                let display = should_keep_special_display(bomb.kind, defused);
                if let Err(fault) = self.finish_planted_bomb(handle, defused, display) {
                    failures.push(fault.to_string());
                }
            } else {
                let bomb = self.planted.get_mut(&handle).expect("round-end bomb");
                if let Some(fuse) = &mut bomb.applied_fuse {
                    fuse.held_after_round = fuse_remains_defusable(handle);
                    if carrier_fuse(handle).is_none() {
                        bomb.applied_fuse = None;
                        self.properties
                            .retain(|property| property.handle != handle || !is_fuse_property(property));
                    }
                }
                if should_keep_special_display(bomb.kind, false) {
                    let mut bomb = self.planted.remove(&handle).expect("round-end display bomb");
                    bomb.quick_bomb = None;
                    self.completed_display.insert(handle, bomb.clone());
                }
            }
        }
        self.display_generation = (!self.completed_display.is_empty()).then_some(display_generation);
        failures.extend(self.cleanup_active(true).err());
        if failures.is_empty() { Ok(()) } else { Err(failures.join("; ")) }
    }

    fn release_terminal_fuses(&mut self) {
        for bomb in self.completed_display.values_mut().chain(self.retiring_bombs.values_mut()) {
            if bomb.applied_fuse.is_some_and(|fuse| fuse.held_after_round) && !fuse_remains_defusable(bomb.handle) {
                self.properties
                    .retain(|property| property.handle != bomb.handle || !is_fuse_property(property));
                bomb.applied_fuse = None;
            }
        }
        self.retiring_bombs
            .retain(|_, bomb| bomb.cleanup != CleanupState::Finished || bomb.applied_fuse.is_some());
    }

    fn clear_round_tracking(&mut self) {
        self.planting.clear();
        self.applied_plant_time.clear();
        self.random_plant_times = None;
        self.plant_graces.clear();
        self.closed_plant_slots.clear();
        self.defuse_candidates.clear();
        self.defusing.clear();
        self.known_round = None;
        self.known_planted.clear();
        self.ambiguous_plant_handles.clear();
        self.pending_plants.clear();
        self.newly_planted_native_scale.clear();
        self.newly_created_chicken_scale = None;
        self.bouncing.clear();
    }

    fn cleanup_active(&mut self, round_end: bool) -> Result<(), String> {
        self.clear_round_tracking();
        for bomb in std::mem::take(&mut self.planted).into_values() {
            self.retire_bomb(bomb);
        }
        if !round_end {
            for explosion in self.pending_explosion.drain(..) {
                self.suppressed_explosions.remove(&explosion.bomb);
            }
            self.retire_completed_display(s2sdk::IsValidEntHandle);
        }
        for action in std::mem::take(&mut self.queued) {
            if action.is_cleanup() || self.tracked_action_is_display(action) {
                self.queued.push(action);
            } else {
                self.action_cancelled(action);
            }
        }
        self.release_terminal_fuses();
        let display = &self.completed_display;
        let retiring = &self.retiring_bombs;
        let mut held = HashSet::new();
        if round_end {
            held.extend(
                display
                    .values()
                    .chain(retiring.values())
                    .filter(|bomb| bomb.applied_fuse.is_some_and(|fuse| fuse.held_after_round))
                    .map(|bomb| bomb.handle),
            );
        }
        let displayed: HashSet<_> = display.keys().copied().collect();
        let restore = self.restore_properties(|property| {
            !(held.contains(&property.handle) && is_fuse_property(property) || displayed.contains(&property.handle) && property.field == "m_fEffects")
        });
        for bomb in self.retiring_bombs.values_mut().chain(self.completed_display.values_mut()) {
            if !held.contains(&bomb.handle) {
                bomb.applied_fuse = None;
            }
        }
        self.retiring_bombs
            .retain(|_, bomb| bomb.cleanup != CleanupState::Finished || bomb.applied_fuse.is_some());
        self.queue_retiring_bombs();
        self.retire_finished_entities();
        restore
    }

    fn tracked_action_is_display(&self, action: Action) -> bool {
        match action.kind {
            ActionKind::SpawnChicken { bomb, .. } | ActionKind::SpawnProxy { bomb, .. } | ActionKind::PlaceCarry { bomb, .. } => {
                self.completed_display.contains_key(&bomb)
            }
            _ => false,
        }
    }

    fn queue_native_model_scale_restore(&mut self, bomb: Planted) {
        match bomb.kind {
            BombKind::Native => {
                self.native_model_scale_restores.insert(bomb.handle);
            }
            BombKind::Chicken => {
                self.native_model_scale_restores.extend(bomb.chicken);
            }
            BombKind::Carry => {}
        }
    }

    pub fn discard_map_state(&mut self) -> Result<(), Fault> {
        let released = self.release_chicken_use_blocks(|_| true);
        self.map_epoch = self.map_epoch.wrapping_add(1);
        self.clear_round_tracking();
        self.native_model_scale_restores.clear();
        self.planted.clear();
        self.completed_display.clear();
        self.retiring_bombs.clear();
        self.display_generation = None;
        self.retiring.clear();
        self.retiring_pending.clear();
        self.prestart_cleanup = false;
        self.prestart_retiring.clear();
        self.properties.clear();
        self.queued.clear();
        self.pending_actions.clear();
        self.pending_explosion.clear();
        self.exploded.clear();
        self.suppressed_explosions.clear();
        self.active_explosion = None;
        released
    }

    fn tracking_is_clean(&self) -> bool {
        self.planted.is_empty()
            && self.completed_display.is_empty()
            && self.retiring_bombs.is_empty()
            && self.properties.is_empty()
            && self.bouncing.is_empty()
            && self.planting.is_empty()
            && self.plant_graces.is_empty()
            && self.defuse_candidates.is_empty()
            && self.defusing.is_empty()
            && self.pending_plants.is_empty()
            && self.pending_actions.is_empty()
            && self.queued.is_empty()
            && self.pending_explosion.is_empty()
            && self.active_explosion.is_none()
    }

    pub fn is_clean(&self) -> bool {
        self.tracking_is_clean()
            && self.retiring.is_empty()
            && self.chicken_use_blocks.is_empty()
            && self.retiring_pending.is_empty()
            && !self.prestart_cleanup
            && self.prestart_retiring.is_empty()
    }
}

fn live_planted_handles() -> Vec<i32> {
    entity_handles("planted_c4")
        .into_iter()
        .filter(|&handle| crate::game::live_entity_pointer(handle).is_some())
        .collect()
}

fn valid_player(task: PlayerTask, round: RoundGeneration, players: &PlayerTracker) -> bool {
    LivePlayer::resolve(task.player.slot).is_some_and(|player| players.validates(task, round, player.pawn_handle as u32))
}

fn distance_squared(a: Vec3, b: Vec3) -> f32 {
    (a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)
}

fn correlate_installations(pending: &[PendingPlant], handles: &[i32], origin: impl Fn(i32) -> Vec3) -> Vec<(PendingPlant, i32)> {
    if let ([plant], [handle]) = (pending, handles)
        && !plant.saw_multiple_handles
    {
        return vec![(plant.clone(), *handle)];
    }
    if pending.len() < 2 || pending.iter().any(|plant| plant.planter_origin.is_none()) {
        return Vec::new();
    }
    let mut edges = Vec::new();
    for &handle in handles {
        let position = origin(handle);
        for plant in pending {
            let from = plant.planter_origin.expect("heuristic batch has planter origins");
            edges.push((distance_squared(from, position), plant, handle));
        }
    }
    edges.sort_unstable_by(|(a, ..), (b, ..)| a.total_cmp(b));
    let mut used_plants = HashSet::new();
    let mut used_handles = HashSet::new();
    let mut pairs = Vec::new();
    for &(distance, plant, handle) in &edges {
        if used_plants.contains(&plant.pending_id) || used_handles.contains(&handle) {
            continue;
        }
        // Both endpoints must prefer this match uniquely. Do not fall
        // through to a farther edge while a closer ambiguity is unresolved.
        let contested = edges
            .iter()
            .take_while(|(other, ..)| *other <= distance)
            .any(|&(_, other, other_handle)| {
                (other_handle == handle && other.pending_id != plant.pending_id && !used_plants.contains(&other.pending_id))
                    || (other.pending_id == plant.pending_id && other_handle != handle && !used_handles.contains(&other_handle))
            });
        if !contested {
            used_plants.insert(plant.pending_id);
            used_handles.insert(handle);
            pairs.push((plant.clone(), handle));
        }
    }
    pairs
}

pub fn execute(action: Action) -> Result<ActionResult, Fault> {
    match action.kind {
        ActionKind::SpawnChicken { bomb, .. } => {
            let mut created = None;
            Ok(match spawn_chicken(bomb, &mut created) {
                Ok(handle) => ActionResult::Chicken(handle),
                Err(error) => ActionResult::CreationFailed { created, error },
            })
        }
        ActionKind::SpawnProxy { bomb, carrier, .. } => {
            let mut created = None;
            Ok(match spawn_proxy(bomb, carrier, &mut created) {
                Ok(handle) => ActionResult::Proxy(handle),
                Err(error) => ActionResult::CreationFailed { created, error },
            })
        }
        ActionKind::PlaceCarry {
            bomb,
            proxy,
            target,
            previous_owner,
            ..
        } => place_carry(bomb, proxy, target, previous_owner)
            .map(ActionResult::Placed)
            .map_err(|error| Fault::mechanism(Mechanism::CarryBomb, error)),
        ActionKind::Cleanup { bomb, chicken, proxy, .. } => cleanup_result(|| {
            cleanup_owned(bomb, chicken, proxy)
                .map(ActionResult::Cleaned)
                .map_err(|error| Fault::round(error).context(format!("bomb={bomb} chicken={chicken:?} proxy={proxy:?} cleanup")))
        }),
        ActionKind::RemoveEntity { handle } => cleanup_result(|| {
            remove_owned(handle)
                .map(ActionResult::Removed)
                .map_err(|error| Fault::round(error).context(format!("bomb helper handle={handle} cleanup")))
        }),
    }
}

fn cleanup_result(execute: impl FnOnce() -> Result<ActionResult, Fault>) -> Result<ActionResult, Fault> {
    // A panic leaves native ownership unknown. Retain full handles so action_finished can queue cleanup.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(execute)).unwrap_or_else(|_| Err(Fault::global("bomb cleanup panic contained")))
}

pub fn explode(explosion: Explosion) -> (i32, Result<(), Fault>) {
    let failure = |error| {
        Fault::operation("bomb_tracking.moving_blast", error).context(format!("mechanism={:?} bomb={}", Mechanism::MovingBlast, explosion.bomb))
    };
    let temporary = s2sdk::CreateEntityByName(&Str::from_str("env_explosion"));
    if !s2sdk::IsValidEntHandle(temporary) {
        return (temporary, Err(failure("moving C4 radius explosion creation failed".to_owned())));
    }
    let result = (|| {
        // Keep the native C4 effect/sound; this entity supplies only position-relative blast damage.
        set_integer(temporary, "CBaseEntity", "m_spawnflags", 4 | 8 | 16 | 32 | 64 | 256 | 512 | 1024)?;
        set_integer(temporary, BLAST, "m_iMagnitude", explosion.blast.damage.round() as i64)?;
        set_float(temporary, BLAST, "m_flPlayerDamage", explosion.blast.damage)?;
        set_integer(temporary, BLAST, "m_iRadiusOverride", explosion.blast.radius.round() as i64)?;
        s2sdk::SetEntSchemaEnt2(
            s2sdk::EntHandleToEntPointer(temporary),
            &Str::from_str(BLAST),
            &Str::from_str("m_hInflictor"),
            explosion.bomb,
            false,
            0,
        );
        s2sdk::SetEntityOwner(temporary, explosion.bomb);
        s2sdk::DispatchSpawn(temporary);
        if s2sdk::GetEntSchemaEnt2(
            s2sdk::EntHandleToEntPointer(temporary),
            &Str::from_str(BLAST),
            &Str::from_str("m_hInflictor"),
            0,
        ) != explosion.bomb
            || s2sdk::GetEntityOwner(temporary) != explosion.bomb
        {
            return Err("moving C4 radius explosion attribution failed".into());
        }
        s2sdk::TeleportEntity(temporary, &explosion.position, &ZERO, &ZERO);
        crate::logging::emit!(
            Debug,
            "c4",
            "moving C4 blast bomb={} origin={},{},{} damage={} radius={}",
            explosion.bomb,
            explosion.position.x,
            explosion.position.y,
            explosion.position.z,
            explosion.blast.damage,
            explosion.blast.radius
        );
        s2sdk::AcceptEntityInput(
            temporary,
            &Str::from_str("Explode"),
            -1,
            -1,
            &plugify::Var::default(),
            s2sdk::FieldType::Auto,
            0,
        );
        Ok(())
    })();
    if s2sdk::IsValidEntHandle(temporary) {
        s2sdk::RemoveEntity(temporary);
    }
    (temporary, result.map_err(failure))
}

fn spawn_chicken(bomb: i32, created: &mut Option<i32>) -> Result<i32, Fault> {
    if !s2sdk::IsValidEntHandle(bomb) {
        return Err(Fault::cancelled("planted bomb disappeared before chicken creation"));
    }
    let chicken = s2sdk::CreateEntityByName(&Str::from_str("chicken"));
    if !s2sdk::IsValidEntHandle(chicken) {
        return Err(Fault::mechanism(Mechanism::ChickenBomb, "chicken creation failed"));
    }
    *created = Some(chicken);
    (|| {
        s2sdk::DispatchSpawn(chicken);
        if !s2sdk::IsValidEntHandle(chicken) {
            return Err(Fault::mechanism(Mechanism::ChickenBomb, "chicken disappeared during spawn"));
        }
        if !unsafe { native::__imomoe_native_base_SetChickenUseBlocked.is_some_and(|set| set(chicken, true)) } {
            return Err(Fault::mechanism(
                Mechanism::ChickenBomb,
                format!("chicken={chicken}: native use-block setup failed"),
            ));
        }
        s2sdk::SetEntSchema2(
            s2sdk::EntHandleToEntPointer(chicken),
            &Str::from_str("CBaseEntity"),
            &Str::from_str("m_bTakesDamage"),
            0,
            true,
            0,
        );
        let origin = s2sdk::GetEntityAbsOrigin(bomb);
        let angles = s2sdk::GetEntityAngRotation(bomb);
        s2sdk::TeleportEntity(chicken, &origin, &angles, &ZERO);
        s2sdk::SetEntityParent(bomb, chicken);
        s2sdk::SetEntityLocalOrigin(bomb, &C4_BACK_OFFSET);
        if integer(chicken, "CBaseEntity", "m_bTakesDamage") != 0 || s2sdk::GetEntityParent(bomb) != chicken {
            return Err(Fault::mechanism(
                Mechanism::ChickenBomb,
                "chicken invulnerability or bomb attachment failed",
            ));
        }
        Ok(chicken)
    })()
}

fn spawn_proxy(bomb: i32, carrier: PlayerTask, created: &mut Option<i32>) -> Result<i32, Fault> {
    if !valid_carrier(carrier) || !s2sdk::IsValidEntHandle(bomb) {
        return Err(Fault::cancelled("carry proxy carrier or planted bomb changed before creation"));
    }
    let before = s2sdk::GetClientWeapons(carrier.player.slot);
    let proxy = s2sdk::GiveNamedItem(carrier.player.slot, &Str::from_str("weapon_c4"));
    if s2sdk::IsValidEntHandle(proxy) && !before.iter().any(|handle| *handle == proxy) {
        *created = Some(proxy);
    }
    if *created != Some(proxy)
        || !s2sdk::GetClientWeapons(carrier.player.slot).iter().any(|handle| *handle == proxy)
        || s2sdk::GetEntityClassname(proxy).to_string() != "weapon_c4"
    {
        return Err(Fault::mechanism(
            Mechanism::CarryBomb,
            format!(
                "slot={} pawn={} proxy={proxy}: GiveNamedItem failed",
                carrier.player.slot, carrier.player.pawn_handle
            ),
        ));
    }
    (|| {
        // This CC4 supplies pickup and native weapon models; the planted entity remains authoritative.
        set_integer(proxy, C4, "m_bBombPlacedAnimation", 1).map_err(|error| Fault::mechanism(Mechanism::CarryBomb, error))?;
        set_integer(proxy, C4, "m_bStartedArming", 0).map_err(|error| Fault::mechanism(Mechanism::CarryBomb, error))?;
        if s2sdk::GetEntityOwner(proxy) != carrier.player.pawn_handle as i32 {
            return Err(Fault::mechanism(Mechanism::CarryBomb, "carry proxy was not given to the planter"));
        }
        sync_carry_origin(bomb, s2sdk::GetEntityAbsOrigin(proxy), ZERO).map_err(|error| Fault::mechanism(Mechanism::CarryBomb, error))?;
        Ok(proxy)
    })()
}

fn valid_carrier(task: PlayerTask) -> bool {
    LivePlayer::resolve(task.player.slot).is_some_and(|player| {
        player.pawn_handle as u32 == task.player.pawn_handle && player.controller_handle == s2sdk::PlayerSlotToEntHandle(task.player.slot)
    })
}

fn place_carry(bomb: i32, proxy: i32, target: CarryPlacement, previous_owner: Option<LivePlayer>) -> Result<CarryPlacement, String> {
    if !s2sdk::IsValidEntHandle(bomb) || !s2sdk::IsValidEntHandle(proxy) {
        return Err("carry bomb or proxy disappeared".into());
    }
    let placement = match (target.player, target.pose) {
        (Some(player), CarryPose::Hand | CarryPose::Back) if LivePlayer::resolve(player.slot) == Some(player) => {
            let name = if target.pose == CarryPose::Hand { "weapon_hand_R" } else { "c4" };
            let attachment = s2sdk::ScriptLookupAttachment(player.pawn_handle, &Str::from_str(name));
            if attachment <= 0 {
                return Err(format!("CS2 C4 attachment {name} unavailable for slot={}", player.slot));
            }
            if s2sdk::GetEntityOwner(proxy) != player.pawn_handle {
                return place_carry_world(bomb, proxy, previous_owner);
            }
            sync_carry_origin(
                bomb,
                s2sdk::GetEntityAttachmentOrigin(player.pawn_handle, attachment),
                s2sdk::GetEntityAttachmentAngles(player.pawn_handle, attachment),
            )?;
            CarryPlacement {
                player: Some(player),
                pose: target.pose,
            }
        }
        (Some(player), _) => place_carry_world(bomb, proxy, Some(player))?,
        (None, CarryPose::World | CarryPose::Hand | CarryPose::Back) => place_carry_world(bomb, proxy, previous_owner)?,
    };
    Ok(placement)
}

fn place_carry_world(bomb: i32, proxy: i32, previous_owner: Option<LivePlayer>) -> Result<CarryPlacement, String> {
    let position = s2sdk::GetEntityAbsOrigin(bomb);
    let releasing = previous_owner.is_some() || s2sdk::IsValidEntHandle(s2sdk::GetEntityOwner(proxy));
    if let Some(player) = previous_owner
        && s2sdk::IsClientInGame(player.slot)
        && s2sdk::GetEntityOwner(proxy) == player.pawn_handle
        && LivePlayer::resolve_present(player.slot) == Some(player)
    {
        s2sdk::DropWeapon(player.slot, proxy, &ZERO, &ZERO);
    }
    if s2sdk::IsValidEntHandle(s2sdk::GetEntityOwner(proxy)) {
        clear_owner(proxy)?;
    }
    if s2sdk::IsValidEntHandle(s2sdk::GetEntityParent(proxy)) {
        clear_parent(proxy)?;
    }
    if releasing {
        s2sdk::TeleportEntity(proxy, &position, &ZERO, &ZERO);
    }
    sync_carry_origin(bomb, s2sdk::GetEntityAbsOrigin(proxy), ZERO)?;
    if s2sdk::IsValidEntHandle(s2sdk::GetEntityOwner(proxy)) {
        return Err("carry proxy world release or bomb attachment failed".into());
    }
    Ok(CarryPlacement {
        player: None,
        pose: CarryPose::World,
    })
}

pub(crate) fn sync_carry_origin(bomb: i32, position: Vec3, angles: Vec3) -> Result<(), String> {
    if s2sdk::IsValidEntHandle(s2sdk::GetEntityParent(bomb)) {
        clear_parent(bomb)?;
    }
    // Radar and C4 flash use the root network origin, not a parent's moving transform.
    s2sdk::TeleportEntity(bomb, &position, &angles, &ZERO);
    if s2sdk::GetEntityParent(bomb) != -1 {
        return Err("carry bomb must retain a root world origin".into());
    }
    Ok(())
}

pub(crate) fn carrier_fuse(handle: i32) -> Option<f32> {
    if !s2sdk::IsValidEntHandle(handle) || integer(handle, PLANTED, "m_bBombTicking") == 0 || integer(handle, PLANTED, "m_bBombDefused") != 0 {
        return None;
    }
    let deadline = float(handle, PLANTED, "m_flC4Blow");
    (deadline > s2sdk::GetGameTime()).then_some(deadline)
}

pub(crate) fn carrier_being_defused(handle: i32) -> bool {
    integer(handle, PLANTED, "m_bBeingDefused") != 0
}

pub(crate) fn carrier_death_blast(origin: Vec3, damage: f32, radius: f32) -> Result<(), String> {
    let blast = s2sdk::CreateEntityByName(&Str::from_str("env_explosion"));
    if !s2sdk::IsValidEntHandle(blast) {
        return Err("carrier death explosion creation failed".into());
    }
    let result = (|| {
        set_integer(blast, BLAST, "m_iMagnitude", damage.round() as i64)?;
        set_float(blast, BLAST, "m_flPlayerDamage", damage)?;
        set_integer(blast, BLAST, "m_iRadiusOverride", radius.round() as i64)?;
        s2sdk::DispatchSpawn(blast);
        s2sdk::TeleportEntity(blast, &origin, &ZERO, &ZERO);
        s2sdk::AcceptEntityInput(
            blast,
            &Str::from_str("Explode"),
            -1,
            -1,
            &plugify::Var::default(),
            s2sdk::FieldType::Auto,
            0,
        );
        Ok(())
    })();
    if s2sdk::IsValidEntHandle(blast) {
        s2sdk::RemoveEntity(blast);
    }
    result
}

fn cleanup_owned(bomb: i32, chicken: Option<i32>, proxy: Option<i32>) -> Result<Vec<i32>, String> {
    let mut failures = Vec::new();
    if s2sdk::IsValidEntHandle(bomb) {
        let parent = s2sdk::GetEntityParent(bomb);
        if [chicken, proxy].contains(&Some(parent)) && s2sdk::IsValidEntHandle(parent) {
            let position = s2sdk::GetEntityAbsOrigin(bomb);
            if let Err(error) = clear_parent(bomb) {
                failures.push(error);
            }
            s2sdk::SetEntityAbsOrigin(bomb, &position);
        }
    }
    let mut retiring = Vec::new();
    for handle in [chicken, proxy].into_iter().flatten() {
        if s2sdk::IsValidEntHandle(bomb) && s2sdk::GetEntityParent(bomb) == handle {
            failures.push("planted bomb remains attached to owned helper".into());
            continue;
        }
        if let Err(error) = remove_owned(handle) {
            failures.push(error);
        } else if s2sdk::IsValidEntHandle(handle) {
            retiring.push(handle);
        }
    }
    if failures.is_empty() { Ok(retiring) } else { Err(failures.join("; ")) }
}

fn clear_parent(handle: i32) -> Result<(), String> {
    let position = s2sdk::GetEntityAbsOrigin(handle);
    // S2SDK SetEntityParent rejects an invalid parent instead of detaching.
    s2sdk::AcceptEntityInput(
        handle,
        &Str::from_str("ClearParent"),
        -1,
        -1,
        &plugify::Var::default(),
        s2sdk::FieldType::Auto,
        0,
    );
    s2sdk::SetEntityAbsOrigin(handle, &position);
    if s2sdk::IsValidEntHandle(s2sdk::GetEntityParent(handle)) {
        return Err("entity parent cleanup failed".into());
    }
    Ok(())
}

fn clear_owner(handle: i32) -> Result<(), String> {
    // SetEntityOwner also rejects an invalid handle; use the typed handle setter to release it.
    s2sdk::SetEntSchemaEnt2(
        s2sdk::EntHandleToEntPointer(handle),
        &Str::from_str("CBaseEntity"),
        &Str::from_str("m_hOwnerEntity"),
        -1,
        true,
        0,
    );
    if s2sdk::IsValidEntHandle(s2sdk::GetEntityOwner(handle)) {
        return Err("carry proxy owner cleanup failed".into());
    }
    Ok(())
}

fn remove_owned(handle: i32) -> Result<i32, String> {
    if !s2sdk::IsValidEntHandle(handle) {
        return Ok(handle);
    }
    let owner = s2sdk::GetEntityOwner(handle);
    if s2sdk::IsValidEntHandle(owner) {
        let player = (0..s2sdk::GetMaxClients())
            .filter_map(LivePlayer::resolve_present)
            .find(|player| player.pawn_handle == owner);
        if let Some(player) = player
            && s2sdk::IsClientInGame(player.slot)
        {
            s2sdk::DropWeapon(player.slot, handle, &ZERO, &ZERO);
        }
        if s2sdk::IsValidEntHandle(handle) && s2sdk::IsValidEntHandle(s2sdk::GetEntityOwner(handle)) {
            clear_owner(handle)?;
        }
    }
    s2sdk::RemoveEntity(handle);
    Ok(handle)
}
