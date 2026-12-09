// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::__s2sdk_GetWeaponItemDefinition;
use crate::{
    capability::{Probe, imports},
    fault::{Fault, PlayerFailure, PlayerResult},
    game::{LivePlayer, engine_removal_acknowledged, live_entity_pointer},
    s2sdk,
};
pub use funrounds_core::GrenadeKind;
use funrounds_core::{PlayerTask, WeaponSlot, item_classname, item_id, v2, weapon_slot};
use plugify::Str;
use std::collections::{HashMap, HashSet};

pub(crate) const CT_KNIFE_DEFINITION: u16 = 42;
pub(crate) const T_KNIFE_DEFINITION: u16 = 59;
pub(crate) const HE_GRENADE_DEFINITION: u16 = 44;

#[derive(Clone, Copy)]
pub(crate) struct GroundKnives {
    pub map_epoch: u64,
    pub task: PlayerTask,
    pub player: LivePlayer,
    pub definition: u16,
    pub origin: plugify::Vec3,
    pub extra: u8,
}

impl GroundKnives {
    pub fn positions(self) -> impl Iterator<Item = plugify::Vec3> {
        ground_knife_positions(self.origin, self.extra)
    }
}

fn ground_knife_positions(origin: plugify::Vec3, extra: u8) -> impl Iterator<Item = plugify::Vec3> {
    (0..extra).map(move |index| {
        let angle = std::f32::consts::TAU * f32::from(index) / f32::from(extra);
        let (sin, cos) = angle.sin_cos();
        // Stay inside the occupied horizontal player hull at spawn.
        let radius = if extra == 1 { 0.0 } else { 12.0 };
        plugify::Vec3 {
            x: origin.x + radius * cos,
            y: origin.y + radius * sin,
            z: origin.z + 16.0,
        }
    })
}

