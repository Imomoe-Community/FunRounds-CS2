// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    capability::{Probe, imports},
    chicken_entities::C4_BACK_OFFSET,
    fault::{Fault, Mechanism},
    game::{LivePlayer, entity_handles},
    imomoe_native_base as native, s2sdk,
};
use funrounds_core::{BombKind, BombSettings, Capabilities, PlantTime, PlayerIdentity, PlayerTask, PlayerTracker, RoundGeneration, WorldScalePolicy};
use plugify::{Str, Vec3};
use rand::{Rng, RngExt};
use std::collections::{HashMap, HashSet};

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
pub enum WirePolicy {
    /// Not the tracked installation; this is not evidence that the bomb is defusable.
    Untracked,
    /// Ownership cannot yet be resolved; callers must not treat this as defusable.
    Unknown,
    Allowed,
    Forbidden,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WireColor {
    Blue,
    Yellow,
    Red,
    Green,
}

impl WireColor {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        if value.eq_ignore_ascii_case("blue") {
            Some(Self::Blue)
        } else if value.eq_ignore_ascii_case("yellow") {
            Some(Self::Yellow)
        } else if value.eq_ignore_ascii_case("red") {
            Some(Self::Red)
        } else if value.eq_ignore_ascii_case("green") {
            Some(Self::Green)
        } else {
            None
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Blue => "Blue",
            Self::Yellow => "Yellow",
            Self::Red => "Red",
            Self::Green => "Green",
        }
    }

    fn from_index(index: u8) -> Self {
        match index {
            0 => Self::Blue,
            1 => Self::Yellow,
            2 => Self::Red,
            _ => Self::Green,
        }
    }

