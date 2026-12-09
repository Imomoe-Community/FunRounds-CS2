// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{Bombs, DefuseCandidate, PLANTED, distance_squared, integer, set_float, valid_player};
use crate::{fault::Fault, game::LivePlayer, s2sdk};
use funrounds_core::{PlayerTask, PlayerTracker, RoundGeneration};
use plugify::Str;
use rand::{Rng, RngExt};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WirePolicy {
    /// Not the tracked installation; this is not evidence that the bomb is defusable.
    Untracked,
    /// Ownership cannot yet be resolved; callers must not treat this as defusable.
    Unknown,
    Allowed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireColor {
    Blue,
    Yellow,
    Red,
    Green,
}

impl WireColor {
    pub fn text_key(self) -> &'static str {
        match self {
            Self::Blue => "wire.color.blue",
            Self::Yellow => "wire.color.yellow",
            Self::Red => "wire.color.red",
            Self::Green => "wire.color.green",
        }
    }

    pub(super) fn from_index(index: u8) -> Self {
        match index {
            0 => Self::Blue,
            1 => Self::Yellow,
            2 => Self::Red,
            _ => Self::Green,
        }
    }

    pub(crate) fn random(rng: &mut impl Rng) -> Self {
        Self::from_index(rng.random_range(0..4))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickCutOutcome {
    Defused,
    Exploded,
}

#[derive(Debug, PartialEq, Eq)]
pub struct QuickCutReport {
    pub outcome: QuickCutOutcome,
    pub kit: bool,
    pub correct_wire: WireColor,
}

pub enum QuickCutError {
    Rejected(&'static str),
    Operation(Fault),
}

pub struct QuickCutRequest {
    pub(super) live: LivePlayer,
    pub(super) task: PlayerTask,
    pub(super) bomb: i32,
    pub(super) wire: WireColor,
}

impl QuickCutRequest {
    pub fn new(live: LivePlayer, task: PlayerTask, bomb: i32, wire: WireColor) -> Self {
        Self { live, task, bomb, wire }
    }
}

#[derive(Clone, Copy)]
pub(super) struct QuickBomb {
    pub(super) wire: WireColor,
    pub(super) cut_consumed: bool,
    pub(super) no_kit_chance: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum GraceTarget {
    Pending(u64),
    Planted(i32),
}

#[derive(Clone, Copy)]
pub(super) struct PlantWireGrace {
    pub(super) planter: PlayerTask,
    pub(super) target: GraceTarget,
    pub(super) deadline: f32,
    pub(super) deferred: Option<WireColor>,
}

pub(crate) enum PlantWireSelection {
    Applied,
    Deferred,
}

pub(super) fn quick_cut_outcome(correct_wire: WireColor, selected_wire: WireColor, kit: bool, no_kit_success: bool) -> QuickCutOutcome {
    if selected_wire != correct_wire || (!kit && !no_kit_success) {
        QuickCutOutcome::Exploded
    } else {
        QuickCutOutcome::Defused
    }
}

pub(super) fn quick_cut_deadline(outcome: QuickCutOutcome) -> (&'static str, f32) {
    match outcome {
        QuickCutOutcome::Defused => ("m_flDefuseCountDown", 1.0),
        QuickCutOutcome::Exploded => ("m_flC4Blow", 1.0),
    }
}

pub(super) fn permits_quick_cut(handle: i32, live: LivePlayer) -> bool {
    integer(handle, PLANTED, "m_bBombTicking") != 0
        && integer(handle, PLANTED, "m_bBombDefused") == 0
        && integer(handle, PLANTED, "m_bCannotBeDefused") == 0
        && active_defuser(handle, live.pawn_handle)
}

pub(super) fn being_defused(handle: i32) -> bool {
    integer(handle, PLANTED, "m_bBeingDefused") != 0
}

pub(super) fn active_defuser(handle: i32, pawn: i32) -> bool {
    defusing_pawn(handle) == Some(pawn)
}

pub(super) fn defusing_pawn(handle: i32) -> Option<i32> {
    if being_defused(handle) {
        let pawn = s2sdk::GetEntSchemaEnt2(
            s2sdk::EntHandleToEntPointer(handle),
            &Str::from_str(PLANTED),
            &Str::from_str("m_hBombDefuser"),
            0,
        );
        (pawn != -1).then_some(pawn)
    } else {
        None
    }
}

impl Bombs {
    pub fn select_plant_wire(&mut self, round: RoundGeneration, task: PlayerTask, wire: WireColor) -> Result<PlantWireSelection, &'static str> {
        let slot = task.player.slot;
        if self.is_planting_wire_window(round, task) {
            let plant = self.planting.get_mut(&slot).expect("current planting session");
            plant.wire = Some(wire);
            plant.wire_open = false;
            return Ok(PlantWireSelection::Applied);
        }
        let Some(grace) = self
            .plant_graces
            .get(&slot)
            .cloned()
            .filter(|grace| task.round == round && grace.planter == task && s2sdk::GetGameTime() < grace.deadline)
        else {
            return Err("the planter's wire selection window is closed");
        };
        if let GraceTarget::Planted(handle) = grace.target
            && (!s2sdk::IsValidEntHandle(handle) || being_defused(handle))
        {
            self.plant_graces.remove(&slot);
            return Err("the planter's wire selection window is closed");
        }
        if self
            .defuse_candidates
            .iter()
            .any(|candidate| self.candidate_may_target(candidate, grace.target))
        {
            self.plant_graces.get_mut(&slot).expect("current plant grace").deferred = Some(wire);
            return Ok(PlantWireSelection::Deferred);
        }
        self.apply_plant_wire(grace.target, wire)?;
        self.plant_graces.remove(&slot);
        Ok(PlantWireSelection::Applied)
    }

    fn apply_plant_wire(&mut self, target: GraceTarget, wire: WireColor) -> Result<(), &'static str> {
        match target {
            GraceTarget::Pending(id) => {
                let pending = self
                    .pending_plants
                    .iter_mut()
                    .find(|pending| pending.pending_id == id)
                    .ok_or("QuickDefuse requires the exact tracked C4")?;
                pending.wire = Some(wire);
            }
            GraceTarget::Planted(handle) => {
                let quick = self
                    .planted
                    .get_mut(&handle)
                    .and_then(|bomb| bomb.quick_bomb.as_mut())
                    .ok_or("QuickDefuse requires the exact tracked C4")?;
                quick.wire = wire;
            }
        }
        Ok(())
    }

    pub(super) fn candidate_may_target(&self, candidate: &DefuseCandidate, target: GraceTarget) -> bool {
        // bomb_begindefuse has no C4 entity index, so unresolved candidates within 128u block retroactive wire changes.
        match target {
            GraceTarget::Pending(id) => self
                .pending_plants
                .iter()
                .any(|pending| pending.pending_id == id && pending.round == candidate.task.round && pending.tick <= candidate.tick),
            GraceTarget::Planted(handle) => self.planted.get(&handle).is_some_and(|bomb| {
                bomb.round == candidate.task.round
                    && bomb.planted_tick <= candidate.tick
                    && candidate.origin.is_none_or(|from| {
                        !s2sdk::IsValidEntHandle(handle) || distance_squared(from, s2sdk::GetEntityAbsOrigin(handle)) <= 128.0_f32.powi(2)
                    })
            }),
        }
    }

    pub fn take_resolved_plant_wires(&mut self, round: RoundGeneration, players: &PlayerTracker) -> Vec<(PlayerTask, WireColor)> {
        let ready: Vec<_> = self
            .plant_graces
            .iter()
            .filter(|(_, grace)| {
                grace.deferred.is_some()
                    && !self
                        .defuse_candidates
                        .iter()
                        .any(|candidate| self.candidate_may_target(candidate, grace.target))
            })
            .map(|(&slot, _)| slot)
            .collect();
        ready
            .into_iter()
            .filter_map(|slot| {
                let grace = self.plant_graces.remove(&slot)?;
                let wire = grace.deferred?;
                if valid_player(grace.planter, round, players) && self.apply_plant_wire(grace.target, wire).is_ok() {
                    Some((grace.planter, wire))
                } else {
                    None
                }
            })
            .collect()
    }

    pub fn ignore_plant_wire(&mut self, task: PlayerTask) {
        let slot = task.player.slot;
        if let Some(plant) = self.planting.get_mut(&slot).filter(|plant| plant.task == Some(task)) {
            plant.wire_open = false;
        }
        if self.plant_graces.get(&slot).is_some_and(|grace| grace.planter == task) {
            self.plant_graces.remove(&slot);
        }
    }

    pub fn close_plant_wire(&mut self) {
        self.plant_graces.clear();
        self.closed_plant_slots.clear();
        for plant in self.planting.values_mut() {
            plant.wire_open = false;
            plant.wire = None;
        }
    }

    pub(super) fn close_grace(&mut self, target: GraceTarget) {
        self.closed_plant_slots
            .extend(self.plant_graces.extract_if(.., |_, grace| grace.target == target).map(|(slot, _)| slot));
    }

    pub fn plant_wire_grace_open(&self, slot: i32) -> bool {
        self.plant_graces.contains_key(&slot)
    }

    pub(crate) fn plant_grace_deadlines(&self) -> impl Iterator<Item = (i32, f32)> + '_ {
        self.plant_graces
            .iter()
            .filter(|(_, grace)| grace.deferred.is_none())
            .map(|(&slot, grace)| (slot, grace.deadline))
    }

    pub fn close_settled_plant_graces(&mut self, now: f32) -> Vec<i32> {
        self.closed_plant_slots.extend(
            self.plant_graces
                .extract_if(.., |_, grace| {
                    (now >= grace.deadline && grace.deferred.is_none())
                        || matches!(grace.target, GraceTarget::Planted(handle) if !s2sdk::IsValidEntHandle(handle) || being_defused(handle))
                })
                .map(|(slot, _)| slot),
        );
        self.take_closed_plant_slots()
    }

    pub(crate) fn take_closed_plant_slots(&mut self) -> Vec<i32> {
        std::mem::take(&mut self.closed_plant_slots)
    }

    pub fn is_planting_wire_window(&self, round: RoundGeneration, task: PlayerTask) -> bool {
        task.round == round
            && self
                .planting
                .get(&task.player.slot)
                .is_some_and(|plant| plant.task == Some(task) && plant.wire_open)
    }

    pub fn begin_quick_defuse(&self, task: PlayerTask, live: LivePlayer, handle: i32) -> bool {
        self.planted
            .get(&handle)
            .is_some_and(|bomb| !bomb.instant_carrier_drop && bomb.quick_bomb.is_some_and(|quick| !quick.cut_consumed))
            && self.wire_policy(task.round, handle) == WirePolicy::Allowed
            && self.defusing.get(&handle).is_some_and(|action| action.quick && action.task == Some(task))
            && s2sdk::IsValidEntHandle(handle)
            && permits_quick_cut(handle, live)
    }

    pub fn quick_defuse_no_kit_percent(&self, handle: i32) -> u32 {
        self.planted
            .get(&handle)
            .and_then(|bomb| bomb.quick_bomb)
            .map_or(50, |quick| (quick.no_kit_chance.clamp(0.0, 1.0) * 100.0).round() as u32)
    }

    pub fn active_quick_defuse_bombs(&self) -> Vec<(i32, i32)> {
        self.defusing
            .iter()
            .filter_map(|(&bomb, action)| {
                let task = action.task?;
                (action.quick
                    && self
                        .planted
                        .get(&bomb)
                        .is_some_and(|b| !b.instant_carrier_drop && b.quick_bomb.is_some_and(|q| !q.cut_consumed)))
                .then_some((task.player.slot, bomb))
            })
            .collect()
    }

    pub fn abort_quick_defuse(&mut self) {
        for action in self.defusing.values_mut() {
            action.quick = false;
            action.present_pending = false;
        }
    }

    pub fn abandon_quick_defuse_player(&mut self, slot: i32) {
        self.defuse_candidates.retain(|candidate| candidate.task.player.slot != slot);
        for action in self
            .defusing
            .values_mut()
            .filter(|action| action.task.is_some_and(|task| task.player.slot == slot))
        {
            action.quick = false;
            action.present_pending = false;
        }
        if let Some(plant) = self.planting.get_mut(&slot) {
            plant.wire_open = false;
            plant.wire = None;
        }
        self.plant_graces.remove(&slot);
    }

    pub fn quick_cut(&mut self, request: QuickCutRequest, players: &PlayerTracker, rng: &mut impl Rng) -> Result<QuickCutReport, QuickCutError> {
        let QuickCutRequest { live, task, bomb, wire } = request;
        if live.slot != task.player.slot
            || !players.validates(task, task.round, live.pawn_handle as u32)
            || !self.begin_quick_defuse(task, live, bomb)
        {
            return Err(QuickCutError::Rejected("QuickDefuse requires the current live defuser of this bomb"));
        }
        let kit = self.defusing[&bomb].kit;
        let quick = self
            .planted
            .get_mut(&bomb)
            .and_then(|bomb| bomb.quick_bomb.as_mut())
            .expect("validated QuickDefuse bomb");
        // Consume before touching native timer state: failed writes cannot grant a reroll.
        quick.cut_consumed = true;
        let correct_wire = quick.wire;
        let no_kit_success = wire == correct_wire && !kit && rng.random_bool(f64::from(quick.no_kit_chance));
        let outcome = quick_cut_outcome(correct_wire, wire, kit, no_kit_success);
        let (field, value) = quick_cut_deadline(outcome);
        let cut_error = |error| {
            QuickCutError::Operation(
                Fault::operation_for_slot("quick_defuse.cut", live.slot, error).context(format!("handle={bomb} outcome={outcome:?}")),
            )
        };
        set_float(bomb, PLANTED, field, value).map_err(cut_error)?;
        // The cut owns the deadline now; do not restore it on abort or completion.
        self.properties
            .retain(|property| !(property.handle == bomb && property.class == PLANTED && property.field == field));
        self.abort_defuse_for_bomb(bomb).map_err(|error| cut_error(error.to_string()))?;
        Ok(QuickCutReport { outcome, kit, correct_wire })
    }
}
