// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{fault::Fault, game::LivePlayer, s2sdk};
use funrounds_core::{PlayerIdentity, PlayerTask, PlayerTracker, RoundGeneration, v2};
use plugify::Str;
use std::collections::{HashMap, HashSet};

// The engine approaches its stock 8.0 each movement step, then uses the
// current speed to advance duck amount (and still performs the stand-up trace).
const QUICK_DUCK_SPEED: f32 = 16.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct OwnedFloat {
    previous: f32,
    installed: f32,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum ScaleKind {
    DroppedWeapon,
    PlantedC4,
    C4Chicken,
    OrdinaryChicken,
    PlayerBody { task: PlayerTask, until: f64 },
    GrantBody(PlayerTask),
    DevourCarrier(PlayerTask),
}

#[derive(Clone, Copy)]
struct OwnedScale {
    value: OwnedFloat,
    kind: ScaleKind,
    confirmed: bool,
}

#[derive(Debug)]
struct WeaponInventory {
    player: LivePlayer,
    identity: PlayerIdentity,
    weapons: HashMap<i32, String>,
}

#[derive(Default)]
pub(super) struct State {
    duck_speed: HashMap<i32, OwnedFloat>,
    weapon_inventory: HashMap<i32, WeaponInventory>,
    world_scale: v2::WorldScaleV2,
    model_scales: HashMap<i32, OwnedScale>,
    model_scale_restore_pending: HashSet<i32>,
}

impl State {
    pub(super) fn hud_body(&self, task: PlayerTask, now: f32, snapshot: &mut super::hud::HudSnapshot) {
        if let Some(OwnedScale {
            kind: ScaleKind::PlayerBody { task: owner, until },
            confirmed: true,
            ..
        }) = self.model_scales.get(&(task.player.pawn_handle as i32))
            && *owner == task
        {
            snapshot.until("hud.effect.body", Some(*until as f32), now);
        }
    }

    pub(super) fn configure_world_scale(&mut self, scale: &v2::WorldScaleV2) {
        let scale = scale.clone();
        if self.world_scale == scale {
            return;
        }
        if self.world_scale.dropped_weapon != scale.dropped_weapon && scale.dropped_weapon.is_none() {
            self.weapon_inventory.clear();
        }
        self.world_scale = scale.clone();
        let disabled = self
            .model_scales
            .iter()
            .filter_map(|(&handle, owner)| {
                let policy = match owner.kind {
                    ScaleKind::DroppedWeapon => scale.dropped_weapon.as_ref(),
                    ScaleKind::PlantedC4 => scale.planted_c4.as_ref(),
                    ScaleKind::C4Chicken => scale.c4_chicken.as_ref(),
                    ScaleKind::OrdinaryChicken | ScaleKind::PlayerBody { .. } | ScaleKind::GrantBody(_) | ScaleKind::DevourCarrier(_) => {
                        return None;
                    }
                };
                policy.is_none().then_some(handle)
            })
            .collect::<Vec<_>>();
        for handle in disabled {
            self.restore_model_scale(handle);
        }
    }

    pub(super) fn update(&mut self, enabled: bool, players: &PlayerTracker, round: RoundGeneration, rng: &mut impl rand::Rng) {
        if enabled {
            self.update_duck_speed();
        }
        self.model_scales.retain(|handle, _| s2sdk::IsValidEntHandle(*handle));
        self.model_scale_restore_pending.retain(|handle| self.model_scales.contains_key(handle));
        self.refresh_inventory(enabled, players, round, rng);
        self.retry_model_scale_restores();
    }

    pub(super) fn clear_round_inventory(&mut self) {
        self.weapon_inventory.clear();
    }

    pub(super) fn discard_map_state(&mut self) {
        // A new map can reuse complete handles; old snapshots must never restore its entities.
        self.duck_speed.clear();
        self.weapon_inventory.clear();
        self.model_scales.clear();
        self.model_scale_restore_pending.clear();
        self.world_scale = v2::WorldScaleV2::default();
    }

    pub(super) fn restore_all(&mut self) {
        self.restore_duck_speed();
        self.restore_model_scales();
    }

    pub(super) fn is_restored(&self) -> bool {
        self.duck_speed.is_empty() && self.model_scales.is_empty()
    }

    pub(super) fn cleanup_complete(&self, enabled: bool) -> bool {
        // A pending entity restore stays local while gameplay is enabled.
        // A C4 group checks its own parent scale before detaching.
        enabled
            || (self.duck_speed.is_empty()
                && self
                    .model_scales
                    .values()
                    .all(|owner| !owner.confirmed || owner.kind == ScaleKind::C4Chicken))
    }

    fn update_duck_speed(&mut self) {
        let players = (0..s2sdk::GetMaxClients())
            .filter_map(|slot| {
                let player = LivePlayer::resolve_present(slot)?;
                duck_speed_update_candidate(player, LivePlayer::resolve(slot), s2sdk::GetClientTeam(slot) as i32).map(|speed| (player, speed))
            })
            .collect::<Vec<_>>();
        let current_handles = players
            .iter()
            .map(|(player, _)| player.pawn_handle)
            .collect::<std::collections::HashSet<_>>();
        for (player, current) in players {
            if let Some(value) = update_owned_minimum(&mut self.duck_speed, player.pawn_handle, current, QUICK_DUCK_SPEED)
                && !set_duck_speed_for_handle(player.pawn_handle, value)
            {
                crate::logging::emit!(Warn, "movement", "failed to set crouch speed for pawn {}", player.pawn_handle);
            }
        }
        let stale = self
            .duck_speed
            .keys()
            .copied()
            .filter(|handle| !current_handles.contains(handle))
            .collect::<Vec<_>>();
        for handle in stale {
            let Some(owner) = self.duck_speed.get(&handle).copied() else { continue };
            if release_duck_speed(handle, owner) {
                self.duck_speed.remove(&handle);
            }
        }
    }

    fn restore_duck_speed(&mut self) {
        let entries = self.duck_speed.iter().map(|(handle, owner)| (*handle, *owner)).collect::<Vec<_>>();
        for (handle, owner) in entries {
            if release_duck_speed(handle, owner) {
                self.duck_speed.remove(&handle);
            }
        }
    }

    fn weapon_inventory_player_is_current(&self, player: LivePlayer, players: &PlayerTracker, round: RoundGeneration) -> bool {
        let live_identity_matches = players
            .identity(player.slot)
            .is_some_and(|identity| identity.pawn_handle == player.pawn_handle as u32)
            || self.weapon_inventory.get(&player.slot).is_some_and(|previous| {
                previous.player == player
                    && players.validates_damage_source(
                        PlayerTask {
                            round,
                            player: previous.identity,
                        },
                        round,
                        player.pawn_handle as u32,
                    )
            });
        live_identity_matches && player.pawn_controller() == Some(player.controller_handle)
    }

    fn observing_weapons(&self, enabled: bool) -> bool {
        enabled && self.world_scale.dropped_weapon.is_some() && Self::model_scale_imports_available()
    }

    pub(super) fn refresh_inventory(&mut self, enabled: bool, players: &PlayerTracker, round: RoundGeneration, rng: &mut impl rand::Rng) {
        if !self.observing_weapons(enabled) {
            self.weapon_inventory.clear();
            return;
        }
        let max_clients = s2sdk::GetMaxClients();
        self.weapon_inventory.retain(|slot, _| (0..max_clients).contains(slot));
        for slot in 0..max_clients {
            self.refresh_slot_inventory(slot, players, round, rng);
        }
    }

    pub(super) fn observe_weapon_event(
        &mut self,
        slot: i32,
        enabled: bool,
        players: &PlayerTracker,
        round: RoundGeneration,
        rng: &mut impl rand::Rng,
    ) {
        if self.observing_weapons(enabled) {
            self.refresh_slot_inventory(slot, players, round, rng);
        }
    }

    fn refresh_slot_inventory(&mut self, slot: i32, players: &PlayerTracker, round: RoundGeneration, rng: &mut impl rand::Rng) {
        let Some(player) = LivePlayer::resolve_present(slot).filter(|player| self.weapon_inventory_player_is_current(*player, players, round)) else {
            self.weapon_inventory.remove(&slot);
            return;
        };
        let Some(weapons) = crate::game::weapon_inventory(player) else {
            // An unreadable service is not an empty inventory. Keep only the
            // matching life's observation until a ready scan can confirm a drop.
            if self.weapon_inventory.get(&slot).is_some_and(|previous| previous.player != player) {
                self.weapon_inventory.remove(&slot);
            }
            return;
        };
        let mut weapons = weapons.to_vec();
        weapons.retain(|handle| s2sdk::IsValidEntHandle(*handle) && s2sdk::GetEntityOwner(*handle) == player.pawn_handle);
        for &handle in &weapons {
            if self.model_scales.get(&handle).is_some_and(|owner| owner.kind == ScaleKind::DroppedWeapon) {
                self.restore_model_scale(handle);
            }
        }
        let identity = players
            .identity(slot)
            .or_else(|| self.weapon_inventory.get(&slot).map(|previous| previous.identity));
        let Some(identity) = identity else { return };
        let inventory = self.weapon_inventory.entry(slot).or_insert_with(|| WeaponInventory {
            player,
            identity,
            weapons: HashMap::new(),
        });
        if inventory.player != player {
            inventory.weapons.clear();
        }
        inventory.player = player;
        inventory.identity = identity;
        let mut dropped = Vec::new();
        // CS2 has no weapon_drop event. Keep classnames for the lifetime of
        // each observed full handle, and recheck identity and owner on removal.
        inventory.weapons.retain(|handle, classname| {
            if weapons.contains(handle) {
                return true;
            }
            if !s2sdk::IsValidEntHandle(*handle) || s2sdk::GetEntityClassname(*handle).as_str() != classname {
                return false;
            }
            match s2sdk::GetEntityOwner(*handle) {
                -1 => {
                    dropped.push(*handle);
                    false
                }
                // Inventory removal can precede ownership release in a callback.
                owner if owner == player.pawn_handle => true,
                _ => false,
            }
        });
        for handle in weapons {
            inventory
                .weapons
                .entry(handle)
                .or_insert_with(|| s2sdk::GetEntityClassname(handle).to_string());
        }
        for handle in dropped {
            let policy = self.world_scale.dropped_weapon.clone();
            self.scale_model(handle, ScaleKind::DroppedWeapon, policy.as_ref(), rng);
        }
    }

    pub(super) fn scale_model(&mut self, handle: i32, kind: ScaleKind, policy: Option<&v2::DrawValue<f32>>, rng: &mut impl rand::Rng) {
        if self.model_scales.contains_key(&handle) {
            return;
        }
        let Some(previous) = Self::entity_model_scale(handle) else { return };
        if let Some(installed) = policy.map(|draw| draw.sample(rng)) {
            self.install_scale(handle, kind, OwnedFloat { previous, installed });
        }
    }

    pub(super) fn rule_body_scale_baseline(&self, handle: i32) -> Option<f32> {
        if self.scale_lease_active(handle) {
            return None;
        }
        Self::entity_model_scale(handle)
    }

    pub(super) fn scale_lease_active(&self, handle: i32) -> bool {
        self.model_scales.contains_key(&handle)
    }

    pub(super) fn scale_body(&mut self, task: PlayerTask, config: funrounds_core::BodyScale, installed: f32, now: f32) -> bool {
        let handle = task.player.pawn_handle as i32;
        let Some(previous) = self.rule_body_scale_baseline(handle) else {
            return false;
        };
        self.install_scale(
            handle,
            ScaleKind::PlayerBody {
                task,
                until: f64::from(now) + f64::from(config.duration_seconds),
            },
            OwnedFloat { previous, installed },
        )
    }

    pub(super) fn model_scale_restore_pending(&self, pawn: u32) -> bool {
        self.model_scale_restore_pending.contains(&(pawn as i32))
    }

    pub(super) fn grant_body_scale_pending(&self, task: PlayerTask) -> bool {
        let handle = task.player.pawn_handle as i32;
        self.model_scale_restore_pending.contains(&handle)
            && self
                .model_scales
                .get(&handle)
                .is_some_and(|owner| owner.kind == ScaleKind::GrantBody(task))
    }

    pub(super) fn set_grant_body_scale(&mut self, task: PlayerTask, target: Option<f32>) -> Result<(), Fault> {
        let handle = task.player.pawn_handle as i32;
        let failure = || {
            Fault::operation_for_slot(
                "body_scale",
                task.player.slot,
                format!("model scale write/restore unconfirmed pawn={handle}"),
            )
        };
        if let Some(owner) = self.model_scales.get(&handle) {
            let own_grant = owner.kind == ScaleKind::GrantBody(task);
            if own_grant && owner.confirmed && target == Some(owner.value.installed) {
                if !self.model_scale_restore_pending.contains(&handle) {
                    return Ok(());
                }
                // Reclaim the existing lease only if its write is still on the pawn.
                // Keep the original baseline for when the new grant is removed.
                let actual = Self::entity_model_scale(handle).ok_or_else(&failure)?;
                if (actual - owner.value.installed).abs() <= 0.0001 {
                    self.model_scale_restore_pending.remove(&handle);
                    return Ok(());
                }
            }
            if (own_grant || target.is_some()) && !self.restore_model_scale(handle) {
                return Err(failure());
            }
        }
        let Some(installed) = target else { return Ok(()) };
        let previous = Self::entity_model_scale(handle).ok_or_else(failure)?;
        let confirmed = self.install_scale(handle, ScaleKind::GrantBody(task), OwnedFloat { previous, installed });
        if confirmed && crate::logging::debug_enabled() {
            crate::logging::emit!(
                Debug,
                "body_scale",
                "event=grant_body_scale pawn={handle} from={previous} readback={installed}"
            );
        }
        confirmed.then_some(()).ok_or_else(failure)
    }

    /// The caller has verified the new controller for this exact adopted pawn.
    pub(super) fn rebind_grant_body_scale(&mut self, task: PlayerTask) {
        if let Some(owner) = self.model_scales.get_mut(&(task.player.pawn_handle as i32))
            && matches!(owner.kind, ScaleKind::GrantBody(_))
        {
            owner.kind = ScaleKind::GrantBody(task);
        }
    }

    pub(super) fn set_devour_carrier_scale(&mut self, task: PlayerTask, target: Option<f32>) -> Result<(), Fault> {
        let handle = task.player.pawn_handle as i32;
        if let Some(owner) = self.model_scales.get(&handle) {
            match owner.kind {
                ScaleKind::DevourCarrier(owner_task) if owner_task == task => {
                    if target == Some(owner.value.installed) && owner.confirmed && !self.model_scale_restore_pending.contains(&handle) {
                        return Ok(());
                    }
                    if !self.restore_model_scale(handle) {
                        return Err(Fault::operation_for_slot(
                            "devour.scale",
                            task.player.slot,
                            "carrier scale restore failed",
                        ));
                    }
                }
                ScaleKind::DevourCarrier(_) => {
                    if !self.restore_model_scale(handle) {
                        return Err(Fault::operation_for_slot(
                            "devour.scale",
                            task.player.slot,
                            "carrier scale restore failed",
                        ));
                    }
                }
                _ => return Ok(()),
            }
        }
        let Some(installed) = target else { return Ok(()) };
        let Some(previous) = Self::entity_model_scale(handle) else {
            return Err(Fault::operation_for_slot(
                "devour.scale",
                task.player.slot,
                "carrier model scale unavailable",
            ));
        };
        if !self.install_scale(handle, ScaleKind::DevourCarrier(task), OwnedFloat { previous, installed }) {
            return Err(Fault::operation_for_slot("devour.scale", task.player.slot, "carrier scale write failed"));
        }
        Ok(())
    }

    pub(super) fn release_body_scale(&mut self, player: PlayerIdentity) {
        let handle = player.pawn_handle as i32;
        if self
            .model_scales
            .get(&handle)
            .is_some_and(|owner| matches!(owner.kind, ScaleKind::PlayerBody { task, .. } | ScaleKind::GrantBody(task) if task.player == player))
        {
            self.restore_model_scale(handle);
        }
    }

    pub(super) fn expire_body_scales(&mut self, now: f32, players: &PlayerTracker, round: RoundGeneration, running: bool) {
        let expired = self
            .model_scales
            .values()
            .filter_map(|owner| match owner.kind {
                ScaleKind::PlayerBody { task, until }
                    if !running || f64::from(now) >= until || !players.validates(task, round, task.player.pawn_handle) =>
                {
                    Some(task.player)
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        for player in expired {
            self.release_body_scale(player);
        }
    }

    pub(super) fn scale_chicken_bomb(
        &mut self,
        bomb: i32,
        chicken: i32,
        policy: Option<&v2::DrawValue<f32>>,
        rng: &mut impl rand::Rng,
    ) -> Result<(), Fault> {
        let Some(policy) = policy else { return Ok(()) };
        if self.model_scales.contains_key(&chicken) || !s2sdk::IsValidEntHandle(bomb) || s2sdk::GetEntityParent(bomb) != chicken {
            return Ok(());
        }
        let previous = Self::entity_model_scale(chicken).ok_or_else(|| {
            Fault::operation(
                "bombs.model_scale",
                format!("C4 chicken {chicken} has no valid model scale for bomb {bomb}"),
            )
        })?;
        // SetParent preserves the C4's world scale via its local scale. The engine
        // propagates the parent's multiplier to both the child and its local offset.
        // Only the parent is written: two writes would square the group multiplier.
        let installed = previous * policy.sample(rng);
        if !self.install_scale(chicken, ScaleKind::C4Chicken, OwnedFloat { previous, installed }) {
            return Err(Fault::operation(
                "bombs.model_scale",
                format!("C4 chicken {chicken} scale write failed for bomb {bomb}"),
            ));
        }
        Ok(())
    }

    // A successful void SDK call can be followed by an unavailable readback.
    // Keep the expected write and original value until ownership can be resolved.
    fn install_scale(&mut self, handle: i32, kind: ScaleKind, value: OwnedFloat) -> bool {
        if (value.previous - value.installed).abs() <= 0.0001 {
            if matches!(kind, ScaleKind::GrantBody(_)) {
                self.model_scales.insert(
                    handle,
                    OwnedScale {
                        kind,
                        value,
                        confirmed: true,
                    },
                );
            }
            return true;
        }
        if !Self::write_entity_model_scale(handle, value.installed) {
            return false;
        }
        match Self::entity_model_scale(handle) {
            Some(actual) if (actual - value.installed).abs() <= 0.0001 => {
                self.model_scales.insert(
                    handle,
                    OwnedScale {
                        kind,
                        value,
                        confirmed: true,
                    },
                );
                true
            }
            Some(actual) if (actual - value.previous).abs() <= 0.0001 => false,
            _ => {
                self.model_scales.insert(
                    handle,
                    OwnedScale {
                        kind,
                        value,
                        confirmed: false,
                    },
                );
                self.model_scale_restore_pending.insert(handle);
                false
            }
        }
    }

    pub(super) fn entity_model_scale(handle: i32) -> Option<f32> {
        if !Self::model_scale_imports_available() || crate::game::live_entity_pointer(handle).is_none() {
            return None;
        }
        let scale = s2sdk::GetEntityModelScale(handle);
        scale.is_finite().then_some(scale)
    }

    fn write_entity_model_scale(handle: i32, value: f32) -> bool {
        if !Self::model_scale_imports_available() || !value.is_finite() || crate::game::live_entity_pointer(handle).is_none() {
            return false;
        }
        s2sdk::SetEntityModelScale(handle, value);
        true
    }

    pub(super) fn model_scale_imports_available() -> bool {
        let mut probe = crate::capability::Probe::default();
        crate::capability::imports!(probe; __s2sdk_GetEntityModelScale, __s2sdk_SetEntityModelScale);
        probe.available()
    }

    pub(super) fn restore_model_scale(&mut self, handle: i32) -> bool {
        let Some(owner) = self.model_scales.get(&handle).copied() else {
            self.model_scale_restore_pending.remove(&handle);
            return true;
        };
        if let ScaleKind::GrantBody(task) = owner.kind
            && !LivePlayer::resolve_present(task.player.slot).is_some_and(|player| player.pawn_handle == handle && player.pawn_controller().is_some())
            && crate::game::pawn_is_living(handle)
        {
            self.model_scale_restore_pending.insert(handle);
            return false;
        }
        if release_model_scale(handle, owner.value) {
            if matches!(owner.kind, ScaleKind::GrantBody(_)) && crate::logging::debug_enabled() {
                crate::logging::emit!(
                    Debug,
                    "body_scale",
                    "event=grant_body_restore pawn={handle} readback={:?}",
                    Self::entity_model_scale(handle)
                );
            }
            self.model_scales.remove(&handle);
            self.model_scale_restore_pending.remove(&handle);
            true
        } else {
            self.model_scale_restore_pending.insert(handle);
            false
        }
    }

    fn restore_model_scales(&mut self) {
        let handles = self.model_scales.keys().copied().collect::<Vec<_>>();
        for handle in handles {
            self.restore_model_scale(handle);
        }
    }

    fn retry_model_scale_restores(&mut self) {
        let handles = self.model_scale_restore_pending.iter().copied().collect::<Vec<_>>();
        for handle in handles {
            self.restore_model_scale(handle);
        }
    }
}

fn update_owned_minimum(properties: &mut HashMap<i32, OwnedFloat>, handle: i32, current: f32, installed: f32) -> Option<f32> {
    if !current.is_finite() || !installed.is_finite() {
        return None;
    }
    match properties.get(&handle).copied() {
        Some(_) if (current - installed).abs() <= 0.0001 => None,
        Some(owner) if current < installed => {
            properties.insert(handle, owner);
            Some(installed)
        }
        Some(_) => {
            properties.remove(&handle);
            None
        }
        None if current < installed => {
            properties.insert(
                handle,
                OwnedFloat {
                    previous: current,
                    installed,
                },
            );
            Some(installed)
        }
        None => None,
    }
}

fn owned_float_restore(owner: OwnedFloat, current: f32) -> Option<f32> {
    (current.is_finite() && (current - owner.installed).abs() <= 0.0001).then_some(owner.previous)
}

fn player_movement_services_for_handle(handle: i32) -> Option<usize> {
    let pawn = crate::game::live_entity_pointer(handle).filter(|_| s2sdk::GetEntityClassname(handle).as_str() == "player")?;
    let pawn_class = Str::from_str("CBasePlayerPawn");
    let services_field = Str::from_str("m_pMovementServices");
    let movement_class = Str::from_str("CCSPlayer_MovementServices");
    let duck_field = Str::from_str("m_flDuckSpeed");
    if s2sdk::GetSchemaOffset(&pawn_class, &services_field) < 0 || s2sdk::GetSchemaOffset(&movement_class, &duck_field) < 0 {
        return None;
    }
    let services = s2sdk::GetEntSchema2(pawn, &pawn_class, &services_field, 0) as usize;
    (services != 0).then_some(services)
}

fn duck_speed_for_handle(handle: i32) -> Option<f32> {
    let services = player_movement_services_for_handle(handle)?;
    let speed = s2sdk::GetEntSchemaFloat2(services, &Str::from_str("CCSPlayer_MovementServices"), &Str::from_str("m_flDuckSpeed"), 0) as f32;
    speed.is_finite().then_some(speed)
}

fn set_duck_speed_for_handle(handle: i32, value: f32) -> bool {
    if !value.is_finite() {
        return false;
    }
    let Some(services) = player_movement_services_for_handle(handle) else {
        return false;
    };
    s2sdk::SetEntSchemaFloat2(
        services,
        &Str::from_str("CCSPlayer_MovementServices"),
        &Str::from_str("m_flDuckSpeed"),
        f64::from(value),
        true,
        0,
    );
    duck_speed_for_handle(handle).is_some_and(|actual| (actual - value).abs() <= 0.0001)
}

fn release_duck_speed(handle: i32, owner: OwnedFloat) -> bool {
    if !s2sdk::IsValidEntHandle(handle) {
        return true;
    }
    let Some(current) = duck_speed_for_handle(handle) else { return false };
    let Some(previous) = owned_float_restore(owner, current) else {
        return true;
    };
    set_duck_speed_for_handle(handle, previous)
}

fn duck_speed_update_candidate(player: LivePlayer, active_player: Option<LivePlayer>, team: i32) -> Option<f32> {
    if active_player != Some(player) || !matches!(team, 2 | 3) {
        return None;
    }
    duck_speed_for_handle(player.pawn_handle)
}

fn release_model_scale(handle: i32, owner: OwnedFloat) -> bool {
    // A matching grant reserved the lease without changing the native value.
    if (owner.previous - owner.installed).abs() <= 0.0001 || !s2sdk::IsValidEntHandle(handle) {
        return true;
    }
    let Some(current) = State::entity_model_scale(handle) else {
        return false;
    };
    let Some(previous) = owned_float_restore(owner, current) else {
        return true;
    };
    State::write_entity_model_scale(handle, previous) && State::entity_model_scale(handle).is_some_and(|actual| (actual - previous).abs() <= 0.0001)
}

#[cfg(test)]
impl State {
    pub(super) fn seed_model_scale(&mut self, handle: i32, previous: f32, installed: f32) {
        self.model_scales.insert(
            handle,
            OwnedScale {
                kind: ScaleKind::OrdinaryChicken,
                value: OwnedFloat { previous, installed },
                confirmed: true,
            },
        );
    }

    pub(super) fn model_scale_snapshot(&self, handle: i32) -> Option<(f32, f32)> {
        self.model_scales.get(&handle).map(|owner| (owner.value.previous, owner.value.installed))
    }

    pub(super) fn inventory_snapshot(&self, slot: i32) -> Option<(PlayerIdentity, &HashMap<i32, String>)> {
        self.weapon_inventory.get(&slot).map(|inventory| (inventory.identity, &inventory.weapons))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct DuckScene {
        classes: HashMap<i32, String>,
        speeds: HashMap<usize, f64>,
        component_reads: usize,
        speed_reads: usize,
        speed_writes: usize,
    }

    thread_local! { static DUCK_SCENE: RefCell<DuckScene> = RefCell::default(); }

    fn duck_pointer(handle: i32) -> usize {
        handle as u32 as usize + 0x1000
    }

    fn duck_services(handle: i32) -> usize {
        duck_pointer(handle) + 0x10000
    }

    unsafe extern "C" fn duck_valid(handle: i32) -> bool {
        DUCK_SCENE.with(|scene| scene.borrow().classes.contains_key(&handle))
    }

    unsafe extern "C" fn duck_to_pointer(handle: i32) -> usize {
        duck_pointer(handle)
    }

    unsafe extern "C" fn duck_to_handle(pointer: usize) -> i32 {
        (pointer - 0x1000) as u32 as i32
    }

    unsafe extern "C" fn duck_classname(handle: i32) -> plugify::Str {
        let classname = DUCK_SCENE.with(|scene| scene.borrow().classes.get(&handle).cloned().unwrap_or_default());
        plugify::Str::from_str(&classname)
    }

    unsafe extern "C" fn duck_schema_offset(_: &plugify::Str, _: &plugify::Str) -> i32 {
        0
    }

    unsafe extern "C" fn duck_get_schema(entity: usize, _: &plugify::Str, _: &plugify::Str, _: i32) -> i64 {
        DUCK_SCENE.with(|scene| {
            scene.borrow_mut().component_reads += 1;
            (entity + 0x10000) as i64
        })
    }

    unsafe extern "C" fn duck_get_speed(entity: usize, _: &plugify::Str, _: &plugify::Str, _: i32) -> f64 {
        DUCK_SCENE.with(|scene| {
            let mut scene = scene.borrow_mut();
            scene.speed_reads += 1;
            scene.speeds.get(&entity).copied().unwrap_or_default()
        })
    }

    unsafe extern "C" fn duck_set_speed(entity: usize, _: &plugify::Str, _: &plugify::Str, value: f64, _: bool, _: i32) {
        DUCK_SCENE.with(|scene| {
            let mut scene = scene.borrow_mut();
            scene.speed_writes += 1;
            scene.speeds.insert(entity, value);
        });
    }

    fn install_duck_imports() {
        unsafe {
            crate::s2sdk::__s2sdk_IsValidEntHandle = Some(duck_valid);
            crate::s2sdk::__s2sdk_EntHandleToEntPointer = Some(duck_to_pointer);
            crate::s2sdk::__s2sdk_EntPointerToEntHandle = Some(duck_to_handle);
            crate::s2sdk::__s2sdk_GetEntityClassname = Some(duck_classname);
            crate::s2sdk::__s2sdk_GetSchemaOffset = Some(duck_schema_offset);
            crate::s2sdk::__s2sdk_GetEntSchema2 = Some(duck_get_schema);
            crate::s2sdk::__s2sdk_GetEntSchemaFloat2 = Some(duck_get_speed);
            crate::s2sdk::__s2sdk_SetEntSchemaFloat2 = Some(duck_set_speed);
        }
    }

    fn clear_duck_imports() {
        unsafe {
            crate::s2sdk::__s2sdk_IsValidEntHandle = None;
            crate::s2sdk::__s2sdk_EntHandleToEntPointer = None;
            crate::s2sdk::__s2sdk_EntPointerToEntHandle = None;
            crate::s2sdk::__s2sdk_GetEntityClassname = None;
            crate::s2sdk::__s2sdk_GetSchemaOffset = None;
            crate::s2sdk::__s2sdk_GetEntSchema2 = None;
            crate::s2sdk::__s2sdk_GetEntSchemaFloat2 = None;
            crate::s2sdk::__s2sdk_SetEntSchemaFloat2 = None;
        }
    }

    #[test]
    fn crouch_speed_uses_only_active_player_pawns_and_restores_an_old_player_handle() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        DUCK_SCENE.set(DuckScene::default());
        DUCK_SCENE.with(|scene| {
            let mut scene = scene.borrow_mut();
            for handle in [-30, -31] {
                scene.classes.insert(handle, "CCSObserverPawn".into());
            }
            scene.classes.insert(40, "player".into());
            scene.speeds.insert(duck_services(40), 2.0);
            scene.classes.insert(-77, "player".into());
            scene.speeds.insert(duck_services(-77), 8.0);
        });
        install_duck_imports();

        // Dead T and CT slots can expose observer current pawns while retaining their teams.
        // LivePlayer::resolve returns None for each dead slot; even if one is mistakenly
        // considered active, the classname guard must reject the observer before schema access.
        for (slot, team, handle) in [(2, 2, -30), (3, 3, -31)] {
            let observer = LivePlayer {
                slot,
                controller_handle: 100 + slot,
                pawn_handle: handle,
            };
            assert_eq!(duck_speed_update_candidate(observer, None, team), None);
            assert_eq!(duck_speed_update_candidate(observer, Some(observer), team), None);
            assert_eq!(duck_speed_for_handle(handle), None);
        }
        DUCK_SCENE.with(|scene| {
            let scene = scene.borrow();
            assert_eq!(scene.component_reads, 0);
            assert_eq!(scene.speed_reads, 0);
        });

        let active_player = LivePlayer {
            slot: 4,
            controller_handle: 104,
            pawn_handle: 40,
        };
        assert_eq!(duck_speed_update_candidate(active_player, Some(active_player), 3), Some(2.0));
        assert!(super::set_duck_speed_for_handle(active_player.pawn_handle, 8.0));

        // Cleanup uses the saved full handle and does not require it to be the slot's current pawn.
        let old_owner = OwnedFloat {
            previous: 4.5,
            installed: 8.0,
        };
        assert!(release_duck_speed(-77, old_owner));
        DUCK_SCENE.with(|scene| {
            let scene = scene.borrow();
            assert_eq!(scene.speeds[&duck_services(active_player.pawn_handle)], 8.0);
            assert_eq!(scene.speeds[&duck_services(-77)], 4.5);
            assert_eq!(scene.speed_writes, 2);
        });

        clear_duck_imports();
    }

    #[test]
    fn crouch_speed_claims_once_reasserts_engine_resets_and_releases_external_override() {
        let mut owned = HashMap::new();
        assert_eq!(update_owned_minimum(&mut owned, -77, 5.0, 8.0), Some(8.0));
        assert_eq!(
            owned[&-77],
            OwnedFloat {
                previous: 5.0,
                installed: 8.0
            }
        );
        assert_eq!(update_owned_minimum(&mut owned, -77, 4.0, 8.0), Some(8.0));
        assert_eq!(
            owned[&-77],
            OwnedFloat {
                previous: 5.0,
                installed: 8.0
            }
        );
        assert_eq!(update_owned_minimum(&mut owned, -77, 8.0, 8.0), None);
        assert_eq!(owned_float_restore(owned[&-77], 8.0), Some(5.0));
        assert_eq!(owned_float_restore(owned[&-77], 8.5), None);
        assert_eq!(update_owned_minimum(&mut owned, -77, 8.5, 8.0), None);
        assert!(!owned.contains_key(&-77));
    }

    #[test]
    fn public_property_disable_releases_only_owned_values_and_reenable_recaptures_baseline() {
        let mut owned = HashMap::new();
        assert_eq!(update_owned_minimum(&mut owned, -77, 4.0, 8.0), Some(8.0));
        let first_owner = owned.remove(&-77).expect("enabled update captures the original value");

        // Disable restores the original value and releases its ownership snapshot.
        let restored = owned_float_restore(first_owner, 8.0).expect("the plugin still owns the installed value");
        assert_eq!(restored, 4.0);
        assert!(owned.is_empty());

        // Re-enable captures that restored value as the new ownership baseline.
        assert_eq!(update_owned_minimum(&mut owned, -77, restored, 8.0), Some(8.0));
        assert_eq!(owned[&-77].previous, 4.0);

        // If an external owner changes the property, disable relinquishes it instead of overwriting it.
        let reenabled_owner = owned.remove(&-77).expect("re-enable owns the new write");
        assert_eq!(owned_float_restore(reenabled_owner, 9.0), None);
        assert!(owned.is_empty());
        let mut properties = State::default();
        assert!(properties.cleanup_complete(false));
        properties.duck_speed.insert(-77, reenabled_owner);
        assert!(properties.cleanup_complete(true));
        assert!(!properties.cleanup_complete(false));
        properties.duck_speed.clear();
        properties.model_scales.insert(
            100,
            OwnedScale {
                kind: ScaleKind::DroppedWeapon,
                value: reenabled_owner,
                confirmed: true,
            },
        );
        assert!(!properties.cleanup_complete(false));
        properties.model_scale_restore_pending.insert(100);
        assert!(properties.cleanup_complete(true));
        assert!(!properties.cleanup_complete(false));
        assert!(!properties.is_restored());
    }

    #[test]
    fn map_change_discards_ownership_before_same_handles_can_be_restored() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        DUCK_SCENE.set(DuckScene::default());
        DUCK_SCENE.with(|scene| {
            let mut scene = scene.borrow_mut();
            scene.classes.insert(40, "player".into());
            scene.speeds.insert(duck_services(40), 8.0);
        });
        install_duck_imports();
        let mut properties = State::default();
        let owner = OwnedFloat {
            previous: 2.0,
            installed: 8.0,
        };
        properties.duck_speed.insert(40, owner);
        properties.model_scales.insert(
            123,
            OwnedScale {
                kind: ScaleKind::DroppedWeapon,
                value: owner,
                confirmed: true,
            },
        );
        properties.model_scale_restore_pending.insert(123);
        let mut players = PlayerTracker::default();
        players.connect(2);
        players.spawn(2, 1, 40);
        properties.weapon_inventory.insert(
            2,
            WeaponInventory {
                player: LivePlayer {
                    slot: 2,
                    controller_handle: 102,
                    pawn_handle: 40,
                },
                identity: players.identity(2).unwrap(),
                weapons: HashMap::from([(123, "weapon_ak47".into())]),
            },
        );

        properties.discard_map_state();
        properties.restore_all();
        assert!(properties.cleanup_complete(false));
        assert!(properties.weapon_inventory.is_empty());
        DUCK_SCENE.with(|scene| {
            let scene = scene.borrow();
            assert_eq!(scene.speeds[&duck_services(40)], 8.0);
            assert_eq!(scene.speed_writes, 0);
        });
        clear_duck_imports();
    }

    #[test]
    fn model_scale_refuses_to_call_missing_sdk_imports() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        assert!(!State::model_scale_imports_available());
        assert_eq!(State::entity_model_scale(1), None);
        assert!(!State::write_entity_model_scale(1, 2.0));
    }
}