    fn random(rng: &mut impl Rng) -> Self {
        Self::from_index(rng.random_range(0..4))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QuickCutOutcome {
    Defused,
    Exploded,
}

pub(crate) enum WireCommandError {
    Rejected(&'static str),
    Fault(Fault),
}

pub(crate) struct QuickCutRequest {
    round: RoundGeneration,
    live: LivePlayer,
    task: PlayerTask,
    team: i32,
    wire: WireColor,
}

impl QuickCutRequest {
    pub(crate) fn new(round: RoundGeneration, live: LivePlayer, task: PlayerTask, team: i32, wire: WireColor) -> Self {
        Self {
            round,
            live,
            task,
            team,
            wire,
        }
    }
}

struct QuickCutAttempt {
    round: RoundGeneration,
    handle: i32,
    task: PlayerTask,
    live_pawn: u32,
    allowed: bool,
    defuser_matches: bool,
    wire: WireColor,
}

#[derive(Clone, Copy)]
struct QuickBomb {
    round: RoundGeneration,
    handle: i32,
    wire: WireColor,
    cut_consumed: bool,
}

#[derive(Clone, Copy)]
struct QuickDefuser {
    round: RoundGeneration,
    handle: i32,
    task: PlayerTask,
    kit: bool,
}

#[derive(Default)]
struct QuickDefuse {
    planter: Option<PlayerTask>,
    selected_wire: Option<WireColor>,
    bomb: Option<QuickBomb>,
    defuser: Option<QuickDefuser>,
}

impl QuickDefuse {
    fn begin_plant(&mut self, planter: Option<PlayerTask>) {
        self.planter = planter;
        self.selected_wire = None;
        self.defuser = None;
    }

    fn select_plant_wire(&mut self, task: PlayerTask, wire: WireColor) -> Result<(), &'static str> {
        if self.planter != Some(task) {
            return Err("only the current planter can select a QuickDefuse wire");
        }
        if self.selected_wire.is_some() {
            return Err("the planter has already selected a QuickDefuse wire");
        }
        self.selected_wire = Some(wire);
        Ok(())
    }

    fn take_plant_wire(&mut self, planter: Option<PlayerTask>) -> Option<WireColor> {
        let wire = if self.planter == planter { self.selected_wire } else { None };
        self.planter = None;
        self.selected_wire = None;
        wire
    }

    fn planted(&mut self, round: RoundGeneration, kind: BombKind, handle: i32, wire: Option<WireColor>) {
        self.planter = None;
        self.selected_wire = None;
        self.defuser = None;
        self.bomb = if kind == BombKind::Native {
            wire.map(|wire| QuickBomb {
                round,
                handle,
                wire,
                cut_consumed: false,
            })
        } else {
            None
        };
    }

    fn begin_defuse(&mut self, task: PlayerTask, round: RoundGeneration, handle: i32, kit: bool, allowed: bool) -> bool {
        self.defuser = None;
        let Some(bomb) = self
            .bomb
            .filter(|bomb| bomb.round == round && bomb.handle == handle && !bomb.cut_consumed)
        else {
            return false;
        };
        if !allowed || task.round != round {
            return false;
        }
        self.defuser = Some(QuickDefuser {
            round,
            handle: bomb.handle,
            task,
            kit,
        });
        true
    }

    fn abort_defuse(&mut self) {
        self.defuser = None;
    }

    fn abort_plant(&mut self) {
        self.planter = None;
        self.selected_wire = None;
    }

    fn abandon_player(&mut self, slot: i32) {
        if self.planter.is_some_and(|task| task.player.slot == slot) {
            self.abort_plant();
        }
        if self.defuser.is_some_and(|defuser| defuser.task.player.slot == slot) {
            self.abort_defuse();
        }
    }

    fn cut(&mut self, attempt: QuickCutAttempt, rng: &mut impl Rng) -> Result<QuickCutOutcome, &'static str> {
        let QuickCutAttempt {
            round,
            handle,
            task,
            live_pawn,
            allowed,
            defuser_matches,
            wire: selected_wire,
        } = attempt;
        let Some(mut bomb) = self.bomb.filter(|bomb| bomb.round == round && bomb.handle == handle) else {
            return Err("QuickDefuse requires the exact tracked native bomb");
        };
        if bomb.cut_consumed {
            return Err("this bomb has already had its one QuickDefuse cut");
        }
        let Some(defuser) = self.defuser else {
            return Err("start defusing the tracked bomb before selecting a wire");
        };
        if !allowed
            || defuser.round != round
            || defuser.handle != handle
            || defuser.task != task
            || task.round != round
            || task.player.pawn_handle != live_pawn
            || !defuser_matches
        {
            return Err("QuickDefuse requires the current live defuser of the tracked bomb");
        }
        // Consume before touching native timer state: failed writes cannot grant a reroll.
        bomb.cut_consumed = true;
        self.bomb = Some(bomb);
        self.defuser = None;
        let no_kit_success = selected_wire == bomb.wire && !defuser.kit && rng.random_range(0..2) == 0;
        let outcome = quick_cut_outcome(bomb.wire, selected_wire, defuser.kit, no_kit_success);
        Ok(outcome)
    }

    fn clear(&mut self) {
        *self = Self::default();
    }
}

fn quick_cut_outcome(correct_wire: WireColor, selected_wire: WireColor, kit: bool, no_kit_success: bool) -> QuickCutOutcome {
    if selected_wire != correct_wire || (!kit && !no_kit_success) {
        QuickCutOutcome::Exploded
    } else {
        QuickCutOutcome::Defused
    }
}

fn quick_cut_deadline(outcome: QuickCutOutcome) -> (&'static str, f32) {
    match outcome {
        QuickCutOutcome::Defused => ("m_flDefuseCountDown", 1.0),
        QuickCutOutcome::Exploded => ("m_flC4Blow", 1.0),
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

fn integer(handle: i32, class: &str, field: &str) -> i64 {
    s2sdk::GetEntSchema2(s2sdk::EntHandleToEntPointer(handle), &Str::from_str(class), &Str::from_str(field), 0)
}

fn float(handle: i32, class: &str, field: &str) -> f32 {
    s2sdk::GetEntSchemaFloat2(s2sdk::EntHandleToEntPointer(handle), &Str::from_str(class), &Str::from_str(field), 0) as f32
}

fn set_float(handle: i32, class: &str, field: &str, value: f32) -> Result<(), String> {
    if !s2sdk::IsValidEntHandle(handle) {
        return Err(format!("bomb entity disappeared: {handle}"));
    }
    s2sdk::SetEntSchemaFloat2(
        s2sdk::EntHandleToEntPointer(handle),
        &Str::from_str(class),
        &Str::from_str(field),
        f64::from(value),
        class != BLAST,
        0,
    );
    if (float(handle, class, field) - value).abs() > 0.001 {
        return Err(format!("{class}.{field} write failed"));
    }
    Ok(())
}

fn set_integer(handle: i32, class: &str, field: &str, value: i64) -> Result<(), String> {
    if !s2sdk::IsValidEntHandle(handle) {
        return Err(format!("bomb entity disappeared: {handle}"));
    }
    s2sdk::SetEntSchema2(
        s2sdk::EntHandleToEntPointer(handle),
        &Str::from_str(class),
        &Str::from_str(field),
        value,
        class != BLAST,
        0,
    );
    if integer(handle, class, field) != value {
        return Err(format!("{class}.{field} write failed"));
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
enum PropertyValue {
    Float(f32),
    Integer(i64),
}

#[derive(Clone, Copy)]
struct OwnedProperty {
    handle: i32,
    class: &'static str,
    field: &'static str,
    previous: PropertyValue,
}

impl OwnedProperty {
    fn restore(&self) -> Result<(), String> {
        if !s2sdk::IsValidEntHandle(self.handle) {
            return Ok(());
        }
        match self.previous {
            PropertyValue::Float(value) => set_float(self.handle, self.class, self.field, value),
            PropertyValue::Integer(value) => set_integer(self.handle, self.class, self.field, value),
        }
    }
}

fn is_defuse_property(property: &OwnedProperty, bomb: i32, pawn: i32) -> bool {
    (property.handle == bomb && property.class == PLANTED && matches!(property.field, "m_flDefuseLength" | "m_flDefuseCountDown"))
        || (property.handle == pawn
            && property.class == "CCSPlayerPawn"
            && matches!(property.field, "m_iProgressBarDuration" | "m_flProgressBarStartTime"))
}

fn is_finished_bomb_property(property: &OwnedProperty, bomb: i32) -> bool {
    property.handle == bomb
        || (property.class == C4 && property.field == "m_fArmedTime")
        || (property.class == "CCSPlayerPawn" && matches!(property.field, "m_iProgressBarDuration" | "m_flProgressBarStartTime"))
}

fn should_keep_special_display(kind: BombKind, defused: bool) -> bool {
    kind == BombKind::Chicken || (kind == BombKind::Carry && !defused)
}

fn is_consumed_defuse_property(property: &OwnedProperty, bomb: i32, pawn: Option<i32>) -> bool {
    property.handle == bomb || pawn.is_some_and(|pawn| is_defuse_property(property, bomb, pawn))
}

#[derive(Clone, Copy)]
struct TimedAction {
    task: PlayerTask,
    handle: i32,
    tick: i32,
    kit: bool,
}

struct DefuseAction {
    action: TimedAction,
    apply_pending: bool,
}

impl DefuseAction {
    fn take_due(&mut self, tick: i32) -> Option<TimedAction> {
        if !self.apply_pending || tick <= self.action.tick {
            return None;
        }
        self.apply_pending = false;
        Some(self.action)
    }
}

#[derive(Clone, Copy)]
struct Planted {
    handle: i32,
    round: RoundGeneration,
    kind: BombKind,
    chicken_scale: WorldScalePolicy,
    planter: Option<PlayerTask>,
    planting_side: Option<PlantingSide>,
    chicken: Option<i32>,
    proxy: Option<i32>,
    placement: Option<CarryPlacement>,
    spawn_pending: bool,
    placement_pending: bool,
    cleanup_pending: bool,
}

#[derive(Clone, Copy)]
struct PendingPlant {
    round: RoundGeneration,
    tick: i32,
    planter: Option<PlayerTask>,
    planting_side: Option<PlantingSide>,
    kind: BombKind,
    chicken_scale: WorldScalePolicy,
    wire: Option<WireColor>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct PlantTiming {
    timer_length: f32,
    blow_time: f32,
}

struct AppliedFuse {
    handle: i32,
    timing: PlantTiming,
    held_after_round: bool,
}

impl AppliedFuse {
    fn written(&self, property: &OwnedProperty) -> Option<f32> {
        if property.handle != self.handle || property.class != PLANTED {
            return None;
        }
        match property.field {
            "m_flTimerLength" => Some(self.timing.timer_length),
            "m_flC4Blow" => Some(self.timing.blow_time),
            _ => None,
        }
    }

    fn remains_defusable(&self) -> bool {
        carrier_fuse(self.handle).is_some() && integer(self.handle, PLANTED, "m_bCannotBeDefused") == 0
    }
}

fn plant_timing(settings: Option<&BombSettings>, now: f32) -> Option<PlantTiming> {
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

fn defuse_duration(settings: Option<&BombSettings>, kit: bool) -> Option<f32> {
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
pub struct Bombs {
    arming: Option<TimedAction>,
    random_plant_times: Option<RandomPlantTimes>,
    defusing: Option<DefuseAction>,
    before_plant: Option<(RoundGeneration, HashSet<i32>)>,
    plant_task: Option<PlayerTask>,
    plant_weapon: Option<i32>,
    quick_defuse: QuickDefuse,
    pending_plant: Option<PendingPlant>,
    instant_carrier_drop: Option<(RoundGeneration, i32)>,
    newly_planted_native_scale: Option<i32>,
    newly_created_chicken_scale: Option<(i32, i32, WorldScalePolicy)>,
    native_model_scale_restores: HashSet<i32>,
    planted: Option<Planted>,
    completed_chicken: Option<Planted>,
    display_until_prestart: bool,
    display_generation: Option<RoundGeneration>,
    cleanup_requested: bool,
    bouncing: HashMap<i32, f32>,
    retiring: HashSet<i32>,
    chicken_use_blocks: HashMap<i32, bool>,
    retiring_pending: HashSet<i32>,
    prestart_cleanup: bool,
    prestart_retiring: HashSet<i32>,
    properties: Vec<OwnedProperty>,
    applied_fuse: Option<AppliedFuse>,
    next_action: u64,
    map_epoch: u64,
    queued: Vec<Action>,
    pending_actions: HashMap<u64, Action>,
    pending_explosion: Option<Explosion>,
    exploded: HashSet<i32>,
    active_explosion: Option<i32>,
}

impl Bombs {
    #[cfg(test)]
    pub(crate) fn seed_round_end_display_fixture(&mut self, round: RoundGeneration, bomb: i32, chicken: i32) {
        self.planted = Some(Planted {
            handle: bomb,
            round,
            kind: BombKind::Chicken,
            chicken_scale: WorldScalePolicy::Legacy,
            planter: None,
            planting_side: None,
            chicken: Some(chicken),
            proxy: None,
            placement: None,
            spawn_pending: false,
            placement_pending: false,
            cleanup_pending: false,
        });
    }

    pub fn begin_round_prestart_cleanup(&mut self) {
        self.prestart_cleanup = true;
        self.prestart_retiring.clear();
        self.newly_planted_native_scale = None;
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
            && self.planted.is_none()
            && self.completed_chicken.is_none()
            && !self.display_until_prestart
            && self.display_generation.is_none()
            && self.properties.is_empty()
            && self.bouncing.is_empty()
            && self.arming.is_none()
            && self.defusing.is_none()
            && self.pending_plant.is_none()
            && self.pending_actions.is_empty()
            && self.queued.is_empty()
            && self.retiring_pending.is_empty()
            && self.pending_explosion.is_none()
            && self.active_explosion.is_none()
            && !self.cleanup_requested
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
            .is_some_and(|bomb| bomb.proxy == Some(weapon) || bomb.placement.is_some_and(|placement| placement.player == Some(player)))
    }

    pub fn wire_policy(&self, round: RoundGeneration, handle: i32) -> WirePolicy {
        let Some(planted) = self.planted.filter(|bomb| bomb.round == round && bomb.handle == handle) else {
            return if self.pending_plant.is_some_and(|pending| pending.round == round) {
                WirePolicy::Unknown
            } else {
                WirePolicy::Untracked
            };
        };
        match planted.planting_side {
            Some(PlantingSide::Terrorist) => WirePolicy::Allowed,
            Some(PlantingSide::CounterTerrorist) => WirePolicy::Forbidden,
            None => WirePolicy::Unknown,
        }
    }

    pub fn capture_explosion(&mut self, round: RoundGeneration) {
        let Some(bomb) = self.planted else { return };
        if bomb.round != round
            || self.cleanup_requested
            || !matches!(bomb.kind, BombKind::Chicken | BombKind::Carry)
            || !s2sdk::IsValidEntHandle(bomb.handle)
        {
            return;
        }
        self.remember_explosion(Explosion {
            bomb: bomb.handle,
            map_epoch: self.map_epoch,
            round,
            position: s2sdk::GetEntityAbsOrigin(bomb.handle),
        });
    }

    pub(crate) fn player_carrier_bomb(&self, round: RoundGeneration) -> Option<(i32, PlayerTask)> {
        let bomb = self.planted?;
        if bomb.round != round || bomb.kind != BombKind::Native || bomb.planting_side != Some(PlantingSide::Terrorist) {
            return None;
        }
        carrier_fuse(bomb.handle).and(bomb.planter).map(|planter| (bomb.handle, planter))
    }

    pub(crate) fn arm_carrier_drop(&mut self, round: RoundGeneration, handle: i32) {
        self.instant_carrier_drop = Some((round, handle));
    }

    fn remember_explosion(&mut self, explosion: Explosion) {
        if self.exploded.insert(explosion.bomb) {
            self.pending_explosion = Some(explosion);
        }
    }

    pub fn take_explosion(&mut self, round: RoundGeneration) -> Option<Explosion> {
        let explosion = self.pending_explosion.take()?;
        if explosion.round != round || !s2sdk::IsValidEntHandle(explosion.bomb) {
            return None;
        }
        self.active_explosion = Some(explosion.bomb);
        Some(explosion)
    }

    pub fn finish_explosion(&mut self, explosion: Explosion, temporary: i32) -> bool {
        if explosion.map_epoch != self.map_epoch || self.active_explosion != Some(explosion.bomb) {
            return false;
        }
        self.active_explosion = None;
        if s2sdk::IsValidEntHandle(temporary) {
            self.retiring.insert(temporary);
        }
        true
    }

    pub fn blocks_native_explosion(&self, inflictor: i32) -> bool {
        self.exploded.contains(&inflictor) && self.active_explosion != Some(inflictor)
    }

    pub fn prepare_carrier_disconnect(&mut self, round: RoundGeneration, player: LivePlayer) -> Option<Action> {
        let proxy = self.planted?.proxy?;
        self.queue_carrier_release(round, player, s2sdk::GetEntityOwner(proxy))
    }

    fn queue_carrier_release(&mut self, round: RoundGeneration, player: LivePlayer, owner: i32) -> Option<Action> {
        let bomb = self.planted?;
        let proxy = bomb.proxy?;
        if bomb.kind != BombKind::Carry
            || !self.tracks_planted_round(bomb.round, round)
            || self.cleanup_requested
            || bomb.cleanup_pending
            || bomb.placement_pending
            || owner != player.pawn_handle
        {
            return None;
        }
        self.queue(ActionKind::PlaceCarry {
            round,
            bomb: bomb.handle,
            proxy,
            target: CarryPlacement {
                player: None,
                pose: CarryPose::World,
            },
            previous_owner: Some(player),
        });
        self.planted.as_mut().expect("planted bomb exists").placement_pending = true;
        // Execute this release before the native disconnect resumes, not on the next frame.
        self.queued.pop()
    }

    pub fn seed_random_plant_times(&mut self, round: RoundGeneration, identities: impl Iterator<Item = PlayerIdentity>, rng: &mut impl Rng) {
        self.random_plant_times = Some(RandomPlantTimes {
            round,
            by_slot: identities.map(|player| (player.slot, (player, PlantTime::Random.sample(rng)))).collect(),
        });
    }

    fn plant_duration(&mut self, setting: PlantTime, task: PlayerTask, players: &PlayerTracker, rng: &mut impl Rng) -> f32 {
        if let PlantTime::Seconds(seconds) = setting {
            return seconds;
        }
        if self.random_plant_times.as_ref().is_none_or(|times| times.round != task.round) {
            self.seed_random_plant_times(task.round, std::iter::empty(), rng);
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

    pub fn begin_plant(&mut self, round: RoundGeneration, task: Option<PlayerTask>) {
        self.pending_plant = None;
        // The engine installation exists even while a BOT takeover is awaiting its pawn identity.
        // Capture it before requiring a player or an active weapon for the optional timing write.
        self.before_plant = Some((round, entity_handles("planted_c4").into_iter().collect()));
        self.newly_planted_native_scale = None;
        self.newly_created_chicken_scale = None;
        self.plant_task = task.filter(|task| task.round == round);
        self.quick_defuse.begin_plant(self.plant_task);
        self.arming = None;
        self.plant_weapon = None;
        let Some(task) = self.plant_task else { return };
        let handle = s2sdk::GetClientActiveWeapon(task.player.slot);
        if !s2sdk::IsValidEntHandle(handle) || s2sdk::GetEntityClassname(handle).to_string() != "weapon_c4" {
            return;
        }
        self.plant_weapon = Some(handle);
        self.arming = Some(TimedAction {
            task,
            handle,
            tick: s2sdk::GetGameTickCount(),
            kit: false,
        });
    }

    pub(crate) fn is_carrier_chicken(&self, handle: i32) -> bool {
        self.planted
            .into_iter()
            .chain(self.completed_chicken)
            .any(|bomb| bomb.chicken == Some(handle))
            || self.retiring.contains(&handle)
            || self.pending_actions.values().any(|action| action.cleanup_chicken() == Some(handle))
    }

    pub(crate) fn take_chicken_model_scale_candidate(&mut self) -> Option<(i32, i32, WorldScalePolicy)> {
        self.newly_created_chicken_scale.take()
    }

    pub fn take_native_model_scale_candidate(&mut self) -> Option<i32> {
        self.newly_planted_native_scale.take()
    }

    pub fn take_native_model_scale_restores(&mut self) -> Vec<i32> {
        self.native_model_scale_restores.drain().collect()
    }

    pub fn abort_plant(&mut self) -> Result<(), String> {
        self.pending_plant = None;
        self.arming = None;
        self.before_plant = None;
        self.plant_task = None;
        self.quick_defuse.abort_plant();
        if let Some(handle) = self.plant_weapon.take() {
            return self.restore_properties(|property| property.handle == handle && property.class == C4);
        }
        Ok(())
    }

    pub fn planted(
        &mut self,
        round: RoundGeneration,
        task: Option<PlayerTask>,
        planting_team: i32,
        tick: i32,
        presentation: (BombKind, WorldScalePolicy),
        rng: &mut impl Rng,
    ) -> Result<(), String> {
        let (kind, chicken_scale) = presentation;
        self.arming = None;
        self.plant_weapon = None;
        // A respawn can change the life, but a replacement connection cannot supply the old plant's side.
        let completed_by = task.filter(|task| task.round == round);
        let same_planter = self
            .plant_task
            .is_none_or(|start| completed_by.is_some_and(|end| start.player.same_connection(end.player)));
        let planting_side = PlantingSide::from_team(planting_team).filter(|_| same_planter);
        self.plant_task = self.plant_task.or(completed_by);
        let planter = self.plant_task;
        let selected_wire = self.quick_defuse.take_plant_wire(planter);
        let wire = (kind == BombKind::Native && planting_side.is_some()).then(|| selected_wire.unwrap_or_else(|| WireColor::random(rng)));
        self.pending_plant = Some(PendingPlant {
            round,
            tick,
            planter,
            planting_side,
            kind,
            chicken_scale,
            wire,
        });
        if planting_side.is_none() {
            return Err(format!(
                "bomb_planted completion has unknown planting side: team={planting_team} same_planter={same_planter}"
            ));
        }
        Ok(())
    }

    pub fn select_plant_wire(&mut self, round: RoundGeneration, task: PlayerTask, wire: WireColor) -> Result<(), &'static str> {
        if task.round != round || self.before_plant.is_none() || self.pending_plant.is_some() {
            return Err("wire selection is only available between bomb_beginplant and bomb_planted");
        }
        self.quick_defuse.select_plant_wire(task, wire)
    }

    pub fn is_planting_wire_window(&self, round: RoundGeneration, task: PlayerTask) -> bool {
        task.round == round && self.before_plant.is_some() && self.pending_plant.is_none() && self.quick_defuse.planter == Some(task)
    }

    pub fn begin_quick_defuse(&mut self, round: RoundGeneration, task: PlayerTask, kit: bool) -> bool {
        let Some(planted) = self
            .planted
            .filter(|bomb| bomb.round == round && bomb.kind == BombKind::Native && s2sdk::IsValidEntHandle(bomb.handle))
        else {
            self.quick_defuse.abort_defuse();
            return false;
        };
        self.quick_defuse.begin_defuse(
            task,
            round,
            planted.handle,
            kit,
            self.wire_policy(round, planted.handle) == WirePolicy::Allowed,
        )
    }

    pub fn abort_quick_defuse(&mut self) {
        self.quick_defuse.abort_defuse();
    }

    pub fn abandon_quick_defuse_player(&mut self, slot: i32) {
        self.quick_defuse.abandon_player(slot);
    }

    pub fn quick_defuser_slot(&self) -> Option<i32> {
        self.quick_defuse.defuser.map(|defuser| defuser.task.player.slot)
    }

    pub fn quick_cut(&mut self, request: QuickCutRequest, players: &PlayerTracker, rng: &mut impl Rng) -> Result<QuickCutOutcome, WireCommandError> {
        let QuickCutRequest {
            round,
            live,
            task,
            team,
            wire,
        } = request;
        let Some(bomb) = self
            .planted
            .filter(|bomb| bomb.round == round && bomb.kind == BombKind::Native && s2sdk::IsValidEntHandle(bomb.handle))
        else {
            return Err(WireCommandError::Rejected("QuickDefuse requires a tracked native planted C4"));
        };
        match self.wire_policy(round, bomb.handle) {
            WirePolicy::Forbidden => return Err(WireCommandError::Rejected("QuickDefuse is only available on T-planted C4")),
            WirePolicy::Unknown => return Err(WireCommandError::Rejected("planted C4 side is not known")),
            WirePolicy::Untracked => return Err(WireCommandError::Rejected("QuickDefuse requires the exact tracked C4")),
            WirePolicy::Allowed => {}
        }
        if !valid_player(task, round, players) || live.slot != task.player.slot || live.pawn_handle as u32 != task.player.pawn_handle || team != 3 {
            return Err(WireCommandError::Rejected("QuickDefuse requires the current live CT defuser"));
        }
        let pointer = s2sdk::EntHandleToEntPointer(bomb.handle);
        let being_defused = integer(bomb.handle, PLANTED, "m_bBeingDefused") != 0;
        let defuser = s2sdk::GetEntSchemaEnt2(pointer, &Str::from_str(PLANTED), &Str::from_str("m_hBombDefuser"), 0) as u32;
        let schema_allows_defuse = integer(bomb.handle, PLANTED, "m_bBombTicking") != 0
            && integer(bomb.handle, PLANTED, "m_bBombDefused") == 0
            && integer(bomb.handle, PLANTED, "m_bCannotBeDefused") == 0;
        let outcome = self
            .quick_defuse
            .cut(
                QuickCutAttempt {
                    task,
                    round,
                    handle: bomb.handle,
                    live_pawn: live.pawn_handle as u32,
                    allowed: schema_allows_defuse,
                    defuser_matches: being_defused && defuser == live.pawn_handle as u32,
                    wire,
                },
                rng,
            )
            .map_err(WireCommandError::Rejected)?;

        // A QuickDefuse result owns its native deadline. Do not let a pending configured
        // defuse update replace it, and never restore the outcome timer during cleanup.
        self.defusing = None;
        let (field, value) = quick_cut_deadline(outcome);
        set_float(bomb.handle, PLANTED, field, value).map_err(|error| WireCommandError::Fault(Fault::mechanism(Mechanism::BombTiming, error)))?;
        self.properties
            .retain(|property| !(property.handle == bomb.handle && property.class == PLANTED && property.field == field));
        self.restore_properties(|property| is_defuse_property(property, bomb.handle, live.pawn_handle))
            .map_err(|error| WireCommandError::Fault(Fault::mechanism(Mechanism::BombTiming, error)))?;
        Ok(outcome)
    }

    fn take_installation(&mut self, round: RoundGeneration, handles: &[i32]) -> Result<Option<i32>, String> {
        let (generation, before) = self.before_plant.as_ref().ok_or("bomb_planted without a tracked installation")?;
        if *generation != round {
            return Err("bomb_planted installation belongs to another round".into());
        }
        let candidates = handles.iter().copied().filter(|handle| !before.contains(handle)).collect::<Vec<_>>();
        if candidates.is_empty() {
            // The completion event and the new entity need not arrive on the same update.
            return Ok(None);
        }
        let handle = unique_new_bomb(&candidates)?;
        self.before_plant = None;
        Ok(Some(handle))
    }

    pub fn begin_defuse(&mut self, task: PlayerTask, kit: bool) -> Result<(), String> {
        self.abort_defuse()?;
        if let Some(planted) = self.planted.filter(|planted| planted.round == task.round) {
            self.defusing = Some(DefuseAction {
                action: TimedAction {
                    task,
                    handle: planted.handle,
                    tick: s2sdk::GetGameTickCount(),
                    kit,
                },
                apply_pending: true,
            });
        }
        Ok(())
    }

    pub fn abort_defuse(&mut self) -> Result<(), String> {
        if let Some(defuse) = self.defusing.as_ref() {
            let action = defuse.action;
            self.restore_properties(|property| is_defuse_property(property, action.handle, action.task.player.pawn_handle as i32))?;
            self.defusing = None;
        }
        Ok(())
    }

    pub fn update(
        &mut self,
        settings: Option<&BombSettings>,
        bounce_available: bool,
        round: RoundGeneration,
        players: &PlayerTracker,
        rng: &mut impl Rng,
    ) -> Result<(), Fault> {
        self.exploded.retain(|handle| s2sdk::IsValidEntHandle(*handle));
        self.retire_finished_entities();
        self.release_chicken_use_blocks(|handle| !s2sdk::IsValidEntHandle(handle))?;
        if self
            .applied_fuse
            .as_ref()
            .is_some_and(|fuse| fuse.held_after_round && !fuse.remains_defusable())
        {
            self.release_round_end_fuse();
        }
        if self.cleanup_requested {
            self.queue_cleanup();
            return Ok(());
        }
        if self.display_until_prestart {
            if let Some(bomb) = self.planted.filter(|bomb| bomb.round == round || self.display_generation == Some(round)) {
                match bomb.kind {
                    BombKind::Chicken
                        if bomb.chicken.is_none()
                            && !bomb.spawn_pending
                            && !self.completed_chicken.is_some_and(|completed| completed.handle == bomb.handle) =>
                    {
                        self.queue(ActionKind::SpawnChicken { round, bomb: bomb.handle });
                        self.planted.as_mut().expect("planted bomb exists").spawn_pending = true;
                    }
                    BombKind::Carry => self.update_carry_placement(bomb, round, players),
                    _ => {}
                }
            }
            return Ok(());
        }
        if settings.is_none() {
            self.arming = None;
            self.plant_weapon = None;
            self.abort_defuse().map_err(|error| Fault::round(error).context("bomb defuse cleanup"))?;
        }

        let tick = s2sdk::GetGameTickCount();
        let now = s2sdk::GetGameTime();
        if let (Some(action), Some(settings)) = (self.arming.as_ref(), settings)
            && tick > action.tick
        {
            let action = self.arming.take().expect("arming action exists");
            if valid_player(action.task, round, players)
                && s2sdk::IsValidEntHandle(action.handle)
                && s2sdk::GetClientActiveWeapon(action.task.player.slot) == action.handle
                && integer(action.handle, C4, "m_bStartedArming") != 0
            {
                let duration = self.plant_duration(settings.plant_time, action.task, players, rng);
                self.write_property(action.handle, C4, "m_fArmedTime", PropertyValue::Float(now + duration))?;
            }
        }

        let mut unmatched = None;
        if let Some(pending) = self.pending_plant {
            let last_tick = pending.tick.saturating_add(PLANT_ENTITY_WINDOW_TICKS);
            let handle = if pending.round != round {
                self.abort_plant().map_err(Fault::round)?;
                None
            } else if tick <= pending.tick {
                None
            } else {
                let handle = if tick <= last_tick {
                    self.take_installation(
                        round,
                        &entity_handles("planted_c4")
                            .into_iter()
                            .filter(|&handle| crate::game::live_entity_pointer(handle).is_some())
                            .collect::<Vec<_>>(),
                    )
                    .map_err(Fault::round)?
                } else {
                    None
                };
                if handle.is_none() && tick >= last_tick {
                    self.abort_plant().map_err(Fault::round)?;
                    unmatched = Some(Fault::operation(
                        "bomb_tracking.installation",
                        format!(
                            "no matching planted C4: completion_tick={} last_tick={last_tick} planter={:?}",
                            pending.tick, pending.planter
                        ),
                    ));
                }
                handle
            };
            if let Some(handle) = handle {
                self.pending_plant = None;
                let planting_side = pending
                    .planting_side
                    .ok_or_else(|| Fault::round("bomb_planted completion has unknown planting side"))?;
                if self.planted.is_some() || self.completed_chicken.is_some() {
                    return Err(Fault::round(format!("handle={handle}: second authoritative planted bomb refused")));
                }
                self.planted = Some(Planted {
                    handle,
                    round,
                    kind: pending.kind,
                    chicken_scale: pending.chicken_scale,
                    planter: pending.planter,
                    planting_side: Some(planting_side),
                    chicken: None,
                    proxy: None,
                    placement: None,
                    spawn_pending: false,
                    placement_pending: false,
                    cleanup_pending: false,
                });
                self.newly_planted_native_scale = native_model_scale_candidate(pending.kind, handle);
                self.quick_defuse.planted(round, pending.kind, handle, pending.wire);
                self.plant_task = None;
                self.plant_weapon = None;
                if let Some(settings) = settings {
                    let timing = plant_timing(Some(settings), now).expect("settings provide plant timing");
                    self.write_property(handle, PLANTED, "m_flTimerLength", PropertyValue::Float(timing.timer_length))?;
                    self.write_property(handle, PLANTED, "m_flC4Blow", PropertyValue::Float(timing.blow_time))?;
                    self.applied_fuse = Some(AppliedFuse {
                        handle,
                        timing,
                        held_after_round: false,
                    });
                    if settings.kind == BombKind::Carry {
                        // The native weapon supplies view/world models; keep the ticking C4 for effects and rules only.
                        self.write_property(
                            handle,
                            "CBaseEntity",
                            "m_fEffects",
                            PropertyValue::Integer(integer(handle, "CBaseEntity", "m_fEffects") | 32),
                        )?;
                    }
                    crate::logging::emit!(Info, "c4", "planted bomb={handle} kind={:?} deadline={}", settings.kind, timing.blow_time);
                }
            }
        }

        if let Some(action) = self.defusing.as_mut().and_then(|defuse| defuse.take_due(tick))
            && let Some(duration) = if self.instant_carrier_drop == Some((round, action.handle)) {
                Some(0.0)
            } else {
                defuse_duration(settings, action.kit)
            }
            && valid_player(action.task, round, players)
            && s2sdk::IsValidEntHandle(action.handle)
            && integer(action.handle, PLANTED, "m_bBeingDefused") != 0
            && s2sdk::GetEntSchemaEnt2(
                s2sdk::EntHandleToEntPointer(action.handle),
                &Str::from_str(PLANTED),
                &Str::from_str("m_hBombDefuser"),
                0,
            ) as u32
                == action.task.player.pawn_handle
        {
            self.write_property(action.handle, PLANTED, "m_flDefuseLength", PropertyValue::Float(duration))?;
            self.write_property(action.handle, PLANTED, "m_flDefuseCountDown", PropertyValue::Float(now + duration))?;
            if let Some(player) = LivePlayer::resolve(action.task.player.slot)
                && player.pawn_handle as u32 == action.task.player.pawn_handle
            {
                let seconds = duration.ceil().clamp(0.0, i32::MAX as f32) as i64;
                self.write_property(
                    player.pawn_handle,
                    "CCSPlayerPawn",
                    "m_iProgressBarDuration",
                    PropertyValue::Integer(seconds),
                )?;
                self.write_property(player.pawn_handle, "CCSPlayerPawn", "m_flProgressBarStartTime", PropertyValue::Float(now))?;
            }
        }

        if let Some(bomb) = self.planted
            && (bomb.round != round
                || !s2sdk::IsValidEntHandle(bomb.handle)
                || integer(bomb.handle, PLANTED, "m_bBombTicking") == 0
                || integer(bomb.handle, PLANTED, "m_bBombDefused") != 0)
        {
            self.queue_native_model_scale_restore(bomb);
            self.release_completed_defuse();
            self.keep_defused_chicken()
                .map_err(|error| Fault::mechanism(Mechanism::ChickenBomb, error).context(format!("bomb={}", bomb.handle)))?;
            self.defusing = None;
            self.quick_defuse.clear();
            let is_defused = s2sdk::IsValidEntHandle(bomb.handle) && integer(bomb.handle, PLANTED, "m_bBombDefused") != 0;
            let is_special = should_keep_special_display(bomb.kind, is_defused);
            let restore = if is_special {
                self.restore_properties(|property| {
                    property.class == "CCSPlayerPawn" && matches!(property.field, "m_iProgressBarDuration" | "m_flProgressBarStartTime")
                })
            } else {
                self.restore_properties(|property| is_finished_bomb_property(property, bomb.handle))
            };
            if is_special {
                self.enter_round_end_display(bomb, round);
                return restore.map_err(|error| Fault::round(error).context(format!("bomb={} display cleanup", bomb.handle)));
            }
            self.cleanup_requested = true;
            self.queue_cleanup();
            return restore.map_err(|error| Fault::round(error).context(format!("bomb={} cleanup", bomb.handle)));
        }

        if settings.is_some()
            && let Some(bomb) = self.planted.filter(|bomb| bomb.round == round)
        {
            match bomb.kind {
                BombKind::Chicken if !bomb.spawn_pending && bomb.chicken.is_none() => {
                    self.queue(ActionKind::SpawnChicken { round, bomb: bomb.handle });
                    self.planted.as_mut().expect("planted bomb exists").spawn_pending = true;
                }
                BombKind::Carry => self.update_carry_placement(bomb, round, players),
                _ => {}
            }
        }
        if should_bounce_dropped_c4(settings.map(|settings| settings.bounce), bounce_available) {
            self.update_bounce(now, rng);
        } else {
            self.bouncing.clear();
        }
        unmatched.map_or(Ok(()), Err)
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
                self.planted.as_mut().expect("planted bomb exists").spawn_pending = true;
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
            self.planted.as_mut().expect("planted bomb exists").placement_pending = true;
        }
    }

    fn update_bounce(&mut self, now: f32, rng: &mut impl Rng) {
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
                let velocity = Vec3 {
                    x: rng.random_range(-360.0..=360.0),
                    y: rng.random_range(-360.0..=360.0),
                    z: rng.random_range(300.0..=360.0),
                };
                s2sdk::SetEntityAbsVelocity(handle, &velocity);
                *due = now + 1.0;
            }
        }
    }

    fn is_tracked_carry_proxy(&self, handle: i32) -> bool {
        self.planted
            .is_some_and(|bomb| bomb.kind == BombKind::Carry && bomb.proxy == Some(handle))
            || self
                .completed_chicken
                .is_some_and(|bomb| bomb.kind == BombKind::Carry && bomb.proxy == Some(handle))
            || self.retiring.contains(&handle)
            || self.pending_actions.values().any(|action| match action.kind {
                ActionKind::PlaceCarry { proxy, .. } => proxy == handle,
                ActionKind::Cleanup { proxy: Some(proxy), .. } => proxy == handle,
                ActionKind::RemoveEntity { handle: removing } => removing == handle,
                _ => false,
            })
    }

    fn write_property(&mut self, handle: i32, class: &'static str, field: &'static str, value: PropertyValue) -> Result<(), Fault> {
        if !self
            .properties
            .iter()
            .any(|property| property.handle == handle && property.class == class && property.field == field)
        {
            let previous = match value {
                PropertyValue::Float(_) => PropertyValue::Float(float(handle, class, field)),
                PropertyValue::Integer(_) => PropertyValue::Integer(integer(handle, class, field)),
            };
            self.properties.push(OwnedProperty {
                handle,
                class,
                field,
                previous,
            });
        }
        match value {
            PropertyValue::Float(value) => set_float(handle, class, field, value),
            PropertyValue::Integer(value) => set_integer(handle, class, field, value),
        }
        .map_err(|error| {
            Fault::mechanism(
                if field == "m_fEffects" {
                    Mechanism::CarryBomb
                } else {
                    Mechanism::BombTiming
                },
                error,
            )
        })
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

    fn release_completed_defuse(&mut self) {
        let Some(bomb) = self.planted else { return };
        if self.properties.is_empty() || !s2sdk::IsValidEntHandle(bomb.handle) || integer(bomb.handle, PLANTED, "m_bBombDefused") == 0 {
            return;
        }
        let pawn = self
            .defusing
            .as_ref()
            .filter(|defuse| defuse.action.handle == bomb.handle && defuse.action.task.round == bomb.round)
            .map(|defuse| defuse.action.task.player.pawn_handle as i32);
        // Native completion consumes these snapshots; replaying them revives the HUD and hidden Carry model.
        self.properties
            .retain(|property| !is_consumed_defuse_property(property, bomb.handle, pawn));
    }

    fn keep_defused_chicken(&mut self) -> Result<(), String> {
        let Some(bomb) = self
            .planted
            .filter(|bomb| bomb.kind == BombKind::Chicken && bomb.chicken.is_some() && !bomb.spawn_pending && !bomb.cleanup_pending)
        else {
            return Ok(());
        };
        if !s2sdk::IsValidEntHandle(bomb.handle) || integer(bomb.handle, PLANTED, "m_bBombDefused") == 0 {
            return Ok(());
        }
        // The native defused C4 remains until round cleanup; hide it without retiring its chicken.
        set_integer(
            bomb.handle,
            "CBaseEntity",
            "m_fEffects",
            integer(bomb.handle, "CBaseEntity", "m_fEffects") | 32,
        )?;
        self.completed_chicken = Some(bomb);
        self.planted.as_mut().expect("planted bomb exists").chicken = None;
        Ok(())
    }

    fn retire_completed_chicken(&mut self, valid: impl Fn(i32) -> bool) {
        let Some(bomb) = self.completed_chicken else { return };
        if bomb.chicken.is_some_and(valid) {
            self.queue(ActionKind::Cleanup {
                round: bomb.round,
                bomb: bomb.handle,
                chicken: bomb.chicken,
                proxy: None,
            });
        }
        self.completed_chicken = None;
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

    fn queue_cleanup(&mut self) {
        let action = {
            let Some(bomb) = self.planted.as_mut() else {
                self.cleanup_requested = false;
                return;
            };
            if bomb.cleanup_pending || (bomb.spawn_pending && bomb.chicken.is_none() && bomb.proxy.is_none()) {
                return;
            }
            bomb.cleanup_pending = true;
            ActionKind::Cleanup {
                round: bomb.round,
                bomb: bomb.handle,
                chicken: bomb.chicken,
                proxy: bomb.proxy,
            }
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
            ActionKind::SpawnChicken { round: action_round, bomb } => self.planted.is_some_and(|planted| {
                action_round == round
                    && self.tracks_planted_round(planted.round, action_round)
                    && planted.handle == bomb
                    && planted.kind == BombKind::Chicken
                    && planted.chicken.is_none()
                    && planted.spawn_pending
                    && !self.cleanup_requested
            }),
            ActionKind::SpawnProxy {
                round: action_round,
                bomb,
                carrier,
            } => self.planted.is_some_and(|planted| {
                action_round == round
                    && self.tracks_planted_round(planted.round, action_round)
                    && planted.handle == bomb
                    && planted.kind == BombKind::Carry
                    && planted.proxy.is_none()
                    && planted.spawn_pending
                    && !self.cleanup_requested
                    && valid_player(carrier, action_round, players)
            }),
            ActionKind::PlaceCarry {
                round: action_round,
                bomb,
                proxy,
                ..
            } => self.planted.is_some_and(|planted| {
                action_round == round
                    && self.tracks_planted_round(planted.round, action_round)
                    && planted.handle == bomb
                    && planted.kind == BombKind::Carry
                    && planted.proxy == Some(proxy)
                    && planted.placement_pending
                    && !self.cleanup_requested
            }),
            ActionKind::Cleanup { .. } => !self.display_until_prestart,
            ActionKind::RemoveEntity { handle } => self.retiring.contains(&handle) && self.retiring_pending.contains(&handle),
        }
    }

    fn tracks_planted_round(&self, planted_round: RoundGeneration, action_round: RoundGeneration) -> bool {
        planted_round == action_round || self.display_generation == Some(action_round)
    }

    fn tracked_planted_mut(&mut self, action_round: RoundGeneration, bomb: i32) -> Option<&mut Planted> {
        let display_generation = self.display_generation;
        self.planted
            .as_mut()
            .filter(|planted| planted.handle == bomb && (planted.round == action_round || display_generation == Some(action_round)))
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
                if let Some(planted) = self.tracked_planted_mut(round, bomb) {
                    planted.spawn_pending = false;
                }
            }
            ActionKind::PlaceCarry { round, bomb, .. } => {
                if let Some(planted) = self.tracked_planted_mut(round, bomb) {
                    planted.placement_pending = false;
                }
            }
            ActionKind::Cleanup { round, bomb, .. } => {
                if let Some(planted) = self.planted.as_mut().filter(|planted| planted.round == round && planted.handle == bomb) {
                    planted.cleanup_pending = false;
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
                if let Some(planted) = self.tracked_planted_mut(round, bomb).filter(|planted| planted.kind == BombKind::Chicken) {
                    planted.chicken = Some(chicken);
                    planted.spawn_pending = false;
                    let scale = planted.chicken_scale;
                    if accept_business && !self.cleanup_requested && creation_error.is_none() {
                        self.newly_created_chicken_scale = Some((bomb, chicken, scale));
                    }
                    if self.cleanup_requested || (!accept_business && !self.display_until_prestart) || creation_error.is_some() {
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
                if let Some(planted) = self.tracked_planted_mut(round, bomb).filter(|planted| planted.kind == BombKind::Carry) {
                    planted.proxy = Some(proxy);
                    planted.placement = Some(CarryPlacement {
                        player: None,
                        pose: CarryPose::World,
                    });
                    planted.spawn_pending = false;
                    if self.cleanup_requested || (!accept_business && !self.display_until_prestart) || creation_error.is_some() {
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
                let cleanup_requested = self.cleanup_requested;
                let mut planted_empty = false;
                if let Some(planted) = self.tracked_planted_mut(round, bomb) {
                    if planted.chicken == chicken {
                        planted.chicken = None;
                    }
                    if planted.proxy == proxy {
                        planted.proxy = None;
                    }
                    planted.cleanup_pending = false;
                    planted_empty = cleanup_requested && planted.chicken.is_none() && planted.proxy.is_none() && !planted.spawn_pending;
                }
                if planted_empty {
                    self.planted = None;
                    self.quick_defuse.clear();
                    self.cleanup_requested = false;
                    self.display_generation = None;
                }
                Ok(())
            }
            (ActionKind::SpawnChicken { round, bomb } | ActionKind::SpawnProxy { round, bomb, .. }, Err(error)) => {
                if let Some(planted) = self.tracked_planted_mut(round, bomb) {
                    planted.spawn_pending = false;
                }
                Err(error)
            }
            (ActionKind::PlaceCarry { round, bomb, .. }, Err(error)) => {
                if let Some(planted) = self.tracked_planted_mut(round, bomb) {
                    planted.placement_pending = false;
                }
                Err(error)
            }
            (ActionKind::Cleanup { .. }, result @ (Ok(ActionResult::ScaleRestorePending) | Err(_))) => {
                self.prestart_retiring.clear();
                if let Some(planted) = self.planted.as_mut() {
                    planted.cleanup_pending = false;
                }
                self.queue(action.kind);
                if let Some(planted) = self.planted.as_mut() {
                    planted.cleanup_pending = true;
                }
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
        if let Some(planted) = self.planted.as_ref().filter(|planted| planted.round == round && planted.handle == bomb) {
            // A cleanup action already in flight cannot be patched; queue a second idempotent pass.
            let cleanup = ActionKind::Cleanup {
                round,
                bomb,
                chicken: chicken.or(planted.chicken),
                proxy: proxy.or(planted.proxy),
            };
            if let Some(planted) = self.planted.as_mut() {
                planted.cleanup_pending = false;
            }
            self.queue(cleanup);
            if let Some(planted) = self.planted.as_mut() {
                planted.cleanup_pending = true;
            }
        }
    }

    pub fn cleanup(&mut self) -> Result<(), String> {
        self.random_plant_times = None;
        self.release_completed_defuse();
        self.retire_completed_chicken(s2sdk::IsValidEntHandle);
        if self.applied_fuse.as_ref().is_some_and(|fuse| fuse.held_after_round) {
            self.release_round_end_fuse();
        }
        self.cleanup_active(false)
    }

    pub fn cleanup_after_round_end(&mut self, display_generation: RoundGeneration) -> Result<(), String> {
        self.random_plant_times = None;
        self.release_completed_defuse();
        if let Some(fuse) = &mut self.applied_fuse {
            if self.planted.is_some_and(|bomb| bomb.handle == fuse.handle) && fuse.remains_defusable() {
                fuse.held_after_round = true;
            } else if fuse.held_after_round || carrier_fuse(fuse.handle).is_none() {
                self.release_round_end_fuse();
            }
        }
        self.keep_defused_chicken()?;
        if let Some(bomb) = self.planted {
            let keep_display = match bomb.kind {
                BombKind::Chicken => true,
                BombKind::Carry => {
                    !s2sdk::IsValidEntHandle(bomb.handle)
                        || should_keep_special_display(bomb.kind, integer(bomb.handle, PLANTED, "m_bBombDefused") != 0)
                }
                BombKind::Native => false,
            };
            if keep_display {
                self.enter_round_end_display(bomb, display_generation);
                return Ok(());
            }
        }
        self.cleanup_active(true)
    }

    fn release_round_end_fuse(&mut self) {
        if let Some(fuse) = self.applied_fuse.take() {
            // Restore only still-owned values on a live bomb. A terminal bomb
            // belongs to the engine; writing an old deadline cannot recover it.
            let restore = fuse.remains_defusable();
            self.properties.retain(|property| {
                fuse.written(property)
                    .is_none_or(|written| restore && (float(fuse.handle, property.class, property.field) - written).abs() <= 0.001)
            });
        }
    }

    fn enter_round_end_display(&mut self, bomb: Planted, display_generation: RoundGeneration) {
        self.display_until_prestart = true;
        self.display_generation = Some(display_generation);
        self.arming = None;
        self.defusing = None;
        self.quick_defuse.clear();
        self.before_plant = None;
        self.plant_task = None;
        self.plant_weapon = None;
        self.pending_plant = None;
        self.pending_explosion = None;
        self.bouncing.clear();

        // A tick may already have observed the native round-end state and
        // queued helper cleanup. Keep those helpers for the display phase.
        self.queued.retain(|action| !matches!(action.kind, ActionKind::Cleanup { .. }));
        self.pending_actions
            .retain(|_, action| !matches!(action.kind, ActionKind::Cleanup { .. }));
        self.cleanup_requested = false;
        if let Some(planted) = self
            .planted
            .as_mut()
            .filter(|planted| planted.handle == bomb.handle && planted.round == bomb.round)
        {
            planted.cleanup_pending = false;
        }
    }

    fn cleanup_active(&mut self, round_end: bool) -> Result<(), String> {
        if let Some(bomb) = self.planted {
            self.queue_native_model_scale_restore(bomb);
        }
        self.pending_explosion = None;
        self.arming = None;
        self.defusing = None;
        self.quick_defuse.clear();
        self.before_plant = None;
        self.plant_task = None;
        self.plant_weapon = None;
        self.pending_plant = None;
        self.newly_planted_native_scale = None;
        self.newly_created_chicken_scale = None;
        self.bouncing.clear();
        self.cleanup_requested = true;
        self.display_until_prestart = false;
        if self.planted.is_none() {
            self.display_generation = None;
        }
        for action in std::mem::take(&mut self.queued) {
            if matches!(action.kind, ActionKind::Cleanup { .. } | ActionKind::RemoveEntity { .. }) {
                self.queued.push(action);
            } else {
                self.action_cancelled(action);
            }
        }
        let held = self.applied_fuse.take();
        let restore = self.restore_properties(|property| {
            !round_end
                || held
                    .as_ref()
                    .is_none_or(|fuse| !fuse.held_after_round || fuse.written(property).is_none())
        });
        self.applied_fuse = held.filter(|fuse| round_end && fuse.held_after_round);
        self.queue_cleanup();
        self.retire_finished_entities();
        restore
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
        self.arming = None;
        self.defusing = None;
        self.quick_defuse.clear();
        self.before_plant = None;
        self.plant_task = None;
        self.plant_weapon = None;
        self.pending_plant = None;
        self.newly_planted_native_scale = None;
        self.newly_created_chicken_scale = None;
        self.native_model_scale_restores.clear();
        self.planted = None;
        self.completed_chicken = None;
        self.display_until_prestart = false;
        self.display_generation = None;
        self.cleanup_requested = false;
        self.bouncing.clear();
        self.retiring.clear();
        self.retiring_pending.clear();
        self.prestart_cleanup = false;
        self.prestart_retiring.clear();
        self.properties.clear();
        self.applied_fuse = None;
        self.queued.clear();
        self.pending_actions.clear();
        self.pending_explosion = None;
        self.exploded.clear();
        self.active_explosion = None;
        released
    }

    pub fn is_clean(&self) -> bool {
        self.planted.is_none()
            && self.completed_chicken.is_none()
            && !self.display_until_prestart
            && self.display_generation.is_none()
            && self.properties.is_empty()
            && self.bouncing.is_empty()
            && self.retiring.is_empty()
            && self.chicken_use_blocks.is_empty()
            && self.arming.is_none()
            && self.defusing.is_none()
            && self.pending_plant.is_none()
            && self.pending_actions.is_empty()
            && self.queued.is_empty()
            && self.retiring_pending.is_empty()
            && !self.prestart_cleanup
            && self.prestart_retiring.is_empty()
            && self.pending_explosion.is_none()
            && self.active_explosion.is_none()
            && !self.cleanup_requested
    }
}

fn valid_player(task: PlayerTask, round: RoundGeneration, players: &PlayerTracker) -> bool {
    LivePlayer::resolve(task.player.slot).is_some_and(|player| players.validates(task, round, player.pawn_handle as u32))
}

fn unique_new_bomb(handles: &[i32]) -> Result<i32, String> {
    match handles {
        [handle] => Ok(*handle),
        _ => Err(format!("expected one new planted bomb, found {}", handles.len())),
    }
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
    let temporary = s2sdk::CreateEntityByName(&Str::from_str("env_explosion"));
    if !s2sdk::IsValidEntHandle(temporary) {
        return (
            temporary,
            Err(Fault::mechanism(Mechanism::MovingBlast, "moving C4 radius explosion creation failed")),
        );
    }
    let result = (|| {
        // Keep the native C4 effect/sound; this entity supplies only position-relative blast damage.
        set_integer(temporary, "CBaseEntity", "m_spawnflags", 4 | 8 | 16 | 32 | 64 | 256 | 512 | 1024)?;
        set_integer(temporary, BLAST, "m_iMagnitude", 500)?;
        set_float(temporary, BLAST, "m_flPlayerDamage", 500.0)?;
        set_integer(temporary, BLAST, "m_iRadiusOverride", 1750)?;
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
            "moving C4 blast bomb={} origin={},{},{} damage=500 radius=1750",
            explosion.bomb,
            explosion.position.x,
            explosion.position.y,
            explosion.position.z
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
    (temporary, result.map_err(|error: String| Fault::mechanism(Mechanism::MovingBlast, error)))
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

pub(crate) fn carrier_death_blast(origin: Vec3) -> Result<(), String> {
    let blast = s2sdk::CreateEntityByName(&Str::from_str("env_explosion"));
    if !s2sdk::IsValidEntHandle(blast) {
        return Err("carrier death explosion creation failed".into());
    }
    let result = (|| {
        set_integer(blast, BLAST, "m_iMagnitude", 100)?;
        set_float(blast, BLAST, "m_flPlayerDamage", 100.0)?;
        set_integer(blast, BLAST, "m_iRadiusOverride", 288)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use funrounds_core::{Capabilities, RoundController};
    use rand::SeedableRng;

    fn quickdefuse_rng() -> rand::rngs::StdRng {
        rand::rngs::StdRng::seed_from_u64(7)
    }

    fn quick_cut_attempt(task: PlayerTask, round: RoundGeneration, handle: i32, allowed: bool, defuser_matches: bool) -> QuickCutAttempt {
        QuickCutAttempt {
            task,
            round,
            handle,
            live_pawn: task.player.pawn_handle,
            allowed,
            defuser_matches,
            wire: WireColor::Green,
        }
    }

    #[test]
    fn legacy_dropped_c4_bounce_defaults_on_without_mode_bomb_settings() {
        assert!(should_bounce_dropped_c4(None, true));
        assert!(should_bounce_dropped_c4(Some(true), true));
        assert!(!should_bounce_dropped_c4(Some(false), true));
        assert!(!should_bounce_dropped_c4(None, false));
    }

    #[test]
    fn c4_bounce_targets_only_valid_unowned_untracked_weapon_entities() {
        assert!(dropped_native_c4("weapon_c4", true, false, false));
        assert!(!dropped_native_c4("weapon_c4", false, false, false));
        assert!(!dropped_native_c4("weapon_c4", true, true, false));
        assert!(!dropped_native_c4("chicken", true, false, false));
        assert!(!dropped_native_c4("planted_c4", true, false, false));
    }

    #[test]
    fn model_scale_candidate_is_limited_to_a_natural_native_plant_and_consumed_once() {
        assert_eq!(native_model_scale_candidate(BombKind::Native, 123), Some(123));
        assert_eq!(native_model_scale_candidate(BombKind::Carry, 124), None);
        assert_eq!(native_model_scale_candidate(BombKind::Chicken, 125), None);

        let mut bombs = Bombs {
            newly_planted_native_scale: Some(123),
            ..Bombs::default()
        };
        assert_eq!(bombs.take_native_model_scale_candidate(), Some(123));
        assert_eq!(bombs.take_native_model_scale_candidate(), None);
        bombs.newly_planted_native_scale = Some(126);
        bombs.begin_round_prestart_cleanup();
        assert_eq!(bombs.take_native_model_scale_candidate(), None);
    }

    #[test]
    fn native_bomb_cleanup_returns_its_exact_handle_for_scale_restore() {
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        for round_end in [false, true] {
            let handle = 0x12340042;
            let mut bombs = Bombs {
                planted: Some(Planted {
                    handle,
                    round,
                    kind: BombKind::Native,
                    chicken_scale: WorldScalePolicy::Legacy,
                    planter: None,
                    planting_side: Some(PlantingSide::Terrorist),
                    chicken: None,
                    proxy: None,
                    placement: None,
                    spawn_pending: false,
                    placement_pending: false,
                    cleanup_pending: false,
                }),
                ..Bombs::default()
            };

            if round_end {
                bombs.cleanup_after_round_end(next_round_generation(round)).unwrap();
            } else {
                bombs.cleanup().unwrap();
            }
            assert_eq!(bombs.take_native_model_scale_restores(), vec![handle]);
            assert!(bombs.take_native_model_scale_restores().is_empty());
        }
    }

    #[test]
    fn ownerless_tracked_carry_proxy_is_not_mistaken_for_an_ordinary_dropped_c4() {
        let (mut bombs, _) = pending_helper(BombKind::Carry);
        let proxy = 0x30042;
        let planted = bombs.planted.as_mut().unwrap();
        planted.proxy = Some(proxy);
        planted.spawn_pending = false;
        planted.placement = Some(CarryPlacement {
            player: None,
            pose: CarryPose::World,
        });

        assert!(bombs.is_tracked_carry_proxy(proxy));
        assert!(!dropped_native_c4("weapon_c4", true, false, bombs.is_tracked_carry_proxy(proxy)));

        bombs.planted = None;
        bombs.queue(ActionKind::RemoveEntity { handle: proxy });
        assert!(bombs.is_tracked_carry_proxy(proxy));
        assert!(!dropped_native_c4("weapon_c4", true, false, bombs.is_tracked_carry_proxy(proxy)));
    }

    fn pending_helper(kind: BombKind) -> (Bombs, Action) {
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let bomb = 0x11223344;
        let mut bombs = Bombs {
            planted: Some(Planted {
                handle: bomb,
                round,
                kind,
                chicken_scale: WorldScalePolicy::Legacy,
                planter: None,
                planting_side: None,
                chicken: None,
                proxy: None,
                placement: None,
                spawn_pending: true,
                placement_pending: false,
                cleanup_pending: false,
            }),
            ..Bombs::default()
        };
        let action = match kind {
            BombKind::Chicken => ActionKind::SpawnChicken { round, bomb },
            BombKind::Carry => {
                let mut players = PlayerTracker::default();
                players.connect(1);
                let player = players.spawn(1, 1, 0x1100).unwrap();
                ActionKind::SpawnProxy {
                    round,
                    bomb,
                    carrier: PlayerTask { player, round },
                }
            }
            _ => unreachable!(),
        };
        bombs.queue(action);
        let action = bombs.take_actions().pop().unwrap();
        (bombs, action)
    }

    #[test]
    fn prestart_removal_readiness_rejects_unconfirmed_cleanup() {
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let bomb = 0x11223344;
        let chicken = 0x22334455;
        let mut bombs = Bombs {
            planted: Some(Planted {
                handle: bomb,
                round,
                kind: BombKind::Chicken,
                chicken_scale: WorldScalePolicy::Legacy,
                planter: None,
                planting_side: None,
                chicken: Some(chicken),
                proxy: None,
                placement: None,
                spawn_pending: false,
                placement_pending: false,
                cleanup_pending: false,
            }),
            ..Bombs::default()
        };
        bombs.begin_round_prestart_cleanup();
        bombs.queue(ActionKind::Cleanup {
            round,
            bomb,
            chicken: Some(chicken),
            proxy: None,
        });
        let cleanup = bombs.take_actions().pop().unwrap();
        let error = Fault::round("helper removal was not confirmed");
        assert_eq!(bombs.action_finished(cleanup, Err(error.clone()), true), Err(error));
        bombs.finish_round_prestart_cleanup();

        assert!(!bombs.prestart_removals_ready());
        assert!(!bombs.is_clean());
    }

    fn next_round_generation(round: RoundGeneration) -> RoundGeneration {
        let mut controller = RoundController::new(None, Capabilities::default()).unwrap();
        assert_eq!(controller.generation(), round);
        controller.reset();
        controller.generation()
    }

    #[test]
    fn partial_chicken_and_proxy_failures_keep_the_bomb_relationship_through_cleanup_retry() {
        for (kind, mechanism) in [(BombKind::Chicken, Mechanism::ChickenBomb), (BombKind::Carry, Mechanism::CarryBomb)] {
            let (mut bombs, spawn) = pending_helper(kind);
            let helper = 0x81002030u32 as i32;
            let fault = Fault::mechanism(mechanism, "helper setup failed after creation");
            assert_eq!(
                bombs.action_finished(
                    spawn,
                    Ok(ActionResult::CreationFailed {
                        created: Some(helper),
                        error: fault.clone(),
                    }),
                    true
                ),
                Err(fault)
            );
            let cleanup = bombs.take_actions().pop().unwrap();
            assert!(matches!(cleanup.kind, ActionKind::Cleanup { bomb: 0x11223344, .. }));
            let planted = bombs.planted.unwrap();
            assert_eq!(planted.chicken.or(planted.proxy), Some(helper));
            bombs.cleanup_requested = true;
            let restore = Fault::round("parent release failed");
            let error = bombs.action_finished(cleanup, Err(restore.clone()), true).unwrap_err();
            assert_eq!(error, restore);
            let caps = Capabilities {
                bomb_tracking: true,
                equipment: true,
                ..Capabilities::default()
            };
            let mut faults = crate::fault::Faults::new(caps);
            assert!(faults.record(&error));
            assert_eq!(faults.recovery, crate::fault::Recovery::Recovering);
            assert!(!faults.finish_cleanup(bombs.is_clean()));
            let retry = bombs.take_actions().pop().unwrap();
            assert_ne!(cleanup.id, retry.id);
            assert_eq!(cleanup.kind, retry.kind);
            bombs.action_finished(cleanup, Ok(ActionResult::Cleaned(Vec::new())), true).unwrap();
            assert_eq!(bombs.planted.unwrap().chicken.or(bombs.planted.unwrap().proxy), Some(helper));
            assert!(bombs.pending_actions.contains_key(&retry.id));
            bombs.action_finished(retry, Ok(ActionResult::Cleaned(Vec::new())), true).unwrap();
            assert!(faults.finish_cleanup(bombs.is_clean()));
            assert_eq!(faults.recovery, crate::fault::Recovery::Ready);
            assert_eq!(faults.capabilities(), caps);
        }
    }

    #[test]
    fn cleanup_waits_for_an_in_flight_creation_and_treats_its_late_error_as_cancellation() {
        let (mut bombs, spawn) = pending_helper(BombKind::Chicken);
        bombs.cleanup().unwrap();
        assert!(bombs.take_actions().is_empty());
        assert!(!bombs.is_clean());
        bombs
            .action_finished(
                spawn,
                Ok(ActionResult::CreationFailed {
                    created: Some(1024),
                    error: Fault::mechanism(Mechanism::ChickenBomb, "old round result"),
                }),
                false,
            )
            .unwrap();
        let cleanup = bombs.take_actions().pop().unwrap();
        assert!(matches!(cleanup.kind, ActionKind::Cleanup { chicken: Some(1024), .. }));
        bombs.action_finished(spawn, Ok(ActionResult::Chicken(2048)), true).unwrap();
        assert_eq!(bombs.planted.unwrap().chicken, Some(1024));
        bombs.action_finished(cleanup, Ok(ActionResult::Cleaned(Vec::new())), true).unwrap();
        assert!(bombs.is_clean());
    }

    #[test]
    fn cancelled_current_bomb_creation_preserves_global_failures_with_or_without_partial_entities() {
        for created in [None, Some(1024)] {
            let (mut bombs, spawn) = pending_helper(BombKind::Carry);
            bombs.cleanup().unwrap();
            let error = Fault::global("unknown ownership during cancelled native call");
            let fault = bombs
                .action_finished(
                    spawn,
                    Ok(ActionResult::CreationFailed {
                        created,
                        error: error.clone(),
                    }),
                    false,
                )
                .err()
                .unwrap();
            assert_eq!(fault, error);
            let mut faults = crate::fault::Faults::new(Capabilities::default());
            faults.record(&fault);
            assert_eq!(faults.recovery, crate::fault::Recovery::Stopped);
            if let Some(handle) = created {
                assert_eq!(bombs.planted.unwrap().proxy, Some(handle));
                assert!(!bombs.is_clean());
            }
        }
    }

    #[test]
    fn old_map_partial_creations_and_explosions_cannot_claim_reused_handles() {
        let (mut bombs, spawn) = pending_helper(BombKind::Carry);
        let explosion = Explosion {
            bomb: 0x11223344,
            map_epoch: bombs.map_epoch,
            round: bombs.planted.unwrap().round,
            position: ZERO,
        };
        bombs.active_explosion = Some(explosion.bomb);
        bombs.discard_map_state().unwrap();
        bombs
            .action_finished(
                spawn,
                Ok(ActionResult::CreationFailed {
                    created: Some(1024),
                    error: Fault::global("old map result"),
                }),
                true,
            )
            .unwrap();
        assert!(!bombs.finish_explosion(explosion, 1024));
        assert!(bombs.is_clean());
    }

    #[test]
    fn moving_explosion_runs_once_and_suppresses_only_its_exact_native_c4() {
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let explosion = Explosion {
            bomb: 0x12340042,
            map_epoch: 0,
            round,
            position: ZERO,
        };
        let mut bombs = Bombs::default();
        bombs.remember_explosion(explosion);
        bombs.remember_explosion(Explosion {
            position: Vec3 { x: 99.0, ..ZERO },
            ..explosion
        });
        assert_eq!(bombs.pending_explosion.unwrap().position.x, 0.0);
        assert!(bombs.blocks_native_explosion(explosion.bomb));
        assert!(!bombs.blocks_native_explosion(0x22340042));
        bombs.active_explosion = Some(explosion.bomb);
        assert!(!bombs.blocks_native_explosion(explosion.bomb));
        bombs.active_explosion = None;
        bombs.pending_explosion = None;
        bombs.remember_explosion(explosion);
        assert!(bombs.pending_explosion.is_none());
        assert!(bombs.blocks_native_explosion(explosion.bomb));
        bombs.discard_map_state().unwrap();
        assert!(!bombs.blocks_native_explosion(explosion.bomb));
        assert!(bombs.is_clean());
    }

    #[test]
    fn active_moving_explosion_survives_round_end_display_until_temporary_is_retired() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _imports = unsafe {
            let previous = PlantImports {
                first: s2sdk::__s2sdk_GetFirstActiveEntity,
                valid: s2sdk::__s2sdk_IsValidEntHandle,
                active: s2sdk::__s2sdk_GetClientActiveWeapon,
                tick: s2sdk::__s2sdk_GetGameTickCount,
            };
            s2sdk::__s2sdk_IsValidEntHandle = Some(plant_handle_valid);
            previous
        };

        let previous_round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let display_round = next_round_generation(previous_round);
        let bomb_handle = 0x12340042;
        let temporary = 0x12340050;
        let explosion = Explosion {
            bomb: bomb_handle,
            map_epoch: 0,
            round: previous_round,
            position: ZERO,
        };
        let planted = Planted {
            handle: bomb_handle,
            round: previous_round,
            kind: BombKind::Carry,
            chicken_scale: WorldScalePolicy::Legacy,
            planter: None,
            planting_side: None,
            chicken: None,
            proxy: Some(0x12340045),
            placement: None,
            spawn_pending: false,
            placement_pending: false,
            cleanup_pending: false,
        };
        let mut bombs = Bombs {
            planted: Some(planted),
            active_explosion: Some(bomb_handle),
            exploded: HashSet::from([bomb_handle]),
            ..Bombs::default()
        };

        bombs.enter_round_end_display(planted, display_round);

        assert!(!bombs.blocks_native_explosion(bomb_handle));
        assert!(bombs.finish_explosion(explosion, temporary));
        assert!(bombs.retiring.contains(&temporary));
        assert!(bombs.active_explosion.is_none());
        assert!(bombs.blocks_native_explosion(bomb_handle));
    }

    #[test]
    fn moving_explosion_does_not_cross_round_generations() {
        let mut controller = RoundController::new(None, Capabilities::default()).unwrap();
        let old_round = controller.generation();
        controller.set_enabled(false);
        let mut bombs = Bombs::default();
        bombs.remember_explosion(Explosion {
            bomb: 0x12340042,
            map_epoch: 0,
            round: old_round,
            position: ZERO,
        });
        assert!(bombs.take_explosion(controller.generation()).is_none());
        assert!(bombs.active_explosion.is_none());
    }

    #[test]
    fn planted_identity_never_selects_an_arbitrary_first_entity() {
        assert_eq!(unique_new_bomb(&[0x12340042]).unwrap(), 0x12340042);
        assert!(unique_new_bomb(&[]).is_err());
        assert!(unique_new_bomb(&[42, 43]).is_err());
    }

    struct PlantImports {
        first: Option<s2sdk::_GetFirstActiveEntity>,
        valid: Option<s2sdk::_IsValidEntHandle>,
        active: Option<s2sdk::_GetClientActiveWeapon>,
        tick: Option<s2sdk::_GetGameTickCount>,
    }

    impl Drop for PlantImports {
        fn drop(&mut self) {
            unsafe {
                s2sdk::__s2sdk_GetFirstActiveEntity = self.first;
                s2sdk::__s2sdk_IsValidEntHandle = self.valid;
                s2sdk::__s2sdk_GetClientActiveWeapon = self.active;
                s2sdk::__s2sdk_GetGameTickCount = self.tick;
            }
        }
    }

    unsafe extern "C" fn no_entity() -> i32 {
        -1
    }

    unsafe extern "C" fn plant_handle_valid(handle: i32) -> bool {
        handle != -1
    }

    unsafe extern "C" fn no_active_weapon(_slot: i32) -> i32 {
        -1
    }

    unsafe extern "C" fn plant_tick() -> i32 {
        10
    }

    #[test]
    fn plant_snapshot_survives_missing_takeover_identity_and_missing_active_c4() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _imports = unsafe {
            let previous = PlantImports {
                first: s2sdk::__s2sdk_GetFirstActiveEntity,
                valid: s2sdk::__s2sdk_IsValidEntHandle,
                active: s2sdk::__s2sdk_GetClientActiveWeapon,
                tick: s2sdk::__s2sdk_GetGameTickCount,
            };
            s2sdk::__s2sdk_GetFirstActiveEntity = Some(no_entity);
            s2sdk::__s2sdk_IsValidEntHandle = Some(plant_handle_valid);
            s2sdk::__s2sdk_GetClientActiveWeapon = Some(no_active_weapon);
            s2sdk::__s2sdk_GetGameTickCount = Some(plant_tick);
            previous
        };
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let mut players = PlayerTracker::default();
        players.connect(1);
        let dead = players.spawn(1, 1, 0x10042).unwrap();
        players.death(1);
        let mut bombs = Bombs::default();
        let mut rng = quickdefuse_rng();
        bombs.begin_plant(round, players.identity(1).map(|player| PlayerTask { round, player }));
        assert!(bombs.arming.is_none());
        assert!(bombs.plant_task.is_none());
        bombs
            .planted(round, None, 2, 10, (BombKind::Native, WorldScalePolicy::Legacy), &mut rng)
            .unwrap();
        let pending = bombs.pending_plant.unwrap();
        assert_eq!(pending.round, round);
        assert_eq!(pending.tick, 10);
        assert_eq!(pending.planting_side, Some(PlantingSide::Terrorist));
        assert!(pending.wire.is_some());
        assert_eq!(bombs.wire_policy(round, 0x20042), WirePolicy::Unknown);
        assert_eq!(bombs.take_installation(round, &[0x20042]).unwrap(), Some(0x20042));

        // Losing/consuming the weapon must not lose the authoritative installation either.
        let task = PlayerTask { round, player: dead };
        bombs.begin_plant(round, Some(task));
        assert!(bombs.arming.is_none());
        assert!(bombs.plant_weapon.is_none());
        let replacement = players.spawn(1, 2, 0x30042).unwrap();
        bombs
            .planted(
                round,
                Some(PlayerTask { round, player: replacement }),
                3,
                10,
                (BombKind::Native, WorldScalePolicy::Legacy),
                &mut rng,
            )
            .unwrap();
        assert_eq!(bombs.plant_task, Some(task));
        assert_eq!(bombs.pending_plant.unwrap().planting_side, Some(PlantingSide::CounterTerrorist));
        assert!(!players.validates(task, round, replacement.pawn_handle));
        assert_eq!(bombs.take_installation(round, &[0x40042]).unwrap(), Some(0x40042));

        bombs.begin_plant(round, None);
        bombs.abort_plant().unwrap();
        assert!(bombs.take_installation(round, &[0x50042]).is_err());
        bombs.begin_plant(round, None);
        bombs.discard_map_state().unwrap();
        assert!(bombs.take_installation(round, &[0x60042]).is_err());
    }

    #[test]
    fn planting_side_is_captured_once_and_survives_takeover_or_disconnect() {
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let mut players = PlayerTracker::default();
        players.connect(1);
        players.connect(2);
        let planter = players.spawn(1, 1, 0x10042).unwrap();
        let bot = players.spawn(2, 1, 0x20042).unwrap();
        let planter_task = PlayerTask { round, player: planter };
        let captured_side = PlantingSide::from_team(3).unwrap();
        let bombs = Bombs {
            planted: Some(Planted {
                handle: 0x30042,
                round,
                kind: BombKind::Native,
                chicken_scale: WorldScalePolicy::Legacy,
                planter: Some(planter_task),
                planting_side: Some(captured_side),
                chicken: None,
                proxy: None,
                placement: None,
                spawn_pending: false,
                placement_pending: false,
                cleanup_pending: false,
            }),
            ..Bombs::default()
        };

        let takeover = players.connection_identity(1).unwrap();
        players.takeover(takeover, bot.pawn_handle).unwrap();
        assert_eq!(bombs.wire_policy(round, 0x30042), WirePolicy::Forbidden);
        players.disconnect(1);
        assert_eq!(bombs.wire_policy(round, 0x30042), WirePolicy::Forbidden);

        assert_eq!(bombs.wire_policy(round, 0x30043), WirePolicy::Untracked);
        let mut other_round = RoundController::new(None, Capabilities::default()).unwrap();
        other_round.reset();
        assert_eq!(bombs.wire_policy(other_round.generation(), 0x30042), WirePolicy::Untracked);
    }

    #[test]
    fn planting_side_classification_and_unknown_wire_policy_are_explicit() {
        assert_eq!(PlantingSide::from_team(2), Some(PlantingSide::Terrorist));
        assert_eq!(PlantingSide::from_team(3), Some(PlantingSide::CounterTerrorist));
        for unknown_team in [0, 1, 4, -1] {
            let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
            let mut bombs = Bombs::default();
            let mut rng = quickdefuse_rng();
            assert!(
                bombs
                    .planted(round, None, unknown_team, 10, (BombKind::Native, WorldScalePolicy::Legacy), &mut rng)
                    .is_err()
            );
            assert_eq!(bombs.pending_plant.unwrap().planting_side, None);
        }

        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let bombs = Bombs {
            planted: Some(Planted {
                handle: 0x30042,
                round,
                kind: BombKind::Native,
                chicken_scale: WorldScalePolicy::Legacy,
                planter: None,
                planting_side: None,
                chicken: None,
                proxy: None,
                placement: None,
                spawn_pending: false,
                placement_pending: false,
                cleanup_pending: false,
            }),
            ..Bombs::default()
        };
        assert_eq!(bombs.wire_policy(round, 0x30042), WirePolicy::Unknown);

        let terrorist_bomb = Bombs {
            planted: Some(Planted {
                handle: 0x30043,
                round,
                kind: BombKind::Native,
                chicken_scale: WorldScalePolicy::Legacy,
                planter: None,
                planting_side: PlantingSide::from_team(2),
                chicken: None,
                proxy: None,
                placement: None,
                spawn_pending: false,
                placement_pending: false,
                cleanup_pending: false,
            }),
            ..Bombs::default()
        };
        assert_eq!(terrorist_bomb.wire_policy(round, 0x30043), WirePolicy::Allowed);
    }

    #[test]
    fn quickdefuse_plant_selection_is_planter_scoped_and_closes_at_completion() {
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let mut players = PlayerTracker::default();
        players.connect(1);
        players.connect(2);
        let planter = PlayerTask {
            round,
            player: players.spawn(1, 1, 0x10042).unwrap(),
        };
        let other = PlayerTask {
            round,
            player: players.spawn(2, 1, 0x20042).unwrap(),
        };
        let mut quick = QuickDefuse::default();
        quick.begin_plant(Some(planter));

        assert!(quick.select_plant_wire(other, WireColor::Blue).is_err());
        quick.select_plant_wire(planter, WireColor::Red).unwrap();
        assert!(quick.select_plant_wire(planter, WireColor::Green).is_err());
        assert_eq!(quick.take_plant_wire(Some(planter)), Some(WireColor::Red));
        assert_eq!(quick.take_plant_wire(Some(planter)), None);
        quick.planted(round, BombKind::Native, 0x30042, Some(WireColor::Red));
        assert!(quick.select_plant_wire(planter, WireColor::Blue).is_err());
        assert_eq!(quick.bomb.unwrap().wire, WireColor::Red);

        let colors = (0..4u8).map(WireColor::from_index).collect::<Vec<_>>();
        assert_eq!(colors, [WireColor::Blue, WireColor::Yellow, WireColor::Red, WireColor::Green]);
    }

    #[test]
    fn quickdefuse_respects_forbidden_special_unknown_and_exact_defuser_state() {
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let mut players = PlayerTracker::default();
        players.connect(1);
        players.connect(2);
        let first = PlayerTask {
            round,
            player: players.spawn(1, 1, 0x10042).unwrap(),
        };
        let second = PlayerTask {
            round,
            player: players.spawn(2, 1, 0x20042).unwrap(),
        };
        let mut quick = QuickDefuse::default();

        quick.planted(round, BombKind::Chicken, 0x30042, None);
        assert!(!quick.begin_defuse(first, round, 0x30042, false, true));
        quick.planted(round, BombKind::Carry, 0x30042, None);
        assert!(!quick.begin_defuse(first, round, 0x30042, false, true));
        quick.planted(round, BombKind::Native, 0x30042, None);
        assert!(!quick.begin_defuse(first, round, 0x30042, false, true));

        quick.planted(round, BombKind::Native, 0x30042, Some(WireColor::Green));
        assert!(!quick.begin_defuse(first, round, 0x30042, false, false));
        assert!(quick.defuser.is_none());
        assert!(quick.begin_defuse(first, round, 0x30042, true, true));
        quick.abort_defuse();
        assert!(!quick.bomb.unwrap().cut_consumed);
        assert!(quick.begin_defuse(second, round, 0x30042, true, true));

        let mut rng = quickdefuse_rng();
        assert!(quick.cut(quick_cut_attempt(second, round, 0x30043, true, true), &mut rng).is_err());
        assert!(!quick.bomb.unwrap().cut_consumed);
        assert!(quick.cut(quick_cut_attempt(second, round, 0x30042, true, false), &mut rng).is_err());
        assert!(!quick.bomb.unwrap().cut_consumed);
        let result = quick.cut(quick_cut_attempt(second, round, 0x30042, true, true), &mut rng).unwrap();
        assert_eq!(result, QuickCutOutcome::Defused);
        assert!(quick.bomb.unwrap().cut_consumed);
        assert!(!quick.begin_defuse(first, round, 0x30042, true, true));
        assert!(quick.cut(quick_cut_attempt(second, round, 0x30042, true, true), &mut rng).is_err());

        let mut other_round = RoundController::new(None, Capabilities::default()).unwrap();
        other_round.reset();
        assert!(!quick.begin_defuse(
            PlayerTask {
                round: other_round.generation(),
                player: second.player,
            },
            other_round.generation(),
            0x30042,
            true,
            true,
        ));
    }

    #[test]
    fn quickdefuse_wrong_wire_always_explodes_and_correct_no_kit_is_exactly_half() {
        for color in [WireColor::Blue, WireColor::Yellow, WireColor::Red, WireColor::Green] {
            let different = WireColor::from_index((0..4u8).find(|index| WireColor::from_index(*index) != color).unwrap());
            assert_eq!(quick_cut_outcome(color, different, true, true), QuickCutOutcome::Exploded);
            assert_eq!(quick_cut_outcome(color, different, false, true), QuickCutOutcome::Exploded);
            assert_eq!(quick_cut_outcome(color, color, true, false), QuickCutOutcome::Defused);
            assert_eq!(quick_cut_outcome(color, color, false, false), QuickCutOutcome::Exploded);
            assert_eq!(quick_cut_outcome(color, color, false, true), QuickCutOutcome::Defused);
        }
        assert_eq!(quick_cut_deadline(QuickCutOutcome::Defused), ("m_flDefuseCountDown", 1.0));
        assert_eq!(quick_cut_deadline(QuickCutOutcome::Exploded), ("m_flC4Blow", 1.0));
    }

    #[test]
    fn missing_timing_configuration_never_produces_plant_or_defuse_overrides() {
        let settings = BombSettings::default();
        assert_eq!(plant_timing(None, 100.0), None);
        assert_eq!(defuse_duration(None, false), None);
        assert_eq!(defuse_duration(None, true), None);
        assert_eq!(
            plant_timing(Some(&settings), 100.0),
            Some(PlantTiming {
                timer_length: 45.0,
                blow_time: 145.0
            })
        );
        assert_eq!(defuse_duration(Some(&settings), false), Some(10.0));
        assert_eq!(defuse_duration(Some(&settings), true), Some(5.0));
    }

    #[test]
    fn random_plant_duration_survives_abort_and_respawn_but_not_reconnect_or_next_round() {
        use rand::{SeedableRng, rngs::StdRng};

        let mut rounds = RoundController::new(None, Capabilities::default()).unwrap();
        let round = rounds.generation();
        let mut players = PlayerTracker::default();
        let mut bombs = Bombs::default();
        let mut rng = StdRng::seed_from_u64(45);
        let mut expected = StdRng::seed_from_u64(45);
        for slot in [1, 2] {
            assert!(players.connect(slot));
        }
        bombs.seed_random_plant_times(round, [1, 2].into_iter().filter_map(|slot| players.connection_identity(slot)), &mut rng);
        let first = PlantTime::Random.sample(&mut expected);
        let second = PlantTime::Random.sample(&mut expected);
        let a = PlayerTask {
            round,
            player: players.spawn(1, 1, 0x30014).unwrap(),
        };
        let b = PlayerTask {
            round,
            player: players.spawn(2, 1, 0x30015).unwrap(),
        };
        assert_eq!(bombs.plant_duration(PlantTime::Random, a, &players, &mut rng), first);
        assert_eq!(bombs.plant_duration(PlantTime::Random, b, &players, &mut rng), second);
        bombs.abort_plant().unwrap();
        assert_eq!(bombs.plant_duration(PlantTime::Random, a, &players, &mut rng), first);
        assert!(players.death(1));
        let a = PlayerTask {
            round,
            player: players.spawn(1, 2, 0x40014).unwrap(),
        };
        assert_eq!(bombs.plant_duration(PlantTime::Random, a, &players, &mut rng), first);
        assert!(players.disconnect(1));
        assert!(players.connect(1));
        let a = PlayerTask {
            round,
            player: players.spawn(1, 3, 0x50014).unwrap(),
        };
        assert_eq!(
            bombs.plant_duration(PlantTime::Random, a, &players, &mut rng),
            PlantTime::Random.sample(&mut expected)
        );
        rounds.reset();
        let next = PlayerTask {
            round: rounds.generation(),
            ..a
        };
        assert_eq!(bombs.plant_duration(PlantTime::Seconds(0.0), next, &players, &mut rng), 0.0);
        assert_eq!(
            bombs.plant_duration(PlantTime::Random, next, &players, &mut rng),
            PlantTime::Random.sample(&mut expected)
        );
        assert_eq!(
            rng.next_u64(),
            expected.next_u64(),
            "retries and fixed durations must not consume random draws"
        );
    }

    const UPDATE_TEST_BOMB: i32 = 0x30042;
    static UPDATE_TEST_SCHEMA: std::sync::Mutex<Vec<(String, String, i64)>> = std::sync::Mutex::new(Vec::new());
    static UPDATE_TEST_WRITES: std::sync::Mutex<Vec<(String, String, i64)>> = std::sync::Mutex::new(Vec::new());

    struct BombUpdateImports {
        first: Option<s2sdk::_GetFirstActiveEntity>,
        next: Option<s2sdk::_GetNextActiveEntity>,
        valid: Option<s2sdk::_IsValidEntHandle>,
        classname: Option<s2sdk::_GetEntityClassname>,
        to_pointer: Option<s2sdk::_EntHandleToEntPointer>,
        to_handle: Option<s2sdk::_EntPointerToEntHandle>,
        get_schema: Option<s2sdk::_GetEntSchema2>,
        set_schema: Option<s2sdk::_SetEntSchema2>,
        tick: Option<s2sdk::_GetGameTickCount>,
        time: Option<s2sdk::_GetGameTime>,
        get_float: Option<s2sdk::_GetEntSchemaFloat2>,
        set_float: Option<s2sdk::_SetEntSchemaFloat2>,
        print: Option<s2sdk::_PrintToServer>,
    }

    impl Drop for BombUpdateImports {
        fn drop(&mut self) {
            unsafe {
                s2sdk::__s2sdk_GetFirstActiveEntity = self.first;
                s2sdk::__s2sdk_GetNextActiveEntity = self.next;
                s2sdk::__s2sdk_IsValidEntHandle = self.valid;
                s2sdk::__s2sdk_GetEntityClassname = self.classname;
                s2sdk::__s2sdk_EntHandleToEntPointer = self.to_pointer;
                s2sdk::__s2sdk_EntPointerToEntHandle = self.to_handle;
                s2sdk::__s2sdk_GetEntSchema2 = self.get_schema;
                s2sdk::__s2sdk_SetEntSchema2 = self.set_schema;
                s2sdk::__s2sdk_GetGameTickCount = self.tick;
                s2sdk::__s2sdk_GetGameTime = self.time;
                s2sdk::__s2sdk_GetEntSchemaFloat2 = self.get_float;
                s2sdk::__s2sdk_SetEntSchemaFloat2 = self.set_float;
                s2sdk::__s2sdk_PrintToServer = self.print;
            }
        }
    }

    fn install_bomb_update_imports() -> BombUpdateImports {
        unsafe {
            let previous = BombUpdateImports {
                first: s2sdk::__s2sdk_GetFirstActiveEntity,
                next: s2sdk::__s2sdk_GetNextActiveEntity,
                valid: s2sdk::__s2sdk_IsValidEntHandle,
                classname: s2sdk::__s2sdk_GetEntityClassname,
                to_pointer: s2sdk::__s2sdk_EntHandleToEntPointer,
                to_handle: s2sdk::__s2sdk_EntPointerToEntHandle,
                get_schema: s2sdk::__s2sdk_GetEntSchema2,
                set_schema: s2sdk::__s2sdk_SetEntSchema2,
                tick: s2sdk::__s2sdk_GetGameTickCount,
                time: s2sdk::__s2sdk_GetGameTime,
                get_float: s2sdk::__s2sdk_GetEntSchemaFloat2,
                set_float: s2sdk::__s2sdk_SetEntSchemaFloat2,
                print: s2sdk::__s2sdk_PrintToServer,
            };
            s2sdk::__s2sdk_GetFirstActiveEntity = Some(update_test_first);
            s2sdk::__s2sdk_GetNextActiveEntity = Some(update_test_next);
            s2sdk::__s2sdk_IsValidEntHandle = Some(update_test_valid);
            s2sdk::__s2sdk_GetEntityClassname = Some(update_test_classname);
            s2sdk::__s2sdk_EntHandleToEntPointer = Some(update_test_to_pointer);
            s2sdk::__s2sdk_EntPointerToEntHandle = Some(update_test_to_handle);
            s2sdk::__s2sdk_GetEntSchema2 = Some(update_test_get_schema);
            s2sdk::__s2sdk_SetEntSchema2 = Some(update_test_set_schema);
            s2sdk::__s2sdk_GetGameTickCount = Some(update_test_tick);
            s2sdk::__s2sdk_GetGameTime = Some(update_test_time);
            s2sdk::__s2sdk_GetEntSchemaFloat2 = Some(update_test_get_float);
            s2sdk::__s2sdk_SetEntSchemaFloat2 = Some(update_test_set_float);
            s2sdk::__s2sdk_PrintToServer = Some(update_test_print);

            previous
        }
    }

    unsafe extern "C" fn update_test_first() -> i32 {
        UPDATE_TEST_BOMB
    }

    unsafe extern "C" fn update_test_next(_handle: i32) -> i32 {
        -1
    }

    unsafe extern "C" fn update_test_valid(handle: i32) -> bool {
        handle == UPDATE_TEST_BOMB
    }

    unsafe extern "C" fn update_test_classname(_handle: i32) -> Str {
        Str::from_str("planted_c4")
    }

    unsafe extern "C" fn update_test_to_pointer(handle: i32) -> usize {
        handle as usize
    }

    unsafe extern "C" fn update_test_to_handle(pointer: usize) -> i32 {
        pointer as i32
    }

    unsafe extern "C" fn update_test_get_schema(_entity: usize, class: &Str, field: &Str, _element: i32) -> i64 {
        UPDATE_TEST_SCHEMA
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|(stored_class, stored_field, _)| stored_class == class.as_str() && stored_field == field.as_str())
            .map(|(_, _, value)| *value)
            .unwrap_or_else(|| if field.as_str() == "m_bBombTicking" { 1 } else { 0 })
    }

    unsafe extern "C" fn update_test_set_schema(_entity: usize, class: &Str, field: &Str, value: i64, _change_state: bool, _element: i32) {
        let class = class.as_str().to_owned();
        let field = field.as_str().to_owned();
        UPDATE_TEST_WRITES.lock().unwrap().push((class.clone(), field.clone(), value));
        let mut schema = UPDATE_TEST_SCHEMA.lock().unwrap();
        if let Some((_, _, stored)) = schema
            .iter_mut()
            .find(|(stored_class, stored_field, _)| *stored_class == class && *stored_field == field)
        {
            *stored = value;
        } else {
            schema.push((class, field, value));
        }
    }

    unsafe extern "C" fn update_test_tick() -> i32 {
        11
    }

    unsafe extern "C" fn update_test_time() -> f32 {
        120.0
    }

    static UPDATE_TEST_FLOATS: std::sync::Mutex<Vec<(String, f64)>> = std::sync::Mutex::new(Vec::new());

    unsafe extern "C" fn update_test_get_float(_entity: usize, _class: &Str, field: &Str, _element: i32) -> f64 {
        UPDATE_TEST_FLOATS
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|(name, _)| name == field.as_str())
            .map_or(0.0, |(_, value)| *value)
    }

    unsafe extern "C" fn update_test_set_float(_entity: usize, _class: &Str, field: &Str, value: f64, _change: bool, _element: i32) {
        UPDATE_TEST_FLOATS.lock().unwrap().push((field.as_str().to_owned(), value));
    }

    unsafe extern "C" fn update_test_print(_: &Str) {}

    #[test]
    fn round_end_keeps_only_the_existing_live_bombs_fuse_until_engine_or_plugin_cleanup() {
        use rand::SeedableRng;

        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        let _imports = install_bomb_update_imports();
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let idle = next_round_generation(round);
        let mut rng = rand::rngs::StdRng::seed_from_u64(7);
        let settings = BombSettings {
            explode_time: 90.0,
            ..BombSettings::default()
        };
        let read = |field| float(UPDATE_TEST_BOMB, PLANTED, field);

        for terminal in [
            None,
            Some(("m_bBombTicking", 0)),
            Some(("m_bCannotBeDefused", 1)),
            Some(("m_bBombDefused", 1)),
        ] {
            UPDATE_TEST_SCHEMA.lock().unwrap().clear();
            *UPDATE_TEST_FLOATS.lock().unwrap() = vec![("m_flTimerLength".into(), 50.0), ("m_flC4Blow".into(), 170.0)];
            let mut bombs = Bombs {
                before_plant: Some((round, HashSet::new())),
                pending_plant: Some(PendingPlant {
                    round,
                    tick: 10,
                    planter: None,
                    planting_side: Some(PlantingSide::Terrorist),
                    kind: BombKind::Native,
                    chicken_scale: WorldScalePolicy::Legacy,
                    wire: None,
                }),
                ..Bombs::default()
            };
            bombs.update(Some(&settings), false, round, &PlayerTracker::default(), &mut rng).unwrap();
            assert_eq!(bombs.planted.unwrap().handle, UPDATE_TEST_BOMB);
            assert_eq!((read("m_flTimerLength"), read("m_flC4Blow")), (90.0, 210.0));
            bombs.cleanup_after_round_end(idle).unwrap();
            assert!(!bombs.is_clean());
            let action = bombs.take_actions().pop().unwrap();
            bombs.action_finished(action, Ok(ActionResult::Cleaned(Vec::new())), true).unwrap();
            assert_eq!((read("m_flTimerLength"), read("m_flC4Blow")), (90.0, 210.0));

            if let Some((field, value)) = terminal {
                UPDATE_TEST_SCHEMA.lock().unwrap().push((PLANTED.into(), field.into(), value));
                bombs.update(None, false, idle, &PlayerTracker::default(), &mut rng).unwrap();
                assert_eq!((read("m_flTimerLength"), read("m_flC4Blow")), (90.0, 210.0));
                assert!(bombs.is_clean(), "terminal engine state releases the fuse without rewriting C4");
            } else {
                bombs.update(None, false, idle, &PlayerTracker::default(), &mut rng).unwrap();
                assert_eq!((read("m_flTimerLength"), read("m_flC4Blow")), (90.0, 210.0));
                // Another owner can change the deadline while the old length is still ours.
                UPDATE_TEST_FLOATS.lock().unwrap().push(("m_flC4Blow".into(), 240.0));
                bombs.cleanup().unwrap();
                assert_eq!((read("m_flTimerLength"), read("m_flC4Blow")), (50.0, 240.0));
                assert!(bombs.is_clean());
            }
        }
        UPDATE_TEST_SCHEMA.lock().unwrap().clear();
    }

    #[test]
    fn shutdown_releases_retired_chicken_blocks_and_map_reset_releases_the_rest() {
        static RELEASED: std::sync::Mutex<Vec<i32>> = std::sync::Mutex::new(Vec::new());
        unsafe extern "C" fn unmark(handle: i32, blocked: bool) -> bool {
            if blocked {
                return false;
            }
            RELEASED.lock().unwrap().push(handle);
            true
        }
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _imports = install_bomb_update_imports();
        let previous = unsafe {
            let previous = native::__imomoe_native_base_SetChickenUseBlocked;
            native::__imomoe_native_base_SetChickenUseBlocked = Some(unmark);
            previous
        };
        let retired = 0x12340010;
        let mut bombs = Bombs {
            chicken_use_blocks: [(retired, false), (UPDATE_TEST_BOMB, false)].into(),
            ..Bombs::default()
        };
        bombs.acknowledge_shutdown_removals().unwrap();
        assert_eq!(*RELEASED.lock().unwrap(), [retired]);
        bombs.discard_map_state().unwrap();
        unsafe { native::__imomoe_native_base_SetChickenUseBlocked = previous };
        assert_eq!(*RELEASED.lock().unwrap(), [retired, UPDATE_TEST_BOMB]);
        assert!(bombs.is_clean());
    }

    #[test]
    fn tracking_without_bomb_settings_leaves_the_native_bomb_unmodified() {
        use rand::SeedableRng;

        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        let _imports = install_bomb_update_imports();

        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        for (team, expected_policy) in [(2, WirePolicy::Allowed), (3, WirePolicy::Forbidden)] {
            UPDATE_TEST_SCHEMA.lock().unwrap().clear();
            UPDATE_TEST_WRITES.lock().unwrap().clear();
            let mut bombs = Bombs {
                before_plant: Some((round, HashSet::new())),
                pending_plant: Some(PendingPlant {
                    round,
                    tick: 10,
                    planter: None,
                    planting_side: PlantingSide::from_team(team),
                    kind: BombKind::Native,
                    chicken_scale: WorldScalePolicy::Legacy,
                    wire: None,
                }),
                ..Bombs::default()
            };
            let mut rng = rand::rngs::StdRng::seed_from_u64(7);
            bombs.update(None, false, round, &PlayerTracker::default(), &mut rng).unwrap();

            assert_eq!(bombs.planted.unwrap().kind, BombKind::Native);
            assert_eq!(bombs.wire_policy(round, UPDATE_TEST_BOMB), expected_policy);
            assert!(UPDATE_TEST_WRITES.lock().unwrap().is_empty());
            assert!(bombs.properties.is_empty());
        }
    }

    #[test]
    fn defused_or_stopped_native_bomb_returns_scale_handle_while_entity_is_still_valid() {
        use rand::SeedableRng;

        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        let _imports = install_bomb_update_imports();

        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        for (field, terminal_value) in [("m_bBombDefused", 1), ("m_bBombTicking", 0)] {
            UPDATE_TEST_SCHEMA.lock().unwrap().clear();
            UPDATE_TEST_SCHEMA
                .lock()
                .unwrap()
                .push((PLANTED.to_owned(), field.to_owned(), terminal_value));
            let mut bombs = Bombs {
                planted: Some(Planted {
                    handle: UPDATE_TEST_BOMB,
                    round,
                    kind: BombKind::Native,
                    chicken_scale: WorldScalePolicy::Legacy,
                    planter: None,
                    planting_side: Some(PlantingSide::Terrorist),
                    chicken: None,
                    proxy: None,
                    placement: None,
                    spawn_pending: false,
                    placement_pending: false,
                    cleanup_pending: false,
                }),
                ..Bombs::default()
            };
            let mut rng = rand::rngs::StdRng::seed_from_u64(7);
            bombs.update(None, false, round, &PlayerTracker::default(), &mut rng).unwrap();

            assert!(s2sdk::IsValidEntHandle(UPDATE_TEST_BOMB));
            assert_eq!(bombs.take_native_model_scale_restores(), vec![UPDATE_TEST_BOMB]);
            assert!(
                bombs
                    .take_actions()
                    .iter()
                    .any(|action| matches!(action.kind, ActionKind::Cleanup { bomb, .. } if bomb == UPDATE_TEST_BOMB))
            );
        }
    }

    #[test]
    fn prestart_removals_wait_for_active_bomb_tracking_and_properties() {
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let mut readiness = Bombs::default();
        readiness.retiring.insert(0x40042);
        readiness.prestart_retiring.insert(0x40042);
        assert!(readiness.prestart_removals_ready());
        readiness.pending_plant = Some(PendingPlant {
            round,
            tick: 10,
            planter: None,
            planting_side: Some(PlantingSide::CounterTerrorist),
            kind: BombKind::Native,
            chicken_scale: WorldScalePolicy::Legacy,
            wire: None,
        });
        assert!(!readiness.prestart_removals_ready());
        readiness.pending_plant = None;
        readiness.seed_round_end_display_fixture(round, 0x30042, 0x50042);
        assert!(!readiness.prestart_removals_ready());
        readiness.planted = None;
        readiness.properties.push(OwnedProperty {
            handle: 0x30042,
            class: PLANTED,
            field: "m_flTimerLength",
            previous: PropertyValue::Float(40.0),
        });
        assert!(!readiness.prestart_removals_ready());
    }

    #[test]
    fn installation_rejects_missing_wrong_round_old_entities_and_ambiguous_new_entities() {
        let mut rounds = RoundController::new(None, Capabilities::default()).unwrap();
        let round = rounds.generation();
        let mut bombs = Bombs::default();
        assert!(bombs.take_installation(round, &[0x10042]).is_err());
        for (after, expected) in [
            (vec![0x10042], None),
            (vec![0x10042, 0x20042], Some(0x20042)),
            (vec![0x10042, 0x20042, 0x30042], None),
        ] {
            bombs.before_plant = Some((round, HashSet::from([0x10042])));
            assert_eq!(bombs.take_installation(round, &after).ok().flatten(), expected);
        }
        bombs.before_plant = Some((round, HashSet::new()));
        rounds.reset();
        assert!(bombs.take_installation(rounds.generation(), &[0x20042]).is_err());
    }

    #[test]
    fn carry_placement_tracks_world_hand_and_back_as_distinct_states() {
        let player = LivePlayer {
            slot: 2,
            controller_handle: 22,
            pawn_handle: 33,
        };
        let world = CarryPlacement {
            player: None,
            pose: CarryPose::World,
        };
        let held = CarryPlacement {
            player: Some(player),
            pose: CarryPose::Hand,
        };
        let back = CarryPlacement {
            player: Some(player),
            pose: CarryPose::Back,
        };
        assert_ne!(world, held);
        assert_ne!(held, back);
    }

    #[test]
    fn defuse_snapshot_selector_scopes_each_bomb_and_pawn() {
        fn begin_attempt(properties: &mut Vec<OwnedProperty>, bomb: i32, pawn: i32) {
            properties.push(OwnedProperty {
                handle: bomb,
                class: PLANTED,
                field: "m_flDefuseCountDown",
                previous: PropertyValue::Float(12.0),
            });
            properties.push(OwnedProperty {
                handle: pawn,
                class: "CCSPlayerPawn",
                field: "m_iProgressBarDuration",
                previous: PropertyValue::Integer(5),
            });
        }
        let mut properties = Vec::new();
        begin_attempt(&mut properties, 10, 20);
        properties.retain(|property| !is_defuse_property(property, 10, 20));
        begin_attempt(&mut properties, 10, 21);
        assert_eq!(properties.len(), 2);
        assert_eq!(properties[0].handle, 10);
        assert_eq!(properties[1].handle, 21);
        assert!(is_defuse_property(&properties[1], 10, 21));
    }

    #[test]
    fn applied_defuse_keeps_its_identity_until_abort_and_a_new_attempt_is_due() {
        let rounds = RoundController::new(None, Capabilities::default()).unwrap();
        let mut players = PlayerTracker::default();
        players.connect(2);
        let task = PlayerTask {
            player: players.spawn(2, 1, 0x11223344).unwrap(),
            round: rounds.generation(),
        };
        let action = TimedAction {
            task,
            handle: 99,
            tick: 10,
            kit: true,
        };
        let mut bombs = Bombs {
            defusing: Some(DefuseAction { action, apply_pending: true }),
            ..Bombs::default()
        };
        let defuse = bombs.defusing.as_mut().unwrap();
        assert!(defuse.take_due(10).is_none());
        assert_eq!(defuse.take_due(11).unwrap().task, task);
        assert!(defuse.take_due(12).is_none());
        assert_eq!(bombs.defusing.as_ref().unwrap().action.handle, 99);
        bombs.abort_defuse().unwrap();
        assert!(bombs.defusing.is_none());
        bombs.defusing = Some(DefuseAction {
            action: TimedAction {
                tick: 20,
                kit: false,
                ..action
            },
            apply_pending: true,
        });
        assert!(!bombs.defusing.as_mut().unwrap().take_due(21).unwrap().kit);
    }

    #[test]
    fn unfinished_bomb_cleanup_restores_its_timer_visibility_and_progress_snapshots() {
        let planted_timer = OwnedProperty {
            handle: 10,
            class: PLANTED,
            field: "m_flC4Blow",
            previous: PropertyValue::Float(45.0),
        };
        let c4_arming = OwnedProperty {
            handle: 11,
            class: C4,
            field: "m_fArmedTime",
            previous: PropertyValue::Float(0.0),
        };
        let carry_visibility = OwnedProperty {
            handle: 10,
            class: "CBaseEntity",
            field: "m_fEffects",
            previous: PropertyValue::Integer(0),
        };
        let progress = OwnedProperty {
            handle: 21,
            class: "CCSPlayerPawn",
            field: "m_iProgressBarDuration",
            previous: PropertyValue::Integer(0),
        };
        let unrelated = OwnedProperty {
            handle: 21,
            class: "CCSPlayerPawn",
            field: "m_iHealth",
            previous: PropertyValue::Integer(100),
        };

        assert!(is_finished_bomb_property(&planted_timer, 10));
        assert!(is_finished_bomb_property(&carry_visibility, 10));
        assert!(!is_finished_bomb_property(&carry_visibility, 20));
        assert!(is_finished_bomb_property(&c4_arming, 10));
        assert!(is_finished_bomb_property(&progress, 10));
        assert!(!is_finished_bomb_property(&unrelated, 10));
    }

    #[test]
    fn completed_defuse_consumes_only_its_bomb_and_exact_pawn_snapshots() {
        let bomb = 0x11220010;
        let pawn = 0x33440020;
        for (handle, class, field, consumed) in [
            (bomb, PLANTED, "m_flC4Blow", true),
            (bomb, PLANTED, "m_flTimerLength", true),
            (bomb, PLANTED, "m_flDefuseLength", true),
            (bomb, PLANTED, "m_flDefuseCountDown", true),
            (bomb, "CBaseEntity", "m_fEffects", true),
            (pawn, "CCSPlayerPawn", "m_iProgressBarDuration", true),
            (pawn, "CCSPlayerPawn", "m_flProgressBarStartTime", true),
            (pawn, "CBaseEntity", "m_fEffects", false),
            (0x55660020, "CCSPlayerPawn", "m_iProgressBarDuration", false),
            (0x77880010, PLANTED, "m_flDefuseCountDown", false),
            (0x77880010, "CBaseEntity", "m_fEffects", false),
            (0x99000030u32 as i32, C4, "m_fArmedTime", false),
        ] {
            let property = OwnedProperty {
                handle,
                class,
                field,
                previous: PropertyValue::Integer(5),
            };
            assert_eq!(is_consumed_defuse_property(&property, bomb, Some(pawn)), consumed, "{class}.{field}");
            assert_eq!(is_consumed_defuse_property(&property, bomb, None), handle == bomb);
        }
    }

    #[test]
    fn chicken_action_cycle_tracks_bomb_round_cleanup_and_entity_ownership() {
        let mut rounds = RoundController::new(None, Capabilities::default()).unwrap();
        let round = rounds.generation();
        let bomb = 0x11223344;
        let mut bombs = Bombs {
            planted: Some(Planted {
                handle: bomb,
                round,
                kind: BombKind::Chicken,
                chicken_scale: WorldScalePolicy::Legacy,
                planter: None,
                planting_side: None,
                chicken: None,
                proxy: None,
                placement: None,
                spawn_pending: true,
                placement_pending: false,
                cleanup_pending: false,
            }),
            ..Bombs::default()
        };
        let spawn_id = bombs.queue(ActionKind::SpawnChicken { round, bomb });
        let spawn = bombs.take_actions().pop().unwrap();
        assert_eq!(spawn.id, spawn_id);
        assert!(bombs.action_valid(spawn, round, &PlayerTracker::default()));
        let wrong_handle = Action {
            kind: ActionKind::SpawnChicken { round, bomb: bomb + 1 },
            ..spawn
        };
        assert!(!bombs.action_valid(wrong_handle, round, &PlayerTracker::default()));
        rounds.reset();
        assert!(!bombs.action_valid(spawn, rounds.generation(), &PlayerTracker::default()));
        assert!(bombs.action_valid(spawn, round, &PlayerTracker::default()));

        let chicken = 0x22334455;
        bombs.action_finished(spawn, Ok(ActionResult::Chicken(chicken)), true).unwrap();
        assert_eq!(bombs.planted.unwrap().chicken, Some(chicken));
        assert!(!bombs.planted.unwrap().spawn_pending);
        assert_eq!(
            bombs.take_chicken_model_scale_candidate(),
            Some((bomb, chicken, WorldScalePolicy::Legacy))
        );
        assert_eq!(bombs.take_chicken_model_scale_candidate(), None);
        bombs.cleanup().unwrap();
        assert_eq!(bombs.take_native_model_scale_restores(), [chicken]);
        let cleanup = bombs.take_actions().pop().unwrap();
        assert!(bombs.action_valid(cleanup, round, &PlayerTracker::default()));
        let planted = bombs.planted.take();
        assert!(bombs.is_carrier_chicken(chicken), "queued cleanup keeps its special classification");
        bombs.planted = planted;
        bombs.action_finished(cleanup, Ok(ActionResult::Cleaned(Vec::new())), true).unwrap();
        assert!(bombs.is_clean());
        bombs.retiring.insert(chicken);
        assert!(bombs.is_carrier_chicken(chicken), "deferred deletion cannot enter ordinary ecology");
        bombs.discard_map_state().unwrap();
        assert!(!bombs.is_carrier_chicken(chicken));
    }

    #[test]
    fn chicken_bomb_mount_is_lowered_from_the_floating_offset() {
        assert!((0.0..15.0).contains(&C4_BACK_OFFSET.z));
    }

    #[test]
    fn completed_chicken_survives_round_end_and_retires_through_owned_cleanup() {
        let (mut bombs, spawn) = pending_helper(BombKind::Chicken);
        let chicken = 0x81223345u32 as i32;
        bombs.action_finished(spawn, Ok(ActionResult::Chicken(chicken)), true).unwrap();
        let completed = bombs.planted.take().unwrap();
        bombs.completed_chicken = Some(completed);

        bombs.cleanup_after_round_end(next_round_generation(completed.round)).unwrap();
        assert!(bombs.take_actions().is_empty());
        assert!(!bombs.is_clean());
        assert_eq!(bombs.completed_chicken.unwrap().chicken, Some(chicken));

        bombs.retire_completed_chicken(|handle| {
            assert_eq!(handle, chicken);
            true
        });
        assert!(bombs.completed_chicken.is_none());
        let cleanup = bombs.take_actions().pop().unwrap();
        assert_eq!(
            cleanup.kind,
            ActionKind::Cleanup {
                round: completed.round,
                bomb: completed.handle,
                chicken: Some(chicken),
                proxy: None,
            }
        );
        assert!(bombs.action_valid(cleanup, completed.round, &PlayerTracker::default()));
        let fault = Fault::round("completed chicken parent cleanup failed");
        assert_eq!(bombs.action_finished(cleanup, Err(fault.clone()), true), Err(fault));
        let retry = bombs.take_actions().pop().unwrap();
        assert!(!bombs.is_clean());
        bombs.action_finished(retry, Ok(ActionResult::Cleaned(vec![chicken])), true).unwrap();
        bombs.retain_unacknowledged_removals(|_| false);
        assert!(!bombs.is_clean());
        bombs.retain_unacknowledged_removals(|handle| handle == chicken);
        assert!(bombs.is_clean());
    }

    #[test]
    fn native_round_cleanup_of_completed_chicken_does_not_delay_the_next_round() {
        let (mut bombs, spawn) = pending_helper(BombKind::Chicken);
        let chicken = 0x81223345u32 as i32;
        bombs.action_finished(spawn, Ok(ActionResult::Chicken(chicken)), true).unwrap();
        bombs.completed_chicken = bombs.planted.take();

        bombs.retire_completed_chicken(|handle| {
            assert_eq!(handle, chicken);
            assert_ne!(handle, 0x91223345u32 as i32);
            false
        });
        assert!(bombs.take_actions().is_empty());
        assert!(bombs.is_clean());
    }

    #[test]
    fn completed_chicken_query_panic_keeps_ownership_for_cleanup_retry() {
        let (mut bombs, spawn) = pending_helper(BombKind::Chicken);
        let chicken = 0x81223345u32 as i32;
        bombs.action_finished(spawn, Ok(ActionResult::Chicken(chicken)), true).unwrap();
        bombs.completed_chicken = bombs.planted.take();
        let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            bombs.retire_completed_chicken(|_| panic!("native handle query failed"));
        }));
        assert!(failed.is_err());
        assert_eq!(bombs.completed_chicken.as_ref().and_then(|bomb| bomb.chicken), Some(chicken));
        assert!(bombs.take_actions().is_empty());
        assert!(!bombs.is_clean());

        bombs.retire_completed_chicken(|_| true);
        let cleanup = bombs.take_actions().pop().unwrap();
        assert!(bombs.completed_chicken.is_none());
        assert!(!bombs.is_clean());
        bombs.action_finished(cleanup, Ok(ActionResult::Cleaned(Vec::new())), true).unwrap();
        assert!(bombs.is_clean());
    }

    #[test]
    fn completed_chicken_cleanup_panic_reports_global_fault_and_requeues_owned_action() {
        let (mut bombs, spawn) = pending_helper(BombKind::Chicken);
        let chicken = 0x81223345u32 as i32;
        bombs.action_finished(spawn, Ok(ActionResult::Chicken(chicken)), true).unwrap();
        bombs.completed_chicken = bombs.planted.take();
        bombs.retire_completed_chicken(|_| true);
        let cleanup = bombs.take_actions().pop().unwrap();

        let result = cleanup_result(|| panic!("native cleanup failed after queue drain"));
        let error = bombs.action_finished(cleanup, result, true).err().unwrap();
        let mut faults = crate::fault::Faults::new(Capabilities::default());
        faults.record(&error);
        assert_eq!(faults.recovery, crate::fault::Recovery::Stopped);
        assert!(!bombs.is_clean());
        let retry = bombs.take_actions().pop().unwrap();
        assert_ne!(retry.id, cleanup.id);
        assert_eq!(retry.kind, cleanup.kind);
        bombs.action_finished(retry, Ok(ActionResult::Cleaned(Vec::new())), true).unwrap();
        assert!(bombs.is_clean());
    }

    #[test]
    fn round_end_keeps_carry_proxy_until_prestart_then_cleans_it() {
        let (mut carry, spawn) = pending_helper(BombKind::Carry);
        let previous_round = carry.planted.unwrap().round;
        let display_round = next_round_generation(previous_round);
        carry.action_finished(spawn, Ok(ActionResult::Proxy(1024)), true).unwrap();
        carry.enter_round_end_display(carry.planted.unwrap(), display_round);
        assert!(carry.take_actions().is_empty());
        assert!(carry.display_until_prestart);
        assert_eq!(carry.planted.unwrap().proxy, Some(1024));
        assert_eq!(carry.planted.unwrap().round, previous_round);

        let planted = carry.planted.unwrap();
        carry.queue(ActionKind::PlaceCarry {
            round: display_round,
            bomb: planted.handle,
            proxy: planted.proxy.unwrap(),
            target: CarryPlacement {
                player: None,
                pose: CarryPose::World,
            },
            previous_owner: None,
        });
        let placement = carry.take_actions().pop().unwrap();
        carry.planted.as_mut().unwrap().placement_pending = true;
        assert!(carry.action_valid(placement, display_round, &PlayerTracker::default()));
        carry
            .action_finished(
                placement,
                Ok(ActionResult::Placed(CarryPlacement {
                    player: None,
                    pose: CarryPose::World,
                })),
                true,
            )
            .unwrap();

        // round_prestart calls cleanup(); the engine-owned planted C4 stays
        // untouched while its plugin-owned carry proxy is released here.
        carry.cleanup().unwrap();
        assert!(!carry.display_until_prestart);
        let cleanup = carry.take_actions().pop().unwrap();
        assert!(matches!(
            cleanup.kind,
            ActionKind::Cleanup {
                proxy: Some(1024),
                chicken: None,
                ..
            }
        ));
        carry.action_finished(cleanup, Ok(ActionResult::Cleaned(Vec::new())), true).unwrap();
        assert!(carry.is_clean());
    }

    #[test]
    fn round_end_keeps_spawned_and_in_flight_chicken_until_prestart() {
        let (mut chicken, spawn) = pending_helper(BombKind::Chicken);
        let old_round = chicken.planted.unwrap().round;
        let display_round = next_round_generation(old_round);
        chicken.cleanup_after_round_end(display_round).unwrap();
        assert!(chicken.take_actions().is_empty());
        assert!(chicken.display_until_prestart);
        assert!(!chicken.action_valid(spawn, display_round, &PlayerTracker::default()));
        chicken.action_cancelled(spawn);
        assert!(!chicken.planted.unwrap().spawn_pending);

        chicken.queue(ActionKind::SpawnChicken {
            round: display_round,
            bomb: chicken.planted.unwrap().handle,
        });
        chicken.planted.as_mut().unwrap().spawn_pending = true;
        let display_spawn = chicken.take_actions().pop().unwrap();
        assert!(chicken.action_valid(display_spawn, display_round, &PlayerTracker::default()));

        chicken.action_finished(display_spawn, Ok(ActionResult::Chicken(2048)), true).unwrap();
        assert_eq!(chicken.planted.unwrap().chicken, Some(2048));
        assert!(chicken.take_actions().is_empty());

        chicken.cleanup().unwrap();
        assert!(!chicken.display_until_prestart);
        let cleanup = chicken.take_actions().pop().unwrap();
        assert!(matches!(cleanup.kind, ActionKind::Cleanup { chicken: Some(2048), .. }));
        chicken.action_finished(cleanup, Ok(ActionResult::Cleaned(Vec::new())), true).unwrap();
        assert!(chicken.is_clean());
    }

    #[test]
    fn finished_special_bomb_enters_display_phase_without_retiring_helpers() {
        for kind in [BombKind::Chicken, BombKind::Carry] {
            let (mut bombs, spawn) = pending_helper(kind);
            let old_round = bombs.planted.unwrap().round;
            let display_round = next_round_generation(old_round);
            let helper = 0x81112233u32 as i32;
            let result = match kind {
                BombKind::Chicken => ActionResult::Chicken(helper),
                BombKind::Carry => ActionResult::Proxy(helper),
                BombKind::Native => unreachable!(),
            };
            bombs.action_finished(spawn, Ok(result), true).unwrap();

            let bomb = bombs.planted.unwrap();
            bombs.cleanup_requested = true;
            bombs.queue_cleanup();
            let cleanup = bombs.take_actions().pop().unwrap();
            assert!(matches!(cleanup.kind, ActionKind::Cleanup { .. }));
            bombs.enter_round_end_display(bomb, display_round);

            assert!(bombs.display_until_prestart);
            assert_eq!(bombs.display_generation, Some(display_round));
            assert!(!bombs.action_valid(cleanup, display_round, &PlayerTracker::default()));
            assert_eq!(bombs.planted.unwrap().chicken.or(bombs.planted.unwrap().proxy), Some(helper));
            assert!(bombs.take_actions().is_empty());
        }
    }

    #[test]
    fn only_defused_carry_returns_to_the_existing_round_end_cleanup_path() {
        assert!(should_keep_special_display(BombKind::Chicken, true));
        assert!(should_keep_special_display(BombKind::Chicken, false));
        assert!(should_keep_special_display(BombKind::Carry, false));
        assert!(!should_keep_special_display(BombKind::Carry, true));
        assert!(!should_keep_special_display(BombKind::Native, false));
    }

    #[test]
    fn completed_chicken_ownership_does_not_cross_maps() {
        let (mut bombs, spawn) = pending_helper(BombKind::Chicken);
        bombs.action_finished(spawn, Ok(ActionResult::Chicken(1024)), true).unwrap();
        bombs.completed_chicken = bombs.planted.take();
        bombs.discard_map_state().unwrap();
        assert!(bombs.completed_chicken.is_none());
        assert!(bombs.is_clean());
        bombs.retire_completed_chicken(|_| panic!("old map handles must not be queried"));
    }

    #[test]
    fn carry_state_machine_moves_from_world_to_hand_back_and_world() {
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let bomb = 0x11223344;
        let proxy = 0x22334455;
        let player = LivePlayer {
            slot: 2,
            controller_handle: 22,
            pawn_handle: 33,
        };
        let mut bombs = Bombs {
            planted: Some(Planted {
                handle: bomb,
                round,
                kind: BombKind::Carry,
                chicken_scale: WorldScalePolicy::Legacy,
                planter: None,
                planting_side: None,
                chicken: None,
                proxy: Some(proxy),
                placement: Some(CarryPlacement {
                    player: None,
                    pose: CarryPose::World,
                }),
                spawn_pending: false,
                placement_pending: false,
                cleanup_pending: false,
            }),
            ..Bombs::default()
        };
        for (target, previous_owner) in [
            (
                CarryPlacement {
                    player: Some(player),
                    pose: CarryPose::Hand,
                },
                None,
            ),
            (
                CarryPlacement {
                    player: Some(player),
                    pose: CarryPose::Back,
                },
                None,
            ),
            (
                CarryPlacement {
                    player: None,
                    pose: CarryPose::World,
                },
                Some(player),
            ),
        ] {
            bombs.planted.as_mut().unwrap().placement_pending = true;
            let id = bombs.queue(ActionKind::PlaceCarry {
                round,
                bomb,
                proxy,
                target,
                previous_owner,
            });
            let action = bombs.take_actions().pop().unwrap();
            assert_eq!(action.id, id);
            assert!(bombs.action_valid(action, round, &PlayerTracker::default()));
            bombs.action_finished(action, Ok(ActionResult::Placed(target)), true).unwrap();
            assert_eq!(bombs.planted.unwrap().placement, Some(target));
            assert!(!bombs.planted.unwrap().placement_pending);
        }
        assert_eq!(bombs.planted.unwrap().placement.unwrap().pose, CarryPose::World);
    }

    #[test]
    fn pre_disconnect_release_matches_full_pawn_and_round_and_runs_once() {
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let player = LivePlayer {
            slot: 2,
            controller_handle: 22,
            pawn_handle: 0x10033,
        };
        let mut bombs = Bombs {
            planted: Some(Planted {
                handle: 44,
                round,
                kind: BombKind::Carry,
                chicken_scale: WorldScalePolicy::Legacy,
                planter: None,
                planting_side: None,
                chicken: None,
                proxy: Some(55),
                placement: Some(CarryPlacement {
                    player: Some(player),
                    pose: CarryPose::Back,
                }),
                spawn_pending: false,
                placement_pending: false,
                cleanup_pending: false,
            }),
            ..Bombs::default()
        };
        let mut next_round = RoundController::new(None, Capabilities::default()).unwrap();
        next_round.reset();
        assert!(bombs.queue_carrier_release(next_round.generation(), player, player.pawn_handle).is_none());
        let mut players = PlayerTracker::default();
        players.connect(player.slot);
        players.spawn(player.slot, 1, player.pawn_handle as u32);
        players.death(player.slot);
        assert!(players.identity(player.slot).is_none());
        assert!(players.connection_identity(player.slot).is_some());
        let reused = LivePlayer {
            pawn_handle: 0x20033,
            ..player
        };
        assert!(bombs.queue_carrier_release(round, reused, player.pawn_handle).is_none());
        bombs.cleanup_requested = true;
        assert!(bombs.queue_carrier_release(round, player, player.pawn_handle).is_none());
        bombs.cleanup_requested = false;
        let action = bombs.queue_carrier_release(round, player, player.pawn_handle).unwrap();
        assert!(bombs.take_actions().is_empty());
        assert!(bombs.action_valid(action, round, &PlayerTracker::default()));
        assert!(bombs.queue_carrier_release(round, player, player.pawn_handle).is_none());
        let ActionKind::PlaceCarry { target, previous_owner, .. } = action.kind else {
            panic!("world release required")
        };
        assert_eq!(
            target,
            CarryPlacement {
                player: None,
                pose: CarryPose::World
            }
        );
        assert_eq!(previous_owner, Some(player));
        bombs.action_finished(action, Ok(ActionResult::Placed(target)), true).unwrap();
        assert_eq!(bombs.planted.unwrap().placement, Some(target));

        let display_round = next_round_generation(round);
        bombs.enter_round_end_display(bombs.planted.unwrap(), display_round);
        let display_release = bombs
            .queue_carrier_release(display_round, player, player.pawn_handle)
            .expect("disconnect during round-end display must release the proxy");
        assert!(bombs.action_valid(display_release, display_round, &players));
        assert!(bombs.queue_carrier_release(display_round, player, player.pawn_handle).is_none());
        let ActionKind::PlaceCarry { target, previous_owner, .. } = display_release.kind else {
            panic!("display disconnect must queue a world release")
        };
        assert_eq!(previous_owner, Some(player));
        assert_eq!(target.pose, CarryPose::World);
        bombs.action_finished(display_release, Ok(ActionResult::Placed(target)), true).unwrap();
        assert_eq!(bombs.planted.unwrap().placement, Some(target));
    }

    #[test]
    fn shutdown_deletion_ack_keeps_unmarked_entities_and_pending_actions() {
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let marked = 0x10001;
        let unmarked = 0x10002;
        let reused_index = 0x20001;
        let mut bombs = Bombs {
            retiring: HashSet::from([marked, unmarked]),
            retiring_pending: HashSet::from([marked]),
            ..Bombs::default()
        };
        bombs.queue(ActionKind::RemoveEntity { handle: marked });
        let action = bombs.take_actions().pop().unwrap();
        assert!(bombs.action_valid(action, round, &PlayerTracker::default()));
        assert!(!bombs.is_clean());
        bombs.retain_unacknowledged_removals(|handle| {
            assert_ne!(handle, reused_index);
            handle == marked
        });
        assert_eq!(bombs.retiring, HashSet::from([unmarked]));
        assert!(bombs.retiring_pending.is_empty());
        assert!(!bombs.action_valid(action, round, &PlayerTracker::default()));
        assert!(!bombs.is_clean());
        bombs.action_cancelled(action);
        assert!(!bombs.is_clean());
        bombs.retain_unacknowledged_removals(|_| false);
        assert!(!bombs.is_clean());
        bombs.retain_unacknowledged_removals(|handle| handle == unmarked);
        assert!(bombs.is_clean());
    }

    #[test]
    fn map_discard_forgets_old_handle_snapshots_and_in_flight_actions() {
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let mut bombs = Bombs {
            planted: Some(Planted {
                handle: 0x11223344,
                round,
                kind: BombKind::Chicken,
                chicken_scale: WorldScalePolicy::Legacy,
                planter: None,
                planting_side: None,
                chicken: Some(0x22334455),
                proxy: None,
                placement: None,
                spawn_pending: true,
                placement_pending: false,
                cleanup_pending: false,
            }),
            properties: vec![OwnedProperty {
                handle: 0x11223344,
                class: PLANTED,
                field: "m_flC4Blow",
                previous: PropertyValue::Float(40.0),
            }],
            ..Bombs::default()
        };
        bombs.queue(ActionKind::SpawnChicken { round, bomb: 0x11223344 });
        let stale = bombs.take_actions().pop().unwrap();
        bombs.discard_map_state().unwrap();

        assert!(bombs.is_clean());
        assert!(!bombs.action_valid(stale, round, &PlayerTracker::default()));
        bombs.action_finished(stale, Ok(ActionResult::Chicken(0x33445566)), true).unwrap();
        assert!(bombs.retiring.is_empty());
        assert!(bombs.properties.is_empty());
    }
}