pub(crate) fn ground_knife_definition(team: s2sdk::CSTeam) -> u16 {
    if team == s2sdk::CSTeam::T {
        T_KNIFE_DEFINITION
    } else {
        CT_KNIFE_DEFINITION
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refill {
    id: u64,
    action_id: u64,
    map_epoch: u64,
    pub task: PlayerTask,
    pub player: LivePlayer,
    pub kind: GrenadeKind,
    spent: Option<i32>,
    stage: RefillStage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RefillStage {
    RemoveSpent,
    Grant(RefillSelection),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RefillSelection {
    active_after_remove: i32,
    preserve_active: Option<i32>,
}

impl RefillSelection {
    fn preserve(self, active: i32, owned: impl Fn(i32) -> bool) -> Option<i32> {
        if active != self.active_after_remove && owned(active) {
            Some(active)
        } else {
            self.preserve_active.filter(|handle| owned(*handle))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Refill(Refill),
    Remove {
        map_epoch: u64,
        action_id: u64,
        handle: i32,
        owner: RemovalOwner,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemovalOwner {
    Created,
    WorldDrop,
    PawnItem(i32),
}

struct Transaction {
    refill: Refill,
    in_flight: bool,
    cancelled: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct OverlayLoadout {
    pub id: u64,
    pub items: Vec<String>,
    reconcile_weapons: bool,
}

#[derive(Default)]
pub struct EquipmentLifecycle {
    pub(crate) ammo_recovery: super::weapon_rules::AmmoRecovery,
    next_id: u64,
    next_action_id: u64,
    map_epoch: u64,
    transactions: HashMap<u64, Transaction>,
    births: HashMap<i32, (PlayerTask, BirthOutcome)>,
    overlays: HashMap<i32, (PlayerTask, OverlayLoadout)>,
    retiring: HashSet<i32>,
    retiring_pawn_items: HashMap<i32, i32>,
    world_drops: HashSet<i32>,
    retiring_world_drops: HashSet<i32>,
    ground_knife_slots: HashSet<i32>,
    removing: HashMap<i32, u64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BirthOutcome {
    Aborted,
    Committed,
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    RemovedSpent(RefillSelection),
    Completed,
    Rejected(PlayerFailure),
}

pub struct RefillResult {
    outcome: Outcome,
    created: Option<i32>,
    diagnostic: String,
}

pub enum ActionResult {
    Refilled(RefillResult),
    Removed(bool),
}

#[derive(Default)]
pub struct Completion {
    pub applied_refill: Option<(PlayerTask, GrenadeKind)>,
    pub next_tick: Option<(PlayerTask, u64)>,
    pub diagnostic: Option<String>,
}

impl EquipmentLifecycle {
    pub fn queue(&mut self, task: PlayerTask, player: LivePlayer, kind: GrenadeKind) -> (u64, Option<i32>) {
        let classname = kind.classname();
        let spent = s2sdk::GetClientWeapons(player.slot)
            .iter()
            .copied()
            .find(|handle| s2sdk::IsValidEntHandle(*handle) && s2sdk::GetEntityClassname(*handle).to_string() == classname);
        (self.queue_recorded(task, player, kind, spent), spent)
    }

    fn queue_recorded(&mut self, task: PlayerTask, player: LivePlayer, kind: GrenadeKind, spent: Option<i32>) -> u64 {
        if let Some(transaction) = self.transactions.values().find(|transaction| {
            !transaction.cancelled && transaction.refill.task == task && transaction.refill.player == player && transaction.refill.kind == kind
        }) {
            return transaction.refill.id;
        }
        self.next_id = self.next_id.checked_add(1).expect("grenade refill sequence exhausted");
        let refill = Refill {
            id: self.next_id,
            action_id: 0,
            map_epoch: self.map_epoch,
            task,
            player,
            kind,
            spent,
            stage: RefillStage::RemoveSpent,
        };
        self.transactions.insert(
            refill.id,
            Transaction {
                refill,
                in_flight: false,
                cancelled: false,
            },
        );
        refill.id
    }

    pub fn start(&mut self, id: u64) -> Option<Action> {
        let transaction = self.transactions.get_mut(&id)?;
        if transaction.cancelled || transaction.in_flight {
            return None;
        }
        self.next_action_id = self.next_action_id.checked_add(1).expect("equipment action sequence exhausted");
        transaction.refill.action_id = self.next_action_id;
        transaction.in_flight = true;
        Some(Action::Refill(transaction.refill))
    }

    pub fn current(&self, action: Action) -> bool {
        match action {
            Action::Refill(refill) => {
                refill.map_epoch == self.map_epoch
                    && self
                        .transactions
                        .get(&refill.id)
                        .is_some_and(|transaction| transaction.refill == refill && transaction.in_flight && !transaction.cancelled)
            }
            Action::Remove {
                map_epoch,
                action_id,
                handle,
                owner,
            } => {
                map_epoch == self.map_epoch
                    && match owner {
                        RemovalOwner::Created => self.retiring.contains(&handle),
                        RemovalOwner::WorldDrop => self.retiring_world_drops.contains(&handle),
                        RemovalOwner::PawnItem(pawn) => self.retiring_pawn_items.get(&handle) == Some(&pawn),
                    }
                    && self.removing.get(&handle) == Some(&action_id)
            }
        }
    }

    pub fn cancel(&mut self, id: u64) {
        if let Some(transaction) = self.transactions.get_mut(&id) {
            if transaction.in_flight {
                transaction.cancelled = true;
            } else {
                self.transactions.remove(&id);
            }
        }
    }

    pub fn cancel_action(&mut self, action: Action) {
        if let Action::Refill(refill) = action
            && self
                .transactions
                .get(&refill.id)
                .is_some_and(|transaction| transaction.refill == refill && transaction.in_flight)
        {
            self.cancel(refill.id);
        }
    }

    pub(crate) fn abort_birth(&mut self, task: PlayerTask) {
        self.births.insert(task.player.slot, (task, BirthOutcome::Aborted));
    }

    pub(crate) fn birth_aborted(&self, task: PlayerTask) -> bool {
        self.births.get(&task.player.slot) == Some(&(task, BirthOutcome::Aborted))
    }

    pub(crate) fn commit_birth(&mut self, task: PlayerTask) {
        self.births.insert(task.player.slot, (task, BirthOutcome::Committed));
    }

    pub(crate) fn birth_committed(&self, task: PlayerTask) -> bool {
        self.births.get(&task.player.slot) == Some(&(task, BirthOutcome::Committed))
    }

    pub(crate) fn pawn_item_retirement_pending(&self, pawn: u32) -> bool {
        self.retiring_pawn_items.values().any(|&owner| owner as u32 == pawn)
    }

    pub(crate) fn queue_overlay(&mut self, task: PlayerTask, items: Vec<String>, reconcile_weapons: bool) -> OverlayLoadout {
        self.next_id = self.next_id.checked_add(1).expect("overlay loadout sequence exhausted");
        let reconcile_weapons = reconcile_weapons || self.overlay_request(task).is_some_and(|request| request.reconcile_weapons);
        let request = OverlayLoadout {
            id: self.next_id,
            items,
            reconcile_weapons,
        };
        self.overlays.insert(task.player.slot, (task, request.clone()));
        request
    }

    pub(crate) fn overlay_request(&self, task: PlayerTask) -> Option<&OverlayLoadout> {
        self.overlays
            .get(&task.player.slot)
            .filter(|(owner, _)| *owner == task)
            .map(|(_, request)| request)
    }

    pub(crate) fn settle_overlay(&mut self, task: PlayerTask, id: u64) -> bool {
        if self.overlay_request(task).is_none_or(|request| request.id != id) {
            return false;
        }
        self.overlays.remove(&task.player.slot);
        true
    }

    pub fn cancel_player(&mut self, slot: i32) {
        self.births.remove(&slot);
        self.overlays.remove(&slot);
        self.cancel_matching(|refill| refill.task.player.slot == slot);
    }

    pub fn cancel_all(&mut self) {
        self.births.clear();
        self.overlays.clear();
        self.cancel_matching(|_| true);
        self.retiring_world_drops.extend(self.world_drops.drain());
        self.ground_knife_slots.clear();
    }

    pub fn claim_ground_knife_spawn(&mut self, slot: i32) -> bool {
        self.ground_knife_slots.insert(slot)
    }

    pub fn map_epoch(&self) -> u64 {
        self.map_epoch
    }

    pub fn record_world_drop(&mut self, map_epoch: u64, handle: i32, current_round: bool) {
        if self.map_epoch == map_epoch {
            if current_round {
                self.world_drops.insert(handle);
            } else {
                self.retiring_world_drops.insert(handle);
            }
        }
    }

    fn cancel_matching(&mut self, matches: impl Fn(&Refill) -> bool) {
        self.transactions.retain(|_, transaction| {
            if !matches(&transaction.refill) {
                return true;
            }
            transaction.cancelled = true;
            transaction.in_flight
        });
    }

    pub fn discard_map_state(&mut self) {
        self.ammo_recovery = Default::default();
        self.map_epoch = self.map_epoch.checked_add(1).expect("grenade refill map epoch exhausted");
        self.transactions.clear();
        self.births.clear();
        self.overlays.clear();
        self.retiring.clear();
        self.retiring_pawn_items.clear();
        self.world_drops.clear();
        self.retiring_world_drops.clear();
        self.ground_knife_slots.clear();
        self.removing.clear();
    }

    pub fn finish(&mut self, action: Action, result: ActionResult) -> Result<Completion, Fault> {
        match (action, result) {
            (Action::Refill(refill), ActionResult::Refilled(mut result)) => {
                if refill.map_epoch != self.map_epoch {
                    return Ok(Completion::default());
                }
                if !self
                    .transactions
                    .get(&refill.id)
                    .is_some_and(|transaction| transaction.refill == refill && transaction.in_flight)
                {
                    return Ok(Completion::default());
                }
                let mut transaction = self.transactions.remove(&refill.id).expect("matching refill exists");
                if transaction.cancelled && matches!(result.outcome, Outcome::Completed | Outcome::RemovedSpent(_)) {
                    result.outcome = Outcome::Rejected(PlayerFailure::stale("transaction cancelled during native action"));
                }
                let applied_refill = match result.outcome {
                    Outcome::RemovedSpent(selection) => {
                        transaction.refill.stage = RefillStage::Grant(selection);
                        transaction.in_flight = false;
                        self.transactions.insert(refill.id, transaction);
                        return Ok(Completion {
                            next_tick: Some((refill.task, refill.id)),
                            ..Completion::default()
                        });
                    }
                    Outcome::Rejected(error) => {
                        self.retiring.extend(result.created);
                        let stale = matches!(error, PlayerFailure::Stale(_));
                        let fault = error.into_fault(refill.task.player).with_grenade(refill.kind).context(format!(
                            "grenade refill round={:?} weapon={} spent_handle={:?} transaction={} action={}",
                            refill.task.round,
                            refill.kind.classname(),
                            refill.spent,
                            refill.id,
                            refill.action_id,
                        ));
                        if !stale {
                            return Err(fault);
                        }
                        result.diagnostic = fault.to_string();
                        None
                    }
                    Outcome::Completed => Some((refill.task, refill.kind)),
                };

                Ok(Completion {
                    applied_refill,
                    next_tick: None,
                    diagnostic: (!result.diagnostic.is_empty()).then_some(result.diagnostic),
                })
            }
            (
                Action::Remove {
                    map_epoch,
                    action_id,
                    handle,
                    owner,
                },
                ActionResult::Removed(gone),
            ) => {
                if map_epoch == self.map_epoch && self.removing.get(&handle) == Some(&action_id) {
                    self.removing.remove(&handle);
                    if gone {
                        match owner {
                            RemovalOwner::Created => {
                                self.retiring.remove(&handle);
                            }
                            RemovalOwner::WorldDrop => {
                                self.retiring_world_drops.remove(&handle);
                            }
                            RemovalOwner::PawnItem(_) => {
                                self.retiring_pawn_items.remove(&handle);
                            }
                        }
                    }
                }
                Ok(Completion::default())
            }
            (Action::Refill(refill), ActionResult::Removed(_)) => {
                if refill.map_epoch != self.map_epoch
                    || !self
                        .transactions
                        .get(&refill.id)
                        .is_some_and(|transaction| transaction.refill == refill && transaction.in_flight)
                {
                    return Ok(Completion::default());
                }
                self.transactions.remove(&refill.id);
                Err(Fault::operation_for_slot(
                    "grenade_refill.completion",
                    refill.player.slot,
                    format!("pawn={} spent={:?}: unexpected removal result", refill.player.pawn_handle, refill.spent),
                ))
            }
            (Action::Remove { handle, .. }, ActionResult::Refilled(result)) => {
                if !self.current(action) {
                    return Ok(Completion::default());
                }
                self.removing.remove(&handle);
                self.retiring.extend(result.created);
                Err(Fault::operation(
                    "equipment.removal",
                    format!(
                        "handle={handle} created={:?}: unexpected refill result: {}",
                        result.created, result.diagnostic
                    ),
                ))
            }
        }
    }

    pub(crate) fn retire_created(&mut self, handle: i32) {
        self.retiring.insert(handle);
    }

    pub fn cleanup_actions(&mut self) -> Vec<Action> {
        self.cleanup_actions_with(s2sdk::IsValidEntHandle)
    }

    fn cleanup_actions_with(&mut self, mut valid: impl FnMut(i32) -> bool) -> Vec<Action> {
        self.retiring.retain(|handle| valid(*handle));
        self.retiring_pawn_items.retain(|handle, _| valid(*handle));
        self.retiring_world_drops.retain(|handle| valid(*handle));
        self.removing.retain(|handle, _| {
            self.retiring.contains(handle) || self.retiring_pawn_items.contains_key(handle) || self.retiring_world_drops.contains(handle)
        });
        let mut actions = Vec::new();
        for (handle, owner) in self
            .retiring
            .iter()
            .map(|&handle| (handle, RemovalOwner::Created))
            .chain(self.retiring_world_drops.iter().map(|&handle| (handle, RemovalOwner::WorldDrop)))
            .chain(
                self.retiring_pawn_items
                    .iter()
                    .map(|(&handle, &pawn)| (handle, RemovalOwner::PawnItem(pawn))),
            )
        {
            if self.removing.contains_key(&handle) {
                continue;
            }
            self.next_action_id = self.next_action_id.checked_add(1).expect("equipment action sequence exhausted");
            self.removing.insert(handle, self.next_action_id);
            actions.push(Action::Remove {
                map_epoch: self.map_epoch,
                action_id: self.next_action_id,
                handle,
                owner,
            });
        }
        actions
    }

    pub fn is_clean(&self) -> bool {
        self.transactions.is_empty()
            && self.overlays.is_empty()
            && self.retiring.is_empty()
            && self.retiring_world_drops.is_empty()
            && self.retiring_pawn_items.is_empty()
            && self.removing.is_empty()
    }
}

pub fn refill_probe(grenade_event: bool) -> Probe {
    let mut probe = Probe::default();
    probe.require(grenade_event, "event:grenade_thrown");
    imports!(probe;
        __s2sdk_GetClientWeapons, __s2sdk_GetClientActiveWeapon, __s2sdk_GetEntityClassname,
        __s2sdk_IsValidEntHandle, __s2sdk_RemoveWeapon, __s2sdk_RemoveEntity, __s2sdk_GiveNamedItem,
        __s2sdk_SelectWeapon, __s2sdk_GetEntityOwner, __s2sdk_EntHandleToEntPointer, __s2sdk_GetEntSchemaEnt2,
    );
    probe.schema("CBaseCSGrenade", "m_hSwitchToWeaponAfterThrow");
    probe
}

pub fn execute(action: Action, mut current: impl FnMut() -> bool) -> ActionResult {
    match action {
        Action::Refill(refill) => ActionResult::Refilled(execute_refill(refill, current)),
        Action::Remove { handle, owner, .. } => {
            if !s2sdk::IsValidEntHandle(handle) {
                return ActionResult::Removed(true);
            }
            if !matches!(owner, RemovalOwner::Created) {
                let actual = s2sdk::GetEntityOwner(handle);
                if actual != -1 && !matches!(owner, RemovalOwner::PawnItem(pawn) if pawn == actual) {
                    return ActionResult::Removed(true);
                }
            }
            if current() {
                s2sdk::RemoveEntity(handle);
            }
            ActionResult::Removed(engine_removal_acknowledged(handle))
        }
    }
}

fn execute_refill(refill: Refill, mut current: impl FnMut() -> bool) -> RefillResult {
    let Refill { player, spent, kind, .. } = refill;
    let classname = kind.classname();
    let result = |outcome, created, diagnostic: &str| RefillResult {
        outcome,
        created,
        diagnostic: diagnostic.into(),
    };
    let reject = |error, created| result(Outcome::Rejected(error), created, "");
    let mut valid = || current() && LivePlayer::resolve(player.slot) == Some(player);
    if !valid() {
        return reject(PlayerFailure::stale("player or task changed before refill"), None);
    }
    let inventory = s2sdk::GetClientWeapons(player.slot).iter().copied().collect::<Vec<_>>();
    let active_before = s2sdk::GetClientActiveWeapon(player.slot);
    let owned = |handle| inventory.contains(&handle) && s2sdk::IsValidEntHandle(handle);
    let selection = match refill.stage {
        RefillStage::RemoveSpent => {
            let handle = spent_grenade_owned(spent, inventory.iter().copied())
                .filter(|handle| s2sdk::IsValidEntHandle(*handle) && s2sdk::GetEntityClassname(*handle).as_str() == classname);
            if let Some(handle) = handle {
                let preserve_active = if active_before != handle {
                    owned(active_before).then_some(active_before)
                } else {
                    // SelectItem may have queued the player's switch on the grenade
                    // instead of changing the active handle during the throw.
                    let weapon = s2sdk::EntHandleToEntPointer(handle);
                    let target = s2sdk::GetEntSchemaEnt2(weapon, &Str::from_str("CBaseCSGrenade"), &Str::from_str("m_hSwitchToWeaponAfterThrow"), 0);
                    (target != handle && owned(target)).then_some(target)
                };
                s2sdk::RemoveWeapon(player.slot, handle);
                if !valid() {
                    return reject(PlayerFailure::stale("task changed during spent weapon removal"), None);
                }
                if s2sdk::GetClientWeapons(player.slot).iter().any(|current| *current == handle) {
                    return reject(
                        PlayerFailure::observed("grenade_refill", "spent_removal_failed", "spent item remained in inventory after removal"),
                        None,
                    );
                }
                // Grant in a later game tick. The engine must finish the old
                // grenade's throw/holster before we hand it a replacement.
                let active_after_remove = s2sdk::GetClientActiveWeapon(player.slot);
                return result(
                    Outcome::RemovedSpent(RefillSelection {
                        active_after_remove,
                        preserve_active,
                    }),
                    None,
                    "",
                );
            }
            // The native path already took away the spent grenade. This work
            // was dispatched after the throw, so there is nothing to detach.
            RefillSelection {
                active_after_remove: active_before,
                preserve_active: Some(active_before),
            }
        }
        RefillStage::Grant(selection) => selection,
    };
    let preserve = selection.preserve(active_before, owned);
    let replacement = s2sdk::GiveNamedItem(player.slot, &Str::from_str(classname));
    let returned_class = grant_class(player, replacement);
    let mut created = Vec::new();
    track_created_weapon(&mut created, spent.as_slice(), &inventory, replacement, returned_class.as_deref());
    let created = created.first().map(|(handle, _)| *handle);
    if !valid() {
        return reject(PlayerFailure::stale("task changed during replacement grant"), created);
    }
    if created != Some(replacement)
        || !s2sdk::GetClientWeapons(player.slot).iter().any(|current| *current == replacement)
        || returned_class.as_deref() != Some(classname)
    {
        return reject(
            PlayerFailure::observed(
                "grenade_refill",
                "invalid_item_handle",
                format!("GiveNamedItem returned unusable handle={replacement}"),
            ),
            created,
        );
    }
    let selected_after_give = s2sdk::GetClientActiveWeapon(player.slot);
    let selected_after_refill = preserve.unwrap_or(replacement);
    if selected_after_give != selected_after_refill {
        s2sdk::SelectWeapon(player.slot, selected_after_refill);
    }
    if !valid() {
        return reject(PlayerFailure::stale("task changed during replacement selection"), created);
    }
    let active_after = s2sdk::GetClientActiveWeapon(player.slot);
    if active_after != selected_after_refill {
        return reject(
            PlayerFailure::observed(
                "grenade_refill",
                "active_weapon_mismatch",
                format!("active weapon remained {active_after}, expected {selected_after_refill}"),
            ),
            created,
        );
    }
    if spent.is_some_and(|handle| s2sdk::GetClientWeapons(player.slot).iter().any(|current| *current == handle)) {
        return reject(
            PlayerFailure::observed("grenade_refill", "spent_item_present", "spent item remained in inventory"),
            created,
        );
    }
    if !crate::logging::debug_enabled() {
        return result(Outcome::Completed, created, "");
    }
    result(
        Outcome::Completed,
        created,
        &format!(
            "grenade replenished slot={} weapon={classname} old_handle={spent:?} new_handle={replacement} active_before={active_before} active_after_give={selected_after_give} active_after={active_after} transaction={} action={}",
            player.slot, refill.id, refill.action_id,
        ),
    )
}

fn spent_grenade_owned(thrown: Option<i32>, mut inventory: impl Iterator<Item = i32>) -> Option<i32> {
    thrown.filter(|handle| inventory.any(|current| current == *handle))
}

fn shared_item_definition(requested: &str) -> Option<u16> {
    match requested {
        "weapon_m4a1_silencer" => Some(60),
        "weapon_m4a1" => Some(16),
        "weapon_revolver" => Some(64),
        "weapon_deagle" => Some(1),
        "weapon_usp_silencer" => Some(61),
        "weapon_hkp2000" => Some(32),
        "weapon_mp5sd" => Some(23),
        "weapon_mp7" => Some(33),
        _ => None,
    }
}

fn item_identity_matches(requested: &str, returned_class: Option<&str>, actual: u16) -> bool {
    match shared_item_definition(requested) {
        Some(expected) => expected == actual && returned_class == shared_item_classname(requested),
        None => returned_class_matches_requested(requested, returned_class),
    }
}

fn returned_class_matches_requested(requested: &str, returned_class: Option<&str>) -> bool {
    returned_class == Some(requested) || (requested == "weapon_knife_t" && returned_class == Some("weapon_knife"))
}

fn granted_item_matches(requested: &str, returned_class: Option<&str>, actual_definition: Option<u16>) -> bool {
    match shared_item_definition(requested) {
        Some(expected) => actual_definition == Some(expected) && returned_class == shared_item_classname(requested),
        None => returned_class == Some(requested),
    }
}

pub(crate) fn item_definition_diagnostic(actual_definition: Option<u16>) -> String {
    actual_definition.map_or_else(|| "not-read".to_owned(), |definition| definition.to_string())
}

fn shared_item_classname(requested: &str) -> Option<&'static str> {
    match requested {
        "weapon_m4a1_silencer" | "weapon_m4a1" => Some("weapon_m4a1"),
        "weapon_revolver" | "weapon_deagle" => Some("weapon_deagle"),
        "weapon_usp_silencer" | "weapon_hkp2000" => Some("weapon_hkp2000"),
        "weapon_mp5sd" | "weapon_mp7" => Some("weapon_mp7"),
        _ => None,
    }
}

pub(crate) fn kill_loadout_candidate_matches_classname(requested: &str, classname: &str) -> bool {
    let Some(classname_for_id) = item_id(requested).and_then(item_classname) else {
        return false;
    };
    shared_item_classname(classname_for_id).unwrap_or(classname_for_id) == classname
}

pub(crate) fn kill_loadout_source_weapon(classname: &str) -> bool {
    item_id(classname).is_some_and(|id| weapon_slot(id).is_some())
}

pub(crate) fn give_name_for_original(classname: &str, item_definition: u16) -> Option<String> {
    match (classname, item_definition) {
        ("weapon_m4a1", 60) => Some("weapon_m4a1_silencer".into()),
        ("weapon_m4a1", 16) => Some("weapon_m4a1".into()),
        ("weapon_deagle", 64) => Some("weapon_revolver".into()),
        ("weapon_deagle", 1) => Some("weapon_deagle".into()),
        ("weapon_hkp2000", 61) => Some("weapon_usp_silencer".into()),
        ("weapon_hkp2000", 32) => Some("weapon_hkp2000".into()),
        ("weapon_mp7", 23) => Some("weapon_mp5sd".into()),
        ("weapon_mp7", 33) => Some("weapon_mp7".into()),
        ("weapon_m4a1" | "weapon_deagle" | "weapon_hkp2000" | "weapon_mp7", _) => None,
        _ => Some(classname.to_owned()),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct WeaponSnapshot {
    handle: i32,
    classname: String,
    item_definition: u16,
    give_name: String,
}

fn weapon_snapshot(
    handle: i32,
    classname: String,
    item_definition_reader: unsafe extern "C" fn(i32) -> u16,
) -> Result<WeaponSnapshot, PlayerFailure> {
    let item_definition = unsafe { item_definition_reader(handle) };
    let Some(give_name) = give_name_for_original(&classname, item_definition) else {
        return Err(PlayerFailure::failed(
            "loadout.snapshot",
            format!("cannot restore shared-class weapon {classname} with item definition {item_definition}"),
        ));
    };
    Ok(WeaponSnapshot {
        handle,
        classname,
        item_definition,
        give_name,
    })
}

pub(super) struct OverlayWeapon {
    handle: i32,
    classname: String,
    item_definition: u16,
}

fn overlay_drop_owned(pawn: i32, handle: i32) -> bool {
    s2sdk::IsValidEntHandle(handle) && {
        let owner = s2sdk::GetEntityOwner(handle);
        owner == -1 || owner == pawn
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OverlayWeaponLocation {
    Equipped,
    LooseKnife,
}

fn overlay_weapon_location(
    player: LivePlayer,
    receipt: &OverlayWeapon,
    read_definition: unsafe extern "C" fn(i32) -> u16,
) -> Option<OverlayWeaponLocation> {
    let handle = receipt.handle;
    if !s2sdk::IsValidEntHandle(handle)
        || receipt.classname != s2sdk::GetEntityClassname(handle).as_str()
        || receipt.item_definition != unsafe { read_definition(handle) }
    {
        return None;
    }
    let owner = s2sdk::GetEntityOwner(handle);
    if owner == player.pawn_handle && s2sdk::GetClientWeapons(player.slot).iter().any(|&owned| owned == handle) {
        Some(OverlayWeaponLocation::Equipped)
    } else if (owner == -1 || owner == player.pawn_handle) && is_knife_classname(&receipt.classname) {
        Some(OverlayWeaponLocation::LooseKnife)
    } else {
        None
    }
}

fn remove_overlay_ground_item(pawn: i32, handle: i32, current: &impl Fn() -> bool) -> PlayerResult<()> {
    super::run_equipment_action(current, || s2sdk::RemoveEntity(handle))?;
    if !engine_removal_acknowledged(handle) && overlay_drop_owned(pawn, handle) {
        return Err(PlayerFailure::failed(
            "loadout.overlay_remove",
            format!("native removal did not retire ground knife {handle}"),
        ));
    }
    Ok(())
}

fn snapshot_matches(snapshot: &WeaponSnapshot, classname: &str, item_definition: u16) -> bool {
    snapshot.classname == classname && snapshot.item_definition == item_definition
}

struct WeaponReadback<'a> {
    valid: bool,
    handle: i32,
    owner: i32,
    inventory: &'a [i32],
    classname: &'a str,
    item_definition: u16,
    player_owner: i32,
}

#[derive(Clone, Copy)]
struct UpgradeWeaponReadback<'a> {
    valid: bool,
    handle: i32,
    owner: i32,
    inventory: &'a [i32],
    classname: &'a str,
    item_definition: u16,
    player_owner: i32,
    active: i32,
}

fn upgrade_weapon_readback_matches(requested: &str, readback: UpgradeWeaponReadback<'_>) -> bool {
    readback.valid
        && readback.owner == readback.player_owner
        && readback.inventory.contains(&readback.handle)
        && item_identity_matches(requested, Some(readback.classname), readback.item_definition)
        && readback.active == readback.handle
}

pub(super) struct EquipmentReplacement {
    overlay: Option<u64>,
    previous: Vec<WeaponSnapshot>,
    created: Vec<(i32, String)>,
    retiring: Vec<i32>,
    pending_grant: Option<(i32, Vec<i32>)>,
    pending_confirmation: Option<PendingEquipmentGrant>,
    last_grant: Option<(i32, EquipmentGrantOutcome, bool)>,
    rollback_ready: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingEquipmentGrant {
    pub(crate) handle: i32,
    pub(crate) requested: String,
    pub(crate) expected_definition: Option<u16>,
    pub(crate) team: i32,
    pub(crate) issued_tick: i32,
}

pub(crate) fn confirmation_due(issued_tick: i32, current_tick: i32) -> bool {
    issued_tick >= 0 && current_tick > issued_tick
}

#[derive(Clone, Copy)]
pub(super) struct EquipmentGrantReadback<'a> {
    pub valid: bool,
    pub handle: i32,
    pub owner: i32,
    pub inventory: &'a [i32],
    pub classname: &'a str,
    pub item_definition: u16,
    pub player_owner: i32,
}

fn pending_equipment_grant_matches(pending: &PendingEquipmentGrant, readback: EquipmentGrantReadback<'_>) -> bool {
    readback.valid
        && readback.owner == readback.player_owner
        && readback.inventory.contains(&readback.handle)
        && pending.expected_definition.is_none_or(|expected| expected == readback.item_definition)
        && item_identity_matches(&pending.requested, Some(readback.classname), readback.item_definition)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EquipmentGrantOutcome {
    InInventory,
    Duplicate,
    NotInInventory,
}

impl super::Effect {
    pub(super) fn retire_overlay_weapons(&mut self, lifecycle: &mut EquipmentLifecycle) {
        if let Some(replacement) = &mut self.replacement {
            // A partial replacement may have removed an earlier grant. Don't restore that
            // grant as part of undoing the unfinished operation during effect retirement.
            replacement
                .previous
                .retain(|weapon| !self.overlay_weapons.iter().any(|owned| owned.handle == weapon.handle));
        }
        let pawn = self.player.pawn_handle;
        lifecycle.retiring_pawn_items.extend(
            self.overlay_weapons
                .drain(..)
                .map(|weapon| (weapon.handle, pawn))
                .chain(self.overlay_ground_knives.drain(..).map(|handle| (handle, pawn))),
        );
    }

    pub(crate) fn overlay_loadout_id(&self) -> Option<u64> {
        self.replacement.as_ref()?.overlay
    }

    pub(crate) fn apply_overlay_loadout(&mut self, request: &OverlayLoadout, current: impl Fn() -> bool) -> PlayerResult<()> {
        super::ensure_equipment_action_current(&current)?;
        let player = self.player;
        if LivePlayer::resolve(player.slot) != Some(player) {
            return Err(PlayerFailure::stale("player identity changed before applying an overlay loadout"));
        }
        let mut loadout = self.state.loadout.clone();
        let team = s2sdk::GetClientTeam(player.slot);
        let read_definition = unsafe { __s2sdk_GetWeaponItemDefinition }.expect("required native ABI checked at startup");
        // Retire only the entities this overlay path actually created, never an item already present at grant time.
        for index in (0..self.overlay_weapons.len()).rev() {
            let receipt = &self.overlay_weapons[index];
            let handle = receipt.handle;
            let Some(location) = overlay_weapon_location(player, receipt, read_definition) else {
                self.overlay_weapons.remove(index);
                continue;
            };
            let keep = (loadout.knives > 0 && is_knife_classname(&receipt.classname))
                || request
                    .items
                    .iter()
                    .filter_map(|item| item_classname(item))
                    .any(|requested| item_identity_matches(team_weapon(requested, team), Some(&receipt.classname), receipt.item_definition));
            if keep {
                continue;
            }
            if location == OverlayWeaponLocation::Equipped {
                super::run_equipment_action(&current, || s2sdk::RemoveWeapon(player.slot, handle))?;
                if LivePlayer::resolve(player.slot) != Some(player) {
                    return Err(PlayerFailure::stale("player changed during overlay equipment removal"));
                }
            }
            match overlay_weapon_location(player, receipt, read_definition) {
                Some(OverlayWeaponLocation::Equipped) => {
                    return Err(PlayerFailure::failed(
                        "loadout.overlay_remove",
                        format!("native removal did not detach grant weapon {handle}"),
                    ));
                }
                Some(OverlayWeaponLocation::LooseKnife) => remove_overlay_ground_item(player.pawn_handle, handle, &current)?,
                None => {}
            }
            self.overlay_weapons.remove(index);
        }
        self.reconcile_overlay_ground_knives(team, &current)?;
        let mode_id = self.mode_id.clone();
        // Knife-only changes don't clear or refill the player's existing firearms.
        let items = if request.reconcile_weapons {
            request.items.as_slice()
        } else {
            loadout.clear = false;
            &[]
        };
        let result = self.replace_equipment_inner(items, &loadout, &mode_id, &current);
        if let Some(replacement) = &mut self.replacement {
            replacement.overlay = Some(request.id);
        }
        result
    }

    fn reconcile_overlay_ground_knives(&mut self, team: s2sdk::CSTeam, current: &impl Fn() -> bool) -> PlayerResult<()> {
        let pawn = self.player.pawn_handle;
        let desired = usize::from(self.state.loadout.knives.saturating_sub(1).saturating_sub(self.birth_ground_knives));
        let knives = &mut self.overlay_ground_knives;
        while knives.len() > desired {
            let handle = knives[knives.len() - 1];
            if overlay_drop_owned(pawn, handle) {
                remove_overlay_ground_item(pawn, handle, current)?;
            }
            knives.pop();
        }
        let missing = (desired - knives.len()) as u8;
        if missing != 0 {
            super::ensure_equipment_action_current(current)?;
            let origin = s2sdk::GetEntityAbsOrigin(pawn);
            for position in ground_knife_positions(origin, missing) {
                super::ensure_equipment_action_current(current)?;
                let handle = crate::imomoe_native_base::CreateWorldItem(ground_knife_definition(team), &position, false);
                if handle == -1 {
                    return Err(PlayerFailure::failed("loadout.overlay_knife", "world knife could not be created"));
                }
                // Record the handle before revalidation so cleanup owns it even if the native call retired the action.
                knives.push(handle);
                super::ensure_equipment_action_current(current)?;
            }
        }
        Ok(())
    }

    pub(crate) fn commit_overlay_loadout(&mut self) {
        let Some(replacement) = self.replacement.take() else { return };
        let read_definition = unsafe { __s2sdk_GetWeaponItemDefinition }.expect("required native ABI checked at startup");
        self.overlay_weapons
            .retain(|receipt| overlay_weapon_location(self.player, receipt, read_definition).is_some());
        self.overlay_weapons
            .extend(replacement.created.into_iter().filter_map(|(handle, classname)| {
                if !s2sdk::IsValidEntHandle(handle)
                    || s2sdk::GetEntityOwner(handle) != self.player.pawn_handle
                    || !s2sdk::GetClientWeapons(self.player.slot).iter().any(|&owned| owned == handle)
                    || s2sdk::GetEntityClassname(handle).as_str() != classname
                {
                    return None;
                }
                Some(OverlayWeapon {
                    handle,
                    classname,
                    item_definition: unsafe { read_definition(handle) },
                })
            }));
    }

    pub(super) fn replace_equipment_inner(
        &mut self,
        equipment: &[String],
        loadout: &v2::LoadoutPack,
        mode_id: &str,
        current: &impl Fn() -> bool,
    ) -> Result<(), PlayerFailure> {
        self.replace_equipment_targets(equipment, loadout, mode_id, None, current)
    }

    pub(super) fn replace_weapon_inner(
        &mut self,
        target: i32,
        equipment: &[String],
        loadout: &v2::LoadoutPack,
        mode_id: &str,
        current: &impl Fn() -> bool,
    ) -> Result<(), PlayerFailure> {
        self.replace_equipment_targets(equipment, loadout, mode_id, Some(target), current)
    }

    fn replace_equipment_targets(
        &mut self,
        equipment: &[String],
        loadout: &v2::LoadoutPack,
        mode_id: &str,
        target: Option<i32>,
        current: &impl Fn() -> bool,
    ) -> Result<(), PlayerFailure> {
        if LivePlayer::resolve(self.player.slot) != Some(self.player) {
            return Err(PlayerFailure::stale("player identity changed before replacing equipment"));
        }
        let team = s2sdk::GetClientTeam(self.player.slot);
        let clear_weapons = target.is_some() || loadout.clear;
        let give_weapons = target.is_some() || !equipment.is_empty();
        let give_knife = target.is_none() && loadout.knives > 0;
        let inventory = s2sdk::GetClientWeapons(self.player.slot)
            .iter()
            .copied()
            .filter(|handle| s2sdk::IsValidEntHandle(*handle))
            .map(|handle| (handle, s2sdk::GetEntityClassname(handle).to_string()))
            .collect::<Vec<_>>();
        let mut equipment_ids = if give_weapons { equipment.to_vec() } else { Vec::new() };
        let preserve_knife = give_knife
            .then(|| {
                inventory
                    .iter()
                    .find(|(_, classname)| is_knife_classname(classname))
                    .map(|(handle, _)| *handle)
            })
            .flatten();
        if give_knife && !equipment_ids.iter().any(|item| item == "knife") && preserve_knife.is_none() {
            equipment_ids.push("knife".into());
        }
        let mut equipment_to_give = equipment_ids
            .into_iter()
            .map(|item| {
                item_classname(&item)
                    .map(str::to_owned)
                    .ok_or_else(|| PlayerFailure::failed("loadout.prepare", format!("validated equipment item has no engine classname: {item}")))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let previous_targets = if let Some(target) = target {
            let Some(requested) = equipment_to_give.first() else {
                return Err(PlayerFailure::stale("upgrade has no replacement weapon"));
            };
            upgrade_replacement_targets(&inventory, target, team_weapon(requested, team))
                .ok_or_else(|| PlayerFailure::stale("upgrade target is no longer a valid owned weapon"))?
        } else if clear_weapons {
            replacement_targets(inventory.clone(), preserve_knife)
        } else {
            Vec::new()
        };
        if self.replacement.is_some() {
            return Err(PlayerFailure::failed("loadout.grant", "previous loadout replacement remains unsettled"));
        }
        let item_definition_reader = unsafe { __s2sdk_GetWeaponItemDefinition }.expect("required native ABI checked at startup");
        let previous = previous_targets
            .into_iter()
            .map(|(handle, classname)| weapon_snapshot(handle, classname, item_definition_reader))
            .collect::<Result<Vec<_>, _>>()?;
        if target.is_none() && !clear_weapons {
            equipment_to_give.retain(|requested| !inventory_has_item(&inventory, team_weapon(requested, team), Some(item_definition_reader)));
        }
        if previous.is_empty() && equipment_to_give.is_empty() {
            return Ok(());
        }
        self.replacement = Some(EquipmentReplacement {
            overlay: None,
            previous,
            created: Vec::new(),
            retiring: Vec::new(),
            pending_grant: None,
            pending_confirmation: None,
            last_grant: None,
            rollback_ready: false,
        });
        let previous = self.replacement.as_ref().expect("loadout transaction exists").previous.clone();
        for original in previous {
            super::run_equipment_action(current, || s2sdk::RemoveWeapon(self.player.slot, original.handle))?;
            if LivePlayer::resolve(self.player.slot) != Some(self.player) {
                return Err(PlayerFailure::stale("player changed during loadout removal"));
            }
            if s2sdk::GetClientWeapons(self.player.slot)
                .iter()
                .any(|current| *current == original.handle)
            {
                return Err(PlayerFailure::failed("loadout.remove", "engine did not remove the previous loadout"));
            }
        }
        let requests = equipment_requests(equipment_to_give);
        self.grant_equipment_items(&requests, loadout, mode_id, target, team, current)?;
        Ok(())
    }

    pub(super) fn grant_equipment_items(
        &mut self,
        requests: &[EquipmentRequest],
        loadout: &v2::LoadoutPack,
        mode_id: &str,
        target: Option<i32>,
        team: s2sdk::CSTeam,
        current: &impl Fn() -> bool,
    ) -> Result<(), PlayerFailure> {
        let item_definition_reader = unsafe { __s2sdk_GetWeaponItemDefinition }.expect("required native ABI checked at startup");
        for (position, request) in requests.iter().enumerate() {
            let equipment_index = request.index;
            let requested = request.classname.as_str();
            let name = team_weapon(requested, team);
            let allow_collision = request.allow_collision;
            let verify_upgrade_identity = target.is_some();
            let expected_definition = shared_item_definition(name);
            let definition_reader = if (allow_collision || verify_upgrade_identity) && expected_definition.is_some() {
                Some(item_definition_reader)
            } else {
                None
            };
            let inventory_before = s2sdk::GetClientWeapons(self.player.slot).iter().copied().collect::<Vec<_>>();
            let replacement = self.replacement.as_mut().expect("loadout transaction exists");
            let (handle, returned_class) = replacement.give_and_record(
                inventory_before,
                current,
                || s2sdk::GiveNamedItem(self.player.slot, &Str::from_str(name)),
                |handle| grant_class(self.player, handle),
            )?;
            let handle_valid = returned_class.is_some();
            if LivePlayer::resolve(self.player.slot) != Some(self.player) {
                return Err(PlayerFailure::stale("player changed during loadout grant"));
            }
            let actual_definition = if handle_valid {
                definition_reader.map(|read| unsafe { read(handle) })
            } else {
                None
            };
            let requested_item_matches = if allow_collision || verify_upgrade_identity {
                granted_item_matches(name, returned_class.as_deref(), actual_definition)
            } else {
                returned_class.as_deref() == Some(name)
            };
            let grant_name = if allow_collision || verify_upgrade_identity {
                requested_item_matches.then_some(name)
            } else {
                returned_class.as_deref()
            };
            let inventory = s2sdk::GetClientWeapons(self.player.slot);
            let observed_inventory = || {
                inventory
                    .iter()
                    .copied()
                    .filter(|current| s2sdk::IsValidEntHandle(*current))
                    .map(|current| (current, s2sdk::GetEntityClassname(current).to_string()))
                    .collect::<Vec<_>>()
            };
            let handle_in_inventory = handle_valid && inventory.iter().any(|current| *current == handle);
            let matching_inventory_handle = inventory.iter().copied().find(|current| {
                s2sdk::IsValidEntHandle(*current)
                    && if allow_collision {
                        let definition = definition_reader.map_or(0, |read| unsafe { read(*current) });
                        item_identity_matches(name, Some(&s2sdk::GetEntityClassname(*current).to_string()), definition)
                    } else {
                        s2sdk::GetEntityClassname(*current).to_string() == name
                    }
            });
            let returned_class_matches = returned_class_matches_requested(name, returned_class.as_deref())
                || shared_item_classname(name).is_some_and(|classname| returned_class.as_deref() == Some(classname));
            if !allow_collision && !verify_upgrade_identity && handle_valid && !handle_in_inventory && returned_class_matches {
                let issued_tick = s2sdk::GetGameTickCount();
                if issued_tick < 0 {
                    return Err(PlayerFailure::observed(
                        "loadout.grant",
                        "invalid_confirmation_tick",
                        format!("item={name} handle={handle}: cannot defer equipment confirmation at invalid tick {issued_tick}"),
                    ));
                }
                self.replacement.as_mut().expect("loadout transaction exists").pending_confirmation = Some(PendingEquipmentGrant {
                    handle,
                    requested: name.to_owned(),
                    expected_definition,
                    team: team as i32,
                    issued_tick,
                });
                crate::logging::emit!(
                    Debug,
                    "equipment",
                    "loadout grant deferred slot={} mode={} equipment[{equipment_index}] requested={name} handle={handle} returned_class={} expected_definition={expected_definition:?} actual_definition=not-read inventory={current_weapons:?} tick={issued_tick}",
                    self.player.slot,
                    mode_id,
                    returned_class.as_deref().unwrap_or("<invalid-handle>"),
                    current_weapons = observed_inventory(),
                );
                self.pending_loadout = Some(super::PendingLoadout {
                    mode_id: mode_id.to_owned(),
                    loadout: loadout.clone(),
                    team,
                    remaining: requests[position + 1..].to_vec(),
                });
                return Ok(());
            }
            let outcome = equipment_grant_outcome(
                allow_collision || (verify_upgrade_identity && handle_valid && requested_item_matches),
                handle_valid,
                grant_name,
                name,
                handle_in_inventory,
                matching_inventory_handle.is_some(),
            )
            .map_err(|reason| {
                let detail = format!(
                    "loadout grant failed mode={} equipment[{equipment_index}] requested={name} handle={handle} returned_class={} expected_definition={expected_definition:?} actual_definition={} current_weapons={:?}: {reason}",
                    mode_id,
                    returned_class.as_deref().unwrap_or("<invalid-handle>"),
                    item_definition_diagnostic(actual_definition),
                    observed_inventory(),
                );
                PlayerFailure::observed("loadout.grant", reason, detail)
            })?;
            self.replacement.as_mut().expect("loadout transaction exists").last_grant = Some((handle, outcome, requested_item_matches));
            if outcome != EquipmentGrantOutcome::InInventory || (allow_collision && returned_class.as_deref() != Some(name)) {
                crate::logging::emit!(
                    Debug,
                    "equipment",
                    "loadout grant slot={} mode={} draw={} requested={name} handle={handle} returned_class={} expected_definition={expected_definition:?} actual_definition={actual_definition_label} outcome={outcome:?} inventory={current_weapons:?}",
                    self.player.slot,
                    mode_id,
                    equipment_index + 1,
                    returned_class.as_deref().unwrap_or("<invalid-handle>"),
                    actual_definition_label = item_definition_diagnostic(actual_definition),
                    current_weapons = observed_inventory(),
                );
            }
            if target.is_some() && is_loadout_firearm(name) {
                select_upgrade_firearm(
                    self.player.slot,
                    handle,
                    name,
                    current,
                    || LivePlayer::resolve(self.player.slot) == Some(self.player),
                    s2sdk::SelectWeapon,
                    s2sdk::GetClientActiveWeapon,
                )?;
                let valid = s2sdk::IsValidEntHandle(handle);
                let classname = valid.then(|| s2sdk::GetEntityClassname(handle).to_string());
                let owner = if valid { s2sdk::GetEntityOwner(handle) } else { -1 };
                let item_definition = if valid { unsafe { item_definition_reader(handle) } } else { 0 };
                let inventory = s2sdk::GetClientWeapons(self.player.slot).iter().copied().collect::<Vec<_>>();
                let active = s2sdk::GetClientActiveWeapon(self.player.slot);
                if LivePlayer::resolve(self.player.slot) != Some(self.player) {
                    return Err(PlayerFailure::stale("player changed during upgrade weapon readback"));
                }
                super::ensure_equipment_action_current(current)?;
                let readback = UpgradeWeaponReadback {
                    valid,
                    handle,
                    owner,
                    inventory: &inventory,
                    classname: classname.as_deref().unwrap_or_default(),
                    item_definition,
                    player_owner: self.player.pawn_handle,
                    active,
                };
                if !upgrade_weapon_readback_matches(name, readback) {
                    return Err(PlayerFailure::failed(
                        "loadout.upgrade",
                        format!(
                            "upgrade weapon readback failed: requested={name} handle={handle} valid={valid} owner={owner} pawn={} in_inventory={} classname={} item_definition={item_definition} active={active}",
                            self.player.pawn_handle,
                            inventory.contains(&handle),
                            classname.as_deref().unwrap_or("<invalid-handle>"),
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    pub(crate) fn cancel_loadout(&mut self, refills: &mut EquipmentLifecycle, restore_inventory: bool) {
        self.pending_loadout = None;
        self.ground_knife_origin = None;
        let Some(replacement) = self.replacement.as_mut() else { return };
        replacement.account_grant(self.player);
        replacement.retire_created(refills, self.player.pawn_handle);
        replacement.rollback_ready = false;
        if replacement.removals_complete(refills) {
            if restore_inventory && LivePlayer::resolve(self.player.slot) == Some(self.player) {
                replacement.rollback_ready = true;
            } else {
                self.replacement = None;
            }
        }
    }

    pub(crate) fn advance_loadout_rollback(&mut self, refills: &EquipmentLifecycle) {
        if let Some(replacement) = self.replacement.as_mut()
            && !replacement.retiring.is_empty()
            && replacement.removals_complete(refills)
        {
            replacement.rollback_ready = true;
        }
    }
}

fn replaces_weapon(name: &str) -> bool {
    name != "weapon_c4"
}

#[cfg(test)]
fn team_filter_matches(filter: funrounds_core::TeamFilter, team: s2sdk::CSTeam) -> bool {
    filter.matches(team as i32)
}

fn inventory_has_knife(inventory: &[(i32, String)]) -> bool {
    inventory.iter().any(|(_, name)| is_knife_classname(name))
}

pub(crate) fn active_knife(player: LivePlayer) -> Option<i32> {
    let handle = s2sdk::GetClientActiveWeapon(player.slot);
    (live_entity_pointer(handle).is_some()
        && s2sdk::GetEntityOwner(handle) == player.pawn_handle
        && is_knife_classname(s2sdk::GetEntityClassname(handle).as_str()))
    .then_some(handle)
}

pub(crate) fn is_knife_classname(name: &str) -> bool {
    item_id(name) == Some("knife")
}

fn inventory_has_item(inventory: &[(i32, String)], requested: &str, item_definition_reader: Option<unsafe extern "C" fn(i32) -> u16>) -> bool {
    if matches!(requested, "weapon_knife" | "weapon_knife_t") {
        return inventory_has_knife(inventory);
    }
    inventory.iter().any(|(handle, classname)| {
        let definition = item_definition_reader.map_or(0, |read| unsafe { read(*handle) });
        item_identity_matches(requested, Some(classname), definition)
    })
}

fn replacement_targets(weapons: impl IntoIterator<Item = (i32, String)>, preserve_knife: Option<i32>) -> Vec<(i32, String)> {
    weapons
        .into_iter()
        .filter(|(handle, name)| Some(*handle) != preserve_knife && replaces_weapon(name))
        .collect()
}

fn upgrade_replacement_targets(weapons: &[(i32, String)], target: i32, requested: &str) -> Option<Vec<(i32, String)>> {
    let target = weapons.iter().find(|(handle, name)| *handle == target && upgrade_target(name))?;
    let target_slot = match item_id(requested).and_then(weapon_slot) {
        Some(slot @ (WeaponSlot::Primary | WeaponSlot::Secondary)) => Some(slot),
        _ => None,
    };
    let mut removed = vec![target.clone()];
    if let Some(target_slot) = target_slot {
        for weapon in weapons
            .iter()
            .filter(|(handle, name)| *handle != target.0 && item_id(name).and_then(weapon_slot) == Some(target_slot))
        {
            if !removed.iter().any(|(handle, _)| *handle == weapon.0) {
                removed.push(weapon.clone());
            }
        }
    }
    // Healthshot purchases permit one owned item; replace an existing one before
    // granting the new reward so the upgrade can track its own entity.
    if item_id(requested) == Some("healthshot") {
        removed.extend(
            weapons
                .iter()
                .filter(|(handle, name)| *handle != target.0 && item_id(name) == Some("healthshot"))
                .cloned(),
        );
    }
    Some(removed)
}

fn upgrade_target(name: &str) -> bool {
    kill_loadout_source_weapon(name)
}

fn is_loadout_firearm(name: &str) -> bool {
    matches!(item_id(name).and_then(weapon_slot), Some(WeaponSlot::Primary | WeaponSlot::Secondary))
}

fn select_upgrade_firearm(
    slot: i32,
    handle: i32,
    name: &str,
    current: &impl Fn() -> bool,
    player_current: impl Fn() -> bool,
    select_weapon: impl FnOnce(i32, i32),
    active_weapon: impl FnOnce(i32) -> i32,
) -> Result<(), PlayerFailure> {
    if !is_loadout_firearm(name) {
        return Ok(());
    }
    super::run_equipment_action(current, || select_weapon(slot, handle))?;
    if !player_current() {
        return Err(PlayerFailure::stale("player changed during upgrade weapon selection"));
    }
    let active = active_weapon(slot);
    if active != handle {
        return Err(PlayerFailure::failed(
            "loadout.upgrade",
            format!("upgrade weapon selection failed: active={active} expected={handle} weapon={name}"),
        ));
    }
    Ok(())
}

// A receipt from GiveNamedItem must not claim another pawn's existing weapon.
fn grant_class(player: LivePlayer, handle: i32) -> Option<String> {
    if !s2sdk::IsValidEntHandle(handle) || !matches!(s2sdk::GetEntityOwner(handle), owner if owner == -1 || owner == player.pawn_handle) {
        return None;
    }
    Some(s2sdk::GetEntityClassname(handle).to_string())
}

fn track_created_weapon(
    created: &mut Vec<(i32, String)>,
    previous: &[i32],
    inventory_before: &[i32],
    handle: i32,
    returned_class: Option<&str>,
) -> bool {
    let Some(classname) = returned_class else {
        return false;
    };
    if !classname.starts_with("weapon_")
        || !replaces_weapon(classname)
        || inventory_before.contains(&handle)
        || previous.contains(&handle)
        || created.iter().any(|(known, _)| *known == handle)
    {
        return false;
    }
    created.push((handle, classname.to_string()));
    true
}

#[derive(Clone)]
pub(super) struct EquipmentRequest {
    index: usize,
    classname: String,
    allow_collision: bool,
}

fn equipment_requests(classnames: Vec<String>) -> Vec<EquipmentRequest> {
    let slots: Vec<_> = classnames
        .iter()
        .map(|name| funrounds_core::item_id(name).and_then(funrounds_core::weapon_slot))
        .collect();
    let collisions: Vec<_> = classnames
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let slot = slots[index];
            classnames.iter().enumerate().any(|(other, other_name)| {
                other != index
                    && (matches!(slot, Some(funrounds_core::WeaponSlot::Primary | funrounds_core::WeaponSlot::Secondary)) && slots[other] == slot
                        || slot == Some(funrounds_core::WeaponSlot::Extra) && name == other_name)
            })
        })
        .collect();
    classnames
        .into_iter()
        .zip(collisions)
        .enumerate()
        .map(|(index, (classname, allow_collision))| EquipmentRequest {
            index,
            classname,
            allow_collision,
        })
        .collect()
}

fn equipment_grant_outcome(
    allow_collision: bool,
    handle_valid: bool,
    returned_class: Option<&str>,
    requested: &str,
    handle_in_inventory: bool,
    matching_inventory_item: bool,
) -> Result<EquipmentGrantOutcome, &'static str> {
    if allow_collision {
        if !handle_valid {
            return if matching_inventory_item {
                Ok(EquipmentGrantOutcome::Duplicate)
            } else {
                Err("GiveNamedItem returned an invalid handle without a matching owned item")
            };
        }
        if returned_class != Some(requested) {
            return Err("GiveNamedItem returned a valid handle for a different item");
        }
        if handle_in_inventory {
            Ok(EquipmentGrantOutcome::InInventory)
        } else if matching_inventory_item {
            Ok(EquipmentGrantOutcome::Duplicate)
        } else {
            Ok(EquipmentGrantOutcome::NotInInventory)
        }
    } else if !handle_valid {
        Err("GiveNamedItem returned an invalid handle")
    } else if handle_in_inventory {
        Ok(EquipmentGrantOutcome::InInventory)
    } else {
        Err("engine did not immediately equip the returned item")
    }
}

impl EquipmentReplacement {
    pub(super) fn rollback_ready(&self) -> bool {
        self.rollback_ready
            && self.created.is_empty()
            && self.retiring.is_empty()
            && self.pending_grant.is_none()
            && self.pending_confirmation.is_none()
    }

    pub(super) fn rollback_complete(&self) -> bool {
        self.previous.is_empty() && self.retiring.is_empty() && self.pending_grant.is_none() && self.pending_confirmation.is_none()
    }

    pub(super) fn pending_confirmation(&self) -> Option<&PendingEquipmentGrant> {
        self.pending_confirmation.as_ref()
    }

    pub(super) fn settle_pending_confirmation(&mut self, pending: &PendingEquipmentGrant, readback: EquipmentGrantReadback<'_>) -> bool {
        if self.pending_confirmation.as_ref() != Some(pending) || !pending_equipment_grant_matches(pending, readback) {
            return false;
        }
        self.pending_confirmation = None;
        self.last_grant = Some((pending.handle, EquipmentGrantOutcome::InInventory, true));
        true
    }

    pub(super) fn latest_upgrade_grant(&self) -> Option<i32> {
        let (handle, _, requested_item_matches) = self.last_grant.as_ref()?;
        (*requested_item_matches && self.created.iter().any(|(created, _)| created == handle)).then_some(*handle)
    }

    fn account_grant(&mut self, player: LivePlayer) -> Option<String> {
        self.account_grant_with(|handle| grant_class(player, handle))
    }

    fn account_grant_with(&mut self, classname: impl FnOnce(i32) -> Option<String>) -> Option<String> {
        let (handle, inventory_before) = self.pending_grant.as_ref()?;
        let returned_class = classname(*handle);
        let previous_handles = self.previous.iter().map(|snapshot| snapshot.handle).collect::<Vec<_>>();
        track_created_weapon(&mut self.created, &previous_handles, inventory_before, *handle, returned_class.as_deref());
        self.pending_grant = None;
        returned_class
    }

    fn record_grant(
        &mut self,
        handle: i32,
        inventory_before: Vec<i32>,
        classname: impl FnOnce(i32) -> Option<String>,
        current: &impl Fn() -> bool,
    ) -> Result<(i32, Option<String>), PlayerFailure> {
        self.pending_grant = Some((handle, inventory_before));
        let returned_class = self.account_grant_with(classname);
        super::ensure_equipment_action_current(current)?;
        Ok((handle, returned_class))
    }

    fn give_and_record(
        &mut self,
        inventory_before: Vec<i32>,
        current: &impl Fn() -> bool,
        give: impl FnOnce() -> i32,
        classname: impl FnOnce(i32) -> Option<String>,
    ) -> Result<(i32, Option<String>), PlayerFailure> {
        super::ensure_equipment_action_current(current)?;
        let handle = give();
        self.record_grant(handle, inventory_before, classname, current)
    }

    fn retire_created(&mut self, refills: &mut EquipmentLifecycle, pawn: i32) {
        for (handle, _) in self.created.drain(..) {
            refills.retiring_pawn_items.insert(handle, pawn);
            self.retiring.push(handle);
        }
        self.pending_confirmation = None;
    }

    fn removals_complete(&mut self, refills: &EquipmentLifecycle) -> bool {
        self.retiring.retain(|handle| refills.retiring_pawn_items.contains_key(handle));
        self.retiring.is_empty()
    }

    fn commit_previous_restore(&mut self, snapshot: &WeaponSnapshot, readback: WeaponReadback<'_>) -> bool {
        if self.previous.last() != Some(snapshot)
            || !readback.valid
            || readback.owner != readback.player_owner
            || !readback.inventory.contains(&readback.handle)
            || !snapshot_matches(snapshot, readback.classname, readback.item_definition)
        {
            return false;
        }
        self.previous.pop();
        true
    }

    pub(super) fn restore_previous(&mut self, player: LivePlayer, current: &impl Fn() -> bool) -> Result<(), PlayerFailure> {
        if !self.rollback_ready {
            return Err(PlayerFailure::stale("equipment rollback is not staged"));
        }
        let item_definition_reader = unsafe { __s2sdk_GetWeaponItemDefinition }.expect("required native ABI checked at startup");
        while let Some(snapshot) = self.previous.last().cloned() {
            super::ensure_equipment_action_current(current)?;
            let inventory = s2sdk::GetClientWeapons(player.slot);
            super::ensure_equipment_action_current(current)?;
            if inventory.iter().any(|current| *current == snapshot.handle) {
                let is_valid = s2sdk::IsValidEntHandle(snapshot.handle);
                let classname = is_valid.then(|| s2sdk::GetEntityClassname(snapshot.handle).to_string());
                let item_definition = is_valid.then(|| unsafe { item_definition_reader(snapshot.handle) });
                let owner = is_valid.then(|| s2sdk::GetEntityOwner(snapshot.handle));
                let inventory_handles = inventory.iter().copied().collect::<Vec<_>>();
                super::ensure_equipment_action_current(current)?;
                if !is_valid
                    || !self.commit_previous_restore(
                        &snapshot,
                        WeaponReadback {
                            valid: is_valid,
                            handle: snapshot.handle,
                            owner: owner.unwrap_or(-1),
                            inventory: &inventory_handles,
                            classname: classname.as_deref().unwrap_or_default(),
                            item_definition: item_definition.unwrap_or_default(),
                            player_owner: player.pawn_handle,
                        },
                    )
                {
                    return Err(PlayerFailure::failed(
                        "loadout.rollback",
                        format!(
                            "existing rollback item no longer matches {}/{}",
                            snapshot.classname, snapshot.item_definition
                        ),
                    ));
                }
                continue;
            } else {
                let inventory_before = s2sdk::GetClientWeapons(player.slot).iter().copied().collect::<Vec<_>>();
                let (restored, _) = self.give_and_record(
                    inventory_before,
                    current,
                    || s2sdk::GiveNamedItem(player.slot, &Str::from_str(&snapshot.give_name)),
                    |handle| grant_class(player, handle),
                )?;
                if LivePlayer::resolve(player.slot) != Some(player) {
                    return Err(PlayerFailure::stale("player changed during equipment rollback"));
                }
                let is_valid = s2sdk::IsValidEntHandle(restored);
                if !is_valid {
                    return Err(PlayerFailure::failed(
                        "loadout.rollback",
                        format!("GiveNamedItem returned invalid rollback handle for {}", snapshot.give_name),
                    ));
                }
                let classname = s2sdk::GetEntityClassname(restored).to_string();
                let item_definition = unsafe { item_definition_reader(restored) };
                let owner = s2sdk::GetEntityOwner(restored);
                let inventory = s2sdk::GetClientWeapons(player.slot).iter().copied().collect::<Vec<_>>();
                super::ensure_equipment_action_current(current)?;
                if !self.commit_previous_restore(
                    &snapshot,
                    WeaponReadback {
                        valid: is_valid,
                        handle: restored,
                        owner,
                        inventory: &inventory,
                        classname: &classname,
                        item_definition,
                        player_owner: player.pawn_handle,
                    },
                ) {
                    return Err(PlayerFailure::failed(
                        "loadout.rollback",
                        format!(
                            "rollback item did not match exact original {}/{}",
                            snapshot.classname, snapshot.item_definition
                        ),
                    ));
                }
                self.created.retain(|(created, _)| *created != restored);
            }
        }
        Ok(())
    }
}

fn team_weapon(name: &str, team: s2sdk::CSTeam) -> &str {
    if name == "weapon_knife" && team == s2sdk::CSTeam::T {
        "weapon_knife_t"
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use funrounds_core::{Capabilities, PlayerTracker, v2::RoundController};

    fn original_weapon(handle: i32, classname: &str) -> WeaponSnapshot {
        WeaponSnapshot {
            handle,
            classname: classname.to_owned(),
            item_definition: 0,
            give_name: classname.to_owned(),
        }
    }

    #[test]
    fn failed_loadout_keeps_unverified_and_created_grants_through_panic_and_delayed_deletion() {
        let handle = 0x81003040u32 as i32;
        let mut replacement = EquipmentReplacement {
            overlay: None,
            previous: vec![original_weapon(12, "weapon_ak47")],
            created: Vec::new(),
            retiring: Vec::new(),
            pending_grant: Some((handle, vec![11])),
            pending_confirmation: None,
            last_grant: None,
            rollback_ready: false,
        };
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                replacement.account_grant_with(|_| panic!("readback panicked after GiveNamedItem"));
            }))
            .is_err()
        );
        assert_eq!(replacement.pending_grant.as_ref().map(|grant| grant.0), Some(handle));
        replacement.account_grant_with(|_| Some("weapon_mag7".into()));
        assert_eq!(replacement.created, [(handle, "weapon_mag7".into())]);
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                assert_eq!(replacement.created.len(), 1);
                panic!("later property application panicked");
            }))
            .is_err()
        );

        let mut refills = EquipmentLifecycle::default();
        replacement.retire_created(&mut refills, 200);
        assert!(!replacement.removals_complete(&refills));
        assert!(!refills.is_clean());
        let remove = refills.cleanup_actions_with(|candidate| candidate == handle)[0];
        refills.finish(remove, ActionResult::Removed(false)).unwrap();
        assert!(!replacement.removals_complete(&refills));
        assert_eq!(replacement.previous, [original_weapon(12, "weapon_ak47")]);
        let retry = refills.cleanup_actions_with(|_| true)[0];
        refills.finish(retry, ActionResult::Removed(true)).unwrap();
        assert!(replacement.removals_complete(&refills));
        assert!(refills.is_clean());
    }

    #[test]
    fn grant_is_recorded_before_stale_current_cancels_the_batch() {
        let handle = 0x81003040u32 as i32;
        use std::cell::Cell;

        let mut replacement = EquipmentReplacement {
            overlay: None,
            previous: vec![original_weapon(12, "weapon_ak47")],
            created: Vec::new(),
            retiring: Vec::new(),
            pending_grant: None,
            pending_confirmation: None,
            last_grant: None,
            rollback_ready: false,
        };

        let called = Cell::new(false);
        let before_result = replacement.give_and_record(
            vec![12],
            &|| false,
            || {
                called.set(true);
                handle
            },
            |_| Some("weapon_mag7".into()),
        );
        assert!(matches!(before_result, Err(PlayerFailure::Stale(_))));
        assert!(!called.get());
        assert!(replacement.pending_grant.is_none());

        let current = Cell::new(true);
        let after_result = replacement.give_and_record(
            vec![12],
            &|| current.get(),
            || {
                current.set(false);
                handle
            },
            |_| Some("weapon_mag7".into()),
        );

        assert!(matches!(after_result, Err(PlayerFailure::Stale(_))));
        assert!(replacement.pending_grant.is_none());
        assert_eq!(replacement.created, [(handle, "weapon_mag7".into())]);
    }

    #[test]
    fn ground_item_receipts_survive_round_end_but_not_map_change() {
        use std::sync::atomic::{AtomicBool, Ordering};
        static REMOVED: AtomicBool = AtomicBool::new(false);
        unsafe extern "C" fn valid(handle: i32) -> bool {
            handle == 22 || (handle == 21 && !REMOVED.load(Ordering::Relaxed))
        }
        unsafe extern "C" fn owner(handle: i32) -> i32 {
            if handle == 22 { 71 } else { -1 }
        }
        unsafe extern "C" fn remove(handle: i32) {
            REMOVED.store(handle == 21, Ordering::Relaxed);
        }
        let _guard = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let mut equipment = EquipmentLifecycle::default();
        let old_map = equipment.map_epoch();
        equipment.record_world_drop(old_map, 21, true);
        equipment.record_world_drop(old_map, 22, true);
        assert!(equipment.cleanup_actions_with(|_| true).is_empty());

        equipment.cancel_all();
        let cleanup = equipment.cleanup_actions_with(|_| true);
        assert_eq!(cleanup.len(), 2);
        assert!(cleanup.iter().all(|action| matches!(
            action,
            Action::Remove {
                owner: super::RemovalOwner::WorldDrop,
                ..
            }
        )));
        let previous = unsafe {
            (
                s2sdk::__s2sdk_IsValidEntHandle,
                s2sdk::__s2sdk_GetEntityOwner,
                s2sdk::__s2sdk_RemoveEntity,
            )
        };
        REMOVED.store(false, Ordering::Relaxed);
        unsafe {
            s2sdk::__s2sdk_IsValidEntHandle = Some(valid);
            s2sdk::__s2sdk_GetEntityOwner = Some(owner);
            s2sdk::__s2sdk_RemoveEntity = Some(remove);
        }
        let actions = cleanup
            .iter()
            .map(|action| (*action, execute(*action, || equipment.current(*action))))
            .collect::<Vec<_>>();
        unsafe {
            s2sdk::__s2sdk_IsValidEntHandle = previous.0;
            s2sdk::__s2sdk_GetEntityOwner = previous.1;
            s2sdk::__s2sdk_RemoveEntity = previous.2;
        }
        for (action, result) in actions {
            equipment.finish(action, result).unwrap();
        }
        assert!(REMOVED.load(Ordering::Relaxed));
        assert!(equipment.is_clean());

        equipment.discard_map_state();
        equipment.record_world_drop(old_map, 21, false);
        assert!(cleanup.iter().all(|action| !equipment.current(*action)));
        assert!(equipment.cleanup_actions_with(|_| true).is_empty());
    }

    #[test]
    fn rollback_waits_for_failed_grant_retirement_before_retry() {
        let handle = 0x81003040u32 as i32;
        let mut replacement = EquipmentReplacement {
            overlay: None,
            previous: vec![original_weapon(12, "weapon_ak47")],
            created: vec![(handle, "weapon_mag7".into())],
            retiring: Vec::new(),
            pending_grant: None,
            pending_confirmation: None,
            last_grant: None,
            rollback_ready: true,
        };
        let mut refills = EquipmentLifecycle::default();

        replacement.retire_created(&mut refills, 200);
        assert!(!replacement.rollback_ready());
        assert!(!replacement.removals_complete(&refills));

        let remove = refills.cleanup_actions_with(|candidate| candidate == handle)[0];
        refills.finish(remove, ActionResult::Removed(true)).unwrap();
        assert!(replacement.removals_complete(&refills));
        assert!(replacement.rollback_ready());
    }

    #[test]
    fn unexpected_refill_completion_releases_the_cancelled_transaction() {
        let (mut refills, _, _, id) = sample_refill();
        let action = refills.start(id).unwrap();
        refills.cancel_action(action);
        let error = refills.finish(action, ActionResult::Removed(false)).err().unwrap();
        assert_eq!(error.scope, crate::fault::Scope::Operation("grenade_refill.completion"));
        assert!(error.to_string().contains(&format!("spent=Some({})", 0x81001010_u32 as i32)));
        assert!(refills.is_clean());
    }

    #[test]
    fn failed_loadout_never_claims_c4_or_a_preexisting_grant() {
        let mut replacement = EquipmentReplacement {
            overlay: None,
            previous: vec![original_weapon(12, "weapon_ak47")],
            created: Vec::new(),
            retiring: Vec::new(),
            pending_grant: Some((11, vec![11])),
            pending_confirmation: None,
            last_grant: None,
            rollback_ready: false,
        };
        replacement.account_grant_with(|_| Some("weapon_mag7".into()));
        replacement.pending_grant = Some((13, vec![11]));
        replacement.account_grant_with(|_| Some("weapon_c4".into()));
        let mut refills = EquipmentLifecycle::default();
        replacement.retire_created(&mut refills, 200);
        assert!(replacement.removals_complete(&refills));
        assert!(refills.is_clean());
    }

    #[test]
    fn retiring_a_deferred_grant_cancels_confirmation_but_keeps_rollback_cleanup() {
        let handle = 0x8100_3040u32 as i32;
        let mut replacement = EquipmentReplacement {
            overlay: None,
            previous: vec![original_weapon(12, "weapon_ak47")],
            created: vec![(handle, "weapon_mp7".into())],
            retiring: Vec::new(),
            pending_grant: None,
            pending_confirmation: Some(PendingEquipmentGrant {
                handle,
                requested: "weapon_mp5sd".into(),
                expected_definition: Some(23),
                team: 2,
                issued_tick: 100,
            }),
            last_grant: None,
            rollback_ready: true,
        };
        let mut refills = EquipmentLifecycle::default();

        replacement.retire_created(&mut refills, 200);

        assert!(replacement.pending_confirmation().is_none());
        assert_eq!(replacement.previous, [original_weapon(12, "weapon_ak47")]);
        assert!(!replacement.rollback_ready());
        let remove = refills.cleanup_actions_with(|candidate| candidate == handle)[0];
        refills.finish(remove, ActionResult::Removed(true)).unwrap();
        assert!(replacement.removals_complete(&refills));
        assert!(replacement.rollback_ready());
    }

    #[test]
    fn upgrade_grant_accepts_new_native_drops_but_not_preexisting_or_wrong_items() {
        let mut replacement = EquipmentReplacement {
            overlay: None,
            previous: Vec::new(),
            created: vec![(21, "weapon_ak47".into())],
            retiring: Vec::new(),
            pending_grant: None,
            pending_confirmation: None,
            last_grant: Some((21, EquipmentGrantOutcome::InInventory, true)),
            rollback_ready: false,
        };
        assert_eq!(replacement.latest_upgrade_grant(), Some(21));
        replacement.last_grant = Some((21, EquipmentGrantOutcome::Duplicate, true));
        assert_eq!(replacement.latest_upgrade_grant(), Some(21));
        replacement.last_grant = Some((21, EquipmentGrantOutcome::NotInInventory, true));
        assert_eq!(replacement.latest_upgrade_grant(), Some(21));
        replacement.last_grant = None;
        assert_eq!(replacement.latest_upgrade_grant(), None);
        replacement.last_grant = Some((21, EquipmentGrantOutcome::InInventory, false));
        assert_eq!(replacement.latest_upgrade_grant(), None);
        replacement.created.clear();
        replacement.last_grant = Some((21, EquipmentGrantOutcome::InInventory, true));
        assert_eq!(replacement.latest_upgrade_grant(), None);
    }

    #[test]
    fn cancelled_current_refill_preserves_local_failure_and_cleanup() {
        let (mut refills, _, _, id) = sample_refill();
        let action = refills.start(id).unwrap();
        refills.cancel_all();
        let fault = refills.finish(action, result(refill_failed(), Some(1024))).err().unwrap();
        assert_eq!(fault.scope, crate::fault::Scope::Operation("grenade_refill"));
        let mut faults = crate::fault::Faults::new(Capabilities::default());
        faults.record(&fault);
        assert_eq!(faults.recovery, crate::fault::Recovery::Ready);
        assert_eq!(refills.retiring, HashSet::from([1024]));
        refills.cleanup_actions_with(|_| false);
        faults.finish_cleanup(refills.is_clean());
        assert_eq!(faults.recovery, crate::fault::Recovery::Ready);
    }

    fn sample_refill() -> (EquipmentLifecycle, PlayerTask, LivePlayer, u64) {
        let rounds = RoundController::new(None, Capabilities::default()).unwrap();
        let mut players = PlayerTracker::default();
        assert!(players.connect(1));
        let player = players.spawn(1, 1, 0x80001100).unwrap();
        let task = PlayerTask {
            round: rounds.generation(),
            player,
        };
        let live = LivePlayer {
            slot: 1,
            controller_handle: 0x2101,
            pawn_handle: player.pawn_handle as i32,
        };
        let mut refills = EquipmentLifecycle::default();
        let id = refills.queue_recorded(task, live, GrenadeKind::He, Some(0x81001010_u32 as i32));
        (refills, task, live, id)
    }

    fn refill_failed() -> Outcome {
        Outcome::Rejected(PlayerFailure::failed("grenade_refill", "native result"))
    }

    fn result(outcome: Outcome, created: Option<i32>) -> ActionResult {
        ActionResult::Refilled(RefillResult {
            outcome,
            created,
            diagnostic: "native result".into(),
        })
    }

    #[test]
    fn quiet_refills_commit_without_samples_and_still_report_failures() {
        let (_, task, live, _) = sample_refill();
        let mut refills = EquipmentLifecycle::default();
        let id = refills.queue_recorded(task, live, GrenadeKind::He, Some(1024));
        let action = refills.start(id).unwrap();
        let completion = refills
            .finish(
                action,
                ActionResult::Refilled(RefillResult {
                    outcome: Outcome::Completed,
                    created: Some(2048),
                    diagnostic: String::new(),
                }),
            )
            .unwrap();
        assert!(completion.diagnostic.is_none());
        assert!(refills.is_clean());
        let id = refills.queue_recorded(task, live, GrenadeKind::He, Some(2048));
        let action = refills.start(id).unwrap();
        let fault = refills.finish(action, result(refill_failed(), None)).err().unwrap();
        assert_eq!(fault.scope, crate::fault::Scope::Operation("grenade_refill"));
        assert!(fault.to_string().contains("grenade refill"));
    }

    #[test]
    fn spent_grenade_cleanup_uses_only_the_captured_full_handle() {
        let spent = 0x81001010_u32 as i32;
        assert_eq!(spent_grenade_owned(Some(spent), [19, spent, 23].into_iter()), Some(spent));
        assert_eq!(spent_grenade_owned(Some(spent), [0x01001010, 0x81009010_u32 as i32].into_iter()), None);
        assert_eq!(spent_grenade_owned(None, [spent].into_iter()), None);
    }

    #[test]
    fn refill_equips_on_empty_and_preserves_a_queued_or_new_manual_selection() {
        let owned = |handle| matches!(handle, 21 | 22);
        let empty = RefillSelection {
            active_after_remove: -1,
            preserve_active: None,
        };
        assert_eq!(empty.preserve(-1, |_| false), None, "single grenade with no fallback weapon");
        assert_eq!(empty.preserve(21, owned), Some(21), "switch during the gap");
        let queued = RefillSelection {
            preserve_active: Some(21),
            ..empty
        };
        assert_eq!(queued.preserve(-1, owned), Some(21), "native deferred switch");
        assert_eq!(queued.preserve(22, owned), Some(22), "newer selection wins");
        assert_eq!(queued.preserve(-1, |_| false), None, "expired target");
        let fallback = RefillSelection {
            active_after_remove: 21,
            preserve_active: None,
        };
        assert_eq!(fallback.preserve(21, owned), None, "automatic removal fallback only");
        let switched = RefillSelection {
            preserve_active: Some(21),
            ..fallback
        };
        assert_eq!(switched.preserve(21, owned), Some(21), "switched before removal");
    }

    #[test]
    fn remove_schedules_one_grant_and_duplicate_events_cannot_restart_it() {
        let (mut refills, task, live, id) = sample_refill();
        assert_eq!(refills.queue_recorded(task, live, GrenadeKind::He, Some(0x81001010_u32 as i32)), id);
        let first = refills.start(id).unwrap();
        assert!(refills.start(id).is_none());
        let selection = RefillSelection {
            active_after_remove: -1,
            preserve_active: None,
        };
        let removed = refills.finish(first, result(Outcome::RemovedSpent(selection), None)).unwrap();
        assert_eq!(removed.next_tick, Some((task, id)));
        assert!(removed.applied_refill.is_none(), "spent-item removal alone is not a completed refill");
        assert_eq!(refills.queue_recorded(task, live, GrenadeKind::He, None), id);
        let next = refills.start(id).unwrap();
        assert_ne!(first, next);
        assert!(matches!(next, Action::Refill(Refill { stage: RefillStage::Grant(current), .. }) if current == selection));
        refills.cancel_action(first);
        assert!(refills.current(next));
        assert!(
            refills
                .finish(first, result(Outcome::Completed, Some(901)))
                .unwrap()
                .applied_refill
                .is_none()
        );
        assert!(refills.current(next));
        assert!(refills.retiring.is_empty());
        let completion = refills.finish(next, result(Outcome::Completed, Some(902))).unwrap();
        assert_eq!(completion.applied_refill, Some((task, GrenadeKind::He)));
        assert!(refills.is_clean());
    }

    #[test]
    fn cancellation_before_dispatch_performs_no_native_work() {
        let (mut refills, _, _, id) = sample_refill();
        let action = refills.start(id).unwrap();
        refills.cancel(id);
        assert!(!refills.current(action));
        let result = execute(action, || false);
        let completion = refills.finish(action, result).unwrap();
        assert!(completion.diagnostic.unwrap().contains("player or task changed before refill"));
        assert!(refills.is_clean());
    }

    #[test]
    fn cancel_keeps_in_flight_grants_until_full_handle_invalidation() {
        let (mut refills, _, _, id) = sample_refill();
        let action = refills.start(id).unwrap();
        refills.cancel_all();
        assert!(!refills.is_clean());
        assert!(!refills.current(action));
        let created = 0x80001234_u32 as i32;
        let completion = refills.finish(action, result(Outcome::Completed, Some(created))).unwrap();
        assert!(completion.applied_refill.is_none(), "a cancelled completion must not report recovery");
        assert!(!refills.is_clean());
        let removal = refills.cleanup_actions_with(|handle| handle == created);
        assert_eq!(removal.len(), 1);
        assert!(refills.cleanup_actions_with(|_| true).is_empty());
        refills.finish(removal[0], ActionResult::Removed(false)).unwrap();
        assert!(!refills.is_clean());
        let retry = refills.cleanup_actions_with(|_| true);
        assert_eq!(retry.len(), 1);
        assert_ne!(retry[0], removal[0]);
        refills.finish(removal[0], ActionResult::Removed(true)).unwrap();
        assert!(refills.current(retry[0]));
        assert!(!refills.is_clean());
        refills.finish(retry[0], ActionResult::Removed(true)).unwrap();
        assert!(refills.is_clean());
    }

    #[test]
    fn failed_or_cancelled_partial_grants_remain_owned() {
        for outcome in [refill_failed(), Outcome::Rejected(PlayerFailure::stale("late native result"))] {
            let (mut refills, _, _, id) = sample_refill();
            let action = refills.start(id).unwrap();
            let failed = matches!(outcome, Outcome::Rejected(PlayerFailure::Failed { .. }));
            assert_eq!(refills.finish(action, result(outcome, Some(1024))).is_err(), failed);
            assert_eq!(refills.retiring, HashSet::from([1024]));
            assert!(!refills.is_clean());
            assert!(refills.cleanup_actions_with(|_| false).is_empty());
            assert!(refills.is_clean());
            refills.finish(action, result(refill_failed(), Some(2048))).unwrap();
            assert!(refills.is_clean());
        }
    }

    #[test]
    fn successful_grants_are_committed_and_not_removed_by_round_cleanup() {
        let (mut refills, _, _, id) = sample_refill();
        let action = refills.start(id).unwrap();
        refills.finish(action, result(Outcome::Completed, Some(1024))).unwrap();
        refills.cancel_all();
        assert!(refills.cleanup_actions_with(|_| true).is_empty());
        assert!(refills.is_clean());
    }

    #[test]
    fn map_change_ignores_late_results_even_when_new_map_reuses_handle() {
        let (mut refills, task, live, id) = sample_refill();
        let old = refills.start(id).unwrap();
        refills
            .finish(old, result(refill_failed(), Some(1024)))
            .err()
            .expect("current operation failure is reported");
        let old_removal = refills.cleanup_actions_with(|_| true)[0];
        refills.discard_map_state();
        assert!(refills.is_clean());
        let next_id = refills.queue_recorded(task, live, GrenadeKind::Decoy, Some(1024));
        let next = refills.start(next_id).unwrap();
        refills.finish(old, result(refill_failed(), Some(1024))).unwrap();
        refills.finish(old_removal, ActionResult::Removed(true)).unwrap();
        assert!(refills.current(next));
        assert!(refills.retiring.is_empty());
        refills
            .finish(next, result(refill_failed(), Some(1024)))
            .err()
            .expect("current operation failure is reported");
        refills.finish(old_removal, ActionResult::Removed(true)).unwrap();
        assert_eq!(refills.retiring, HashSet::from([1024]));
    }

    #[test]
    fn player_cancellation_drops_waiting_work_and_keeps_in_flight_accounting() {
        let (mut refills, task, live, id) = sample_refill();
        let waiting = refills.queue_recorded(task, live, GrenadeKind::Decoy, Some(1024));
        let action = refills.start(id).unwrap();
        refills.cancel_player(live.slot);
        assert!(refills.start(waiting).is_none());
        assert!(!refills.current(action));
        assert!(!refills.is_clean());
        let selection = RefillSelection {
            active_after_remove: -1,
            preserve_active: None,
        };
        assert!(
            refills
                .finish(action, result(Outcome::RemovedSpent(selection), None))
                .unwrap()
                .next_tick
                .is_none()
        );
        assert!(refills.is_clean());
    }

    #[test]
    fn generic_knife_follows_the_player_team_without_changing_other_equipment() {
        assert_eq!(super::team_weapon("weapon_knife", crate::s2sdk::CSTeam::T), "weapon_knife_t");
        assert_eq!(super::team_weapon("weapon_knife", crate::s2sdk::CSTeam::CT), "weapon_knife");
        assert_eq!(super::team_weapon("weapon_mag7", crate::s2sdk::CSTeam::T), "weapon_mag7");
    }

    #[test]
    fn equipment_filters_select_teams_independently() {
        use crate::s2sdk::CSTeam;
        use funrounds_core::TeamFilter;

        assert!(!super::team_filter_matches(TeamFilter::None, CSTeam::T));
        assert!(super::team_filter_matches(TeamFilter::All, CSTeam::T));
        assert!(super::team_filter_matches(TeamFilter::All, CSTeam::CT));
        assert!(!super::team_filter_matches(TeamFilter::All, CSTeam::Spectator));
        assert!(super::team_filter_matches(TeamFilter::Terrorists, CSTeam::T));
        assert!(!super::team_filter_matches(TeamFilter::Terrorists, CSTeam::CT));
        assert!(super::team_filter_matches(TeamFilter::CounterTerrorists, CSTeam::CT));
        assert!(!super::team_filter_matches(TeamFilter::CounterTerrorists, CSTeam::T));
    }

    #[test]
    fn refill_supports_all_six_grenade_classnames() {
        for (kind, classname) in [
            (GrenadeKind::He, "weapon_hegrenade"),
            (GrenadeKind::Flash, "weapon_flashbang"),
            (GrenadeKind::Smoke, "weapon_smokegrenade"),
            (GrenadeKind::Decoy, "weapon_decoy"),
            (GrenadeKind::Molotov, "weapon_molotov"),
            (GrenadeKind::Incendiary, "weapon_incgrenade"),
        ] {
            assert_eq!(kind.classname(), classname);
        }
    }
    #[test]
    fn rollback_attempts_equipment_steps_after_property_failure() {
        let mut attempted = Vec::new();
        let result = crate::effects::finish_rollback(
            ["properties", "remove new weapon", "restore old weapon", "restore another weapon"]
                .into_iter()
                .map(|step| {
                    attempted.push(step);
                    if step == "properties" || step == "restore old weapon" {
                        Err(step.to_owned())
                    } else {
                        Ok(())
                    }
                }),
        );
        assert_eq!(attempted.len(), 4);
        assert_eq!(result, Err("properties; restore old weapon".into()));
    }
    #[test]
    fn loadout_replacement_preserves_the_standard_bomb_objective() {
        let inventory = [
            (1, "weapon_c4".to_owned()),
            (2, "weapon_knife".to_owned()),
            (3, "weapon_ak47".to_owned()),
            (4, "weapon_glock".to_owned()),
            (5, "weapon_hegrenade".to_owned()),
        ];
        let removed = super::replacement_targets(inventory.clone(), None);
        assert_eq!(removed, inventory[1..]);
        assert!(
            inventory
                .iter()
                .filter(|(handle, _)| !removed.iter().any(|(removed, _)| removed == handle))
                .any(|(_, name)| name == "weapon_c4")
        );
    }

    #[test]
    fn give_knife_preserves_one_owned_knife_entity_while_clearing_guns() {
        let inventory = [
            (1, "weapon_c4".to_owned()),
            (2, "weapon_knife".to_owned()),
            (3, "weapon_ak47".to_owned()),
            (4, "weapon_knife_t".to_owned()),
        ];
        let removed = super::replacement_targets(inventory.clone(), Some(2));
        assert_eq!(removed, [(3, "weapon_ak47".to_owned()), (4, "weapon_knife_t".to_owned())]);
        assert!(
            inventory
                .iter()
                .any(|(handle, _)| *handle == 2 && !removed.iter().any(|(removed, _)| removed == handle))
        );
    }

    #[test]
    fn upgrade_replacement_removes_the_used_weapon_and_new_slot_conflicts_once() {
        let inventory = vec![
            (1, "weapon_c4".to_owned()),
            (2, "weapon_knife".to_owned()),
            (3, "weapon_sg556".to_owned()),
            (4, "weapon_glock".to_owned()),
        ];
        assert_eq!(
            super::upgrade_replacement_targets(&inventory, 3, "weapon_p250"),
            Some(vec![(3, "weapon_sg556".to_owned()), (4, "weapon_glock".to_owned())]),
            "a cross-slot secondary grant removes both the killed weapon and old secondary"
        );
        assert_eq!(
            super::upgrade_replacement_targets(&inventory, 4, "weapon_awp"),
            Some(vec![(4, "weapon_glock".to_owned()), (3, "weapon_sg556".to_owned())])
        );
        assert_eq!(
            super::upgrade_replacement_targets(&inventory, 3, "weapon_awp"),
            Some(vec![(3, "weapon_sg556".to_owned())]),
            "same-slot replacement removes the source once"
        );
        assert_eq!(
            super::upgrade_replacement_targets(&inventory, 4, "weapon_deagle"),
            Some(vec![(4, "weapon_glock".to_owned())]),
            "same-slot replacement removes the source once"
        );
        assert_eq!(
            super::upgrade_replacement_targets(&inventory, 3, "weapon_hegrenade"),
            Some(vec![(3, "weapon_sg556".to_owned())])
        );
        let inventory_with_healthshot = [
            (3, "weapon_sg556".to_owned()),
            (4, "weapon_glock".to_owned()),
            (5, "weapon_healthshot".to_owned()),
            (6, "weapon_hegrenade".to_owned()),
        ];
        assert_eq!(
            super::upgrade_replacement_targets(&inventory_with_healthshot, 3, "weapon_healthshot"),
            Some(vec![(3, "weapon_sg556".to_owned()), (5, "weapon_healthshot".to_owned())])
        );
        assert_eq!(
            super::upgrade_replacement_targets(&inventory_with_healthshot, 5, "weapon_p250"),
            Some(vec![(5, "weapon_healthshot".to_owned()), (4, "weapon_glock".to_owned())])
        );
        assert_eq!(
            super::upgrade_replacement_targets(&inventory_with_healthshot, 5, "weapon_healthshot"),
            Some(vec![(5, "weapon_healthshot".to_owned())])
        );
        assert!(super::upgrade_replacement_targets(&inventory, 99, "weapon_p250").is_none());
        let originals = vec![
            (31, "weapon_taser".to_owned()),
            (32, "weapon_hegrenade".to_owned()),
            (33, "weapon_knife".to_owned()),
            (34, "weapon_c4".to_owned()),
        ];
        assert_eq!(
            super::upgrade_replacement_targets(&originals, 31, "weapon_flashbang"),
            Some(vec![(31, "weapon_taser".to_owned())])
        );
        assert_eq!(
            super::upgrade_replacement_targets(&originals, 31, "weapon_m249"),
            Some(vec![(31, "weapon_taser".to_owned())]),
            "a still-owned legal Zeus reward can be replaced by a later kill"
        );
        assert_eq!(
            super::upgrade_replacement_targets(&originals, 32, "weapon_m249"),
            Some(vec![(32, "weapon_hegrenade".to_owned())]),
            "a still-owned legal grenade reward can be replaced; consumed grenades are absent from inventory"
        );
        assert_eq!(
            super::upgrade_replacement_targets(&originals, 33, "weapon_p250"),
            Some(vec![(33, "weapon_knife".to_owned())]),
            "a real knife is a valid fallback source when no tracked firearm remains"
        );
        assert!(super::upgrade_replacement_targets(&originals, 34, "weapon_p250").is_none());

        let knife_with_conflicts = vec![
            (41, "weapon_knife_t".to_owned()),
            (42, "weapon_ak47".to_owned()),
            (43, "weapon_glock".to_owned()),
        ];
        assert_eq!(
            super::upgrade_replacement_targets(&knife_with_conflicts, 41, "weapon_m4a1"),
            Some(vec![(41, "weapon_knife_t".to_owned()), (42, "weapon_ak47".to_owned())])
        );
        assert!(super::upgrade_replacement_targets(&knife_with_conflicts, 99, "weapon_m4a1").is_none());
    }

    #[test]
    fn firearm_upgrade_switches_to_the_granted_slot_weapon() {
        use std::cell::Cell;

        let active = Cell::new(77);
        let mut selected = None;
        super::select_upgrade_firearm(
            4,
            120,
            "weapon_p250",
            &|| true,
            || true,
            |slot, handle| {
                assert_eq!(slot, 4);
                selected = Some(handle);
                active.set(handle);
            },
            |slot| {
                assert_eq!(slot, 4);
                active.get()
            },
        )
        .unwrap();
        assert_eq!(selected, Some(120));

        let failure = super::select_upgrade_firearm(4, 121, "weapon_sg556", &|| true, || true, |_, _| {}, |_| 77).unwrap_err();
        assert!(matches!(
            failure,
            PlayerFailure::Failed {
                operation: "loadout.upgrade",
                ..
            }
        ));

        let mut selected = false;
        super::select_upgrade_firearm(4, 122, "weapon_hegrenade", &|| true, || true, |_, _| selected = true, |_| 77).unwrap();
        assert!(!selected);
    }

    #[test]
    fn firearm_upgrade_requires_exact_owned_inventory_and_active_readback() {
        let valid = super::UpgradeWeaponReadback {
            valid: true,
            handle: 120,
            owner: 42,
            inventory: &[90, 120],
            classname: "weapon_p250",
            item_definition: 0,
            player_owner: 42,
            active: 120,
        };
        assert!(super::upgrade_weapon_readback_matches("weapon_p250", valid));
        assert!(!super::upgrade_weapon_readback_matches(
            "weapon_p250",
            super::UpgradeWeaponReadback { owner: 99, ..valid }
        ));
        assert!(!super::upgrade_weapon_readback_matches(
            "weapon_p250",
            super::UpgradeWeaponReadback { inventory: &[90], ..valid }
        ));
        assert!(!super::upgrade_weapon_readback_matches(
            "weapon_p250",
            super::UpgradeWeaponReadback {
                classname: "weapon_glock",
                ..valid
            }
        ));
        assert!(!super::upgrade_weapon_readback_matches(
            "weapon_p250",
            super::UpgradeWeaponReadback { active: 90, ..valid }
        ));
        assert!(!super::upgrade_weapon_readback_matches(
            "weapon_p250",
            super::UpgradeWeaponReadback { valid: false, ..valid }
        ));
    }

    #[test]
    fn empty_destination_firearm_slot_removes_only_the_used_weapon() {
        let inventory = vec![
            (1, "weapon_c4".to_owned()),
            (2, "weapon_knife".to_owned()),
            (3, "weapon_sg556".to_owned()),
        ];
        assert_eq!(
            super::upgrade_replacement_targets(&inventory, 3, "weapon_p250"),
            Some(vec![(3, "weapon_sg556".to_owned())])
        );
    }

    #[test]
    fn kill_loadout_candidates_exclude_the_actual_entity_class() {
        assert!(super::kill_loadout_candidate_matches_classname("m4a1_silencer", "weapon_m4a1"));
        assert!(super::kill_loadout_candidate_matches_classname("revolver", "weapon_deagle"));
        assert!(super::kill_loadout_candidate_matches_classname("mp5sd", "weapon_mp7"));
        assert!(super::kill_loadout_candidate_matches_classname("ak47", "weapon_ak47"));
        assert!(!super::kill_loadout_candidate_matches_classname("unsupported", "weapon_mp7"));
        assert!(!super::kill_loadout_candidate_matches_classname("glock", "weapon_p250"));
    }

    #[test]
    fn rollback_tracks_only_new_matching_non_c4_full_handles() {
        let previous = [20];
        let mut created = Vec::new();
        assert!(super::track_created_weapon(&mut created, &previous, &[30], 100, Some("weapon_mag7"),));
        assert!(!super::track_created_weapon(&mut created, &previous, &[30], 100, Some("weapon_mag7"),));
        assert!(!super::track_created_weapon(&mut created, &previous, &[30], 20, Some("weapon_ak47"),));
        assert!(!super::track_created_weapon(&mut created, &previous, &[30], 30, Some("weapon_mag7"),));
        assert!(super::track_created_weapon(&mut created, &previous, &[], 101, Some("weapon_negev"),));
        assert!(!super::track_created_weapon(&mut created, &previous, &[], 102, Some("weapon_c4"),));
        assert!(!super::track_created_weapon(&mut created, &previous, &[], 103, None));
        assert_eq!(created, [(100, "weapon_mag7".to_owned()), (101, "weapon_negev".to_owned())]);
    }

    #[test]
    fn random_item_identity_distinguishes_shared_weapon_classnames() {
        assert_eq!(super::item_definition_diagnostic(None), "not-read");
        assert_eq!(super::item_definition_diagnostic(Some(0)), "0");
        for (requested, classname, own, other) in [
            ("weapon_m4a1_silencer", "weapon_m4a1", 60, 16),
            ("weapon_revolver", "weapon_deagle", 64, 1),
            ("weapon_usp_silencer", "weapon_hkp2000", 61, 32),
            ("weapon_mp5sd", "weapon_mp7", 23, 33),
        ] {
            assert!(super::item_identity_matches(requested, Some(classname), own));
            assert!(!super::item_identity_matches(requested, Some(classname), other));
            assert!(!super::item_identity_matches(classname, Some(classname), own));
            assert!(!super::item_identity_matches(requested, Some(classname), 0));
        }
        assert!(!super::item_identity_matches("weapon_m4a1_silencer", Some("weapon_wrong"), 60));
        assert!(super::item_identity_matches("weapon_ak47", Some("weapon_ak47"), 0));
        assert!(!super::item_identity_matches("weapon_ak47", Some("weapon_mag7"), 0));
        assert!(super::granted_item_matches("weapon_ak47", Some("weapon_ak47"), None));
        assert!(!super::granted_item_matches("weapon_ak47", Some("weapon_mag7"), None));
        assert!(super::granted_item_matches("weapon_mp5sd", Some("weapon_mp7"), Some(23)));
        assert!(!super::granted_item_matches("weapon_mp5sd", Some("weapon_mp7"), None));
        assert!(!super::granted_item_matches("weapon_mp5sd", Some("weapon_mp7"), Some(33)));
    }

    #[test]
    fn deferred_grant_requires_a_later_tick_and_exact_owned_inventory_identity() {
        let handle = 0x8100_3040u32 as i32;
        let pending = super::PendingEquipmentGrant {
            handle,
            requested: "weapon_mp5sd".into(),
            expected_definition: Some(23),
            team: 2,
            issued_tick: 100,
        };
        assert!(!super::confirmation_due(100, 100));
        assert!(super::confirmation_due(100, 101));
        assert!(!super::confirmation_due(100, 99));
        assert!(!super::confirmation_due(-1, 101));
        assert!(!super::confirmation_due(100, -1));

        let valid = super::EquipmentGrantReadback {
            valid: true,
            handle,
            owner: 42,
            inventory: &[handle],
            classname: "weapon_mp7",
            item_definition: 23,
            player_owner: 42,
        };
        assert!(super::pending_equipment_grant_matches(&pending, valid));
        assert!(!super::pending_equipment_grant_matches(
            &pending,
            super::EquipmentGrantReadback {
                item_definition: 33,
                ..valid
            },
        ));
        assert!(!super::pending_equipment_grant_matches(
            &pending,
            super::EquipmentGrantReadback { item_definition: 0, ..valid },
        ));
        assert!(!super::pending_equipment_grant_matches(
            &pending,
            super::EquipmentGrantReadback { owner: 99, ..valid },
        ));
        assert!(!super::pending_equipment_grant_matches(
            &pending,
            super::EquipmentGrantReadback { inventory: &[], ..valid },
        ));
        assert!(!super::pending_equipment_grant_matches(
            &pending,
            super::EquipmentGrantReadback {
                classname: "weapon_wrong",
                ..valid
            },
        ));
        assert!(!super::pending_equipment_grant_matches(
            &pending,
            super::EquipmentGrantReadback { valid: false, ..valid },
        ));

        let team_knife = super::PendingEquipmentGrant {
            handle,
            requested: "weapon_knife_t".into(),
            expected_definition: None,
            team: 2,
            issued_tick: 100,
        };
        assert!(super::pending_equipment_grant_matches(
            &team_knife,
            super::EquipmentGrantReadback {
                classname: "weapon_knife",
                item_definition: 0,
                ..valid
            }
        ));
        assert!(!super::pending_equipment_grant_matches(
            &team_knife,
            super::EquipmentGrantReadback {
                classname: "weapon_knife_ct",
                item_definition: 0,
                ..valid
            }
        ));
    }

    #[test]
    fn rollback_snapshot_keeps_exact_give_names_for_all_shared_class_variants() {
        for (classname, item_definition, give_name) in [
            ("weapon_m4a1", 60, "weapon_m4a1_silencer"),
            ("weapon_m4a1", 16, "weapon_m4a1"),
            ("weapon_deagle", 64, "weapon_revolver"),
            ("weapon_deagle", 1, "weapon_deagle"),
            ("weapon_hkp2000", 61, "weapon_usp_silencer"),
            ("weapon_hkp2000", 32, "weapon_hkp2000"),
            ("weapon_mp7", 23, "weapon_mp5sd"),
            ("weapon_mp7", 33, "weapon_mp7"),
        ] {
            assert_eq!(super::give_name_for_original(classname, item_definition).as_deref(), Some(give_name));
            assert!(super::item_identity_matches(give_name, Some(classname), item_definition));
        }
        for (classname, unknown_definition) in [("weapon_m4a1", 0), ("weapon_deagle", 99), ("weapon_hkp2000", 0), ("weapon_mp7", 0)] {
            assert_eq!(super::give_name_for_original(classname, unknown_definition), None);
        }
    }

    #[test]
    fn rollback_receipt_survives_wrong_variant_or_owner_readback() {
        let snapshot = super::WeaponSnapshot {
            handle: 12,
            classname: "weapon_m4a1".into(),
            item_definition: 60,
            give_name: "weapon_m4a1_silencer".into(),
        };
        let mut replacement = EquipmentReplacement {
            overlay: None,
            previous: vec![snapshot.clone()],
            created: Vec::new(),
            retiring: Vec::new(),
            pending_grant: None,
            pending_confirmation: None,
            last_grant: None,
            rollback_ready: true,
        };

        assert!(!replacement.commit_previous_restore(
            &snapshot,
            super::WeaponReadback {
                valid: true,
                handle: 20,
                owner: 42,
                inventory: &[20],
                classname: "weapon_m4a1",
                item_definition: 16,
                player_owner: 42,
            },
        ));
        assert!(!replacement.commit_previous_restore(
            &snapshot,
            super::WeaponReadback {
                valid: true,
                handle: 20,
                owner: 99,
                inventory: &[20],
                classname: "weapon_m4a1",
                item_definition: 60,
                player_owner: 42,
            },
        ));
        assert!(!replacement.commit_previous_restore(
            &snapshot,
            super::WeaponReadback {
                valid: true,
                handle: 20,
                owner: 42,
                inventory: &[],
                classname: "weapon_m4a1",
                item_definition: 60,
                player_owner: 42,
            },
        ));
        assert_eq!(replacement.previous.as_slice(), std::slice::from_ref(&snapshot));

        assert!(replacement.commit_previous_restore(
            &snapshot,
            super::WeaponReadback {
                valid: true,
                handle: 20,
                owner: 42,
                inventory: &[20],
                classname: "weapon_m4a1",
                item_definition: 60,
                player_owner: 42,
            },
        ));
        assert!(replacement.previous.is_empty());
    }

    #[test]
    fn random_draws_accept_only_valid_items_or_observable_duplicate_results() {
        assert_eq!(
            super::equipment_grant_outcome(true, true, Some("weapon_mag7"), "weapon_mag7", true, true),
            Ok(super::EquipmentGrantOutcome::InInventory),
        );
        assert_eq!(
            super::equipment_grant_outcome(true, true, Some("weapon_mag7"), "weapon_mag7", false, false),
            Ok(super::EquipmentGrantOutcome::NotInInventory),
        );
        assert_eq!(
            super::equipment_grant_outcome(true, false, None, "weapon_mag7", false, true),
            Ok(super::EquipmentGrantOutcome::Duplicate),
        );
        assert!(super::equipment_grant_outcome(true, false, None, "weapon_mag7", false, false).is_err());
        assert_eq!(
            super::equipment_grant_outcome(false, true, Some("weapon_mag7"), "weapon_mag7", true, true),
            Ok(super::EquipmentGrantOutcome::InInventory),
        );
        assert!(super::equipment_grant_outcome(false, false, None, "weapon_mag7", false, true).is_err());
        assert!(super::equipment_grant_outcome(false, true, Some("weapon_mag7"), "weapon_mag7", false, false).is_err());
        assert!(super::equipment_grant_outcome(true, true, Some("weapon_negev"), "weapon_mag7", false, true).is_err());
    }

    #[test]
    fn strict_loadouts_keep_the_legacy_t_knife_alias_contract() {
        assert_eq!(
            super::equipment_grant_outcome(false, true, Some("weapon_knife"), "weapon_knife_t", true, true),
            Ok(super::EquipmentGrantOutcome::InInventory),
        );
        assert!(super::equipment_grant_outcome(true, true, Some("weapon_knife"), "weapon_knife_t", true, true).is_err());
    }

    #[test]
    fn spawn_grants_keep_distinct_grenades_and_allow_only_observable_collisions() {
        use super::{EquipmentGrantOutcome, equipment_grant_outcome, equipment_requests};
        let requests = equipment_requests(
            [
                "weapon_hegrenade",
                "weapon_flashbang",
                "weapon_ak47",
                "weapon_m4a1",
                "weapon_glock",
                "weapon_hegrenade",
            ]
            .map(str::to_owned)
            .to_vec(),
        );
        assert_eq!(
            requests.iter().map(|request| request.allow_collision).collect::<Vec<_>>(),
            [true, false, true, true, false, true]
        );
        let two_grenades = equipment_requests(["weapon_hegrenade", "weapon_flashbang"].map(str::to_owned).to_vec());
        for request in two_grenades {
            assert!(!request.allow_collision);
            let name = request.classname.as_str();
            assert_eq!(
                equipment_grant_outcome(request.allow_collision, true, Some(name), name, true, true),
                Ok(EquipmentGrantOutcome::InInventory)
            );
        }
    }
}
