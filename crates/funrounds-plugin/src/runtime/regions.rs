// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use funrounds_core::regions::{Position, TrampolineLatch, TrampolineRegion, medical_smoke_team};
use plugify::{Str, Vec3};
use std::collections::{HashMap, HashSet};

mod trampoline;

const SMOKE_PROJECTILE: &str = "smokegrenade_projectile";
const GRENADE_CLASS: &str = "CBaseGrenade";
const THROWER_FIELD: &str = "m_hThrower";
const ON_GROUND: i32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SmokeThrow {
    player: PlayerIdentity,
    team: Option<i32>,
    round: RoundGeneration,
    tick: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SmokeHealing {
    radius: f32,
    interval_seconds: f64,
    heal: funrounds_core::HealingAmount,
    heal_enemies: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SmokeProjectile {
    handle: i32,
    thrower: i32,
    tick: i32,
    round: RoundGeneration,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SmokeReceipt {
    team: i32,
    player: PlayerIdentity,
    round: RoundGeneration,
}

#[derive(Clone, Copy)]
struct SmokeDetonation {
    handle: i32,
    entity_index: i32,
    origin: Position,
    round: RoundGeneration,
    tick: i32,
    time: f64,
}

impl SmokeDetonation {
    fn can_wait_for_receipt(self, tick: i32, round: RoundGeneration) -> bool {
        // At most one tick separates the observations; both adjacent-tick
        // windows must close before the pair can be accepted.
        self.round == round && tick <= self.tick.saturating_add(3)
    }
}

#[derive(Clone, Copy)]
struct SmokeCloud {
    handle: i32,
    entity_index: i32,
    team: i32,
    player: PlayerIdentity,
    healing: SmokeHealing,
    origin: Position,
    round: RoundGeneration,
    next_pulse: f64,
}

#[derive(Default)]
pub(super) struct State {
    smoke_active: bool,
    pending_throws: Vec<SmokeThrow>,
    smoke_projectiles: Vec<SmokeProjectile>,
    smoke_receipts: HashMap<i32, SmokeReceipt>,
    smoke_healing: HashMap<i32, (PlayerIdentity, SmokeHealing)>,
    pending_detonations: HashMap<i32, SmokeDetonation>,
    observed_smokes: HashSet<i32>,
    smokes: HashMap<i32, SmokeCloud>,
    next_smoke_pulse: Option<f64>,
    trampoline_latches: HashMap<i32, TrampolineLatch>,
    trampoline_layout: Option<Option<TrampolineRegion>>,
}

impl State {
    pub(super) fn reset_trampoline_layout(&mut self) {
        self.trampoline_layout = None;
    }

    fn begin_smoke_activation(&mut self, existing: impl IntoIterator<Item = i32>) {
        self.smoke_active = true;
        self.pending_throws.clear();
        self.smoke_projectiles.clear();
        self.smoke_receipts.clear();
        self.smoke_healing.clear();
        self.pending_detonations.clear();
        self.smokes.clear();
        self.next_smoke_pulse = None;
        self.observed_smokes = existing.into_iter().collect();
    }

    fn disable_smoke(&mut self) {
        self.smoke_active = false;
        self.pending_throws.clear();
        self.smoke_projectiles.clear();
        self.smoke_receipts.clear();
        self.smoke_healing.clear();
        self.pending_detonations.clear();
        self.observed_smokes.clear();
        self.smokes.clear();
        self.next_smoke_pulse = None;
    }

    fn observe_smoke_throw(&mut self, throw: SmokeThrow) {
        self.pending_throws.push(throw);
    }

    fn observe_smoke_projectile(&mut self, projectile: SmokeProjectile) {
        if !self.observed_smokes.insert(projectile.handle) {
            return;
        }
        self.smoke_projectiles.push(projectile);
    }

    /// Pair by thrower handle and the adjacent engine tick window. Ambiguous many-to-many pairs are discarded.
    fn resolve_smoke_projectiles(&mut self, tick: i32, round: RoundGeneration) {
        let mut throws_by_projectile = vec![Vec::new(); self.smoke_projectiles.len()];
        let mut projectiles_by_throw = vec![Vec::new(); self.pending_throws.len()];
        for (throw_index, throw) in self.pending_throws.iter().enumerate() {
            for (projectile_index, projectile) in self.smoke_projectiles.iter().enumerate() {
                if throw.round == round
                    && projectile.round == round
                    && projectile.thrower == throw.player.pawn_handle as i32
                    && throw.tick.abs_diff(projectile.tick) <= 1
                {
                    projectiles_by_throw[throw_index].push(projectile_index);
                    throws_by_projectile[projectile_index].push(throw_index);
                }
            }
        }

        let mut resolved_throws = HashSet::new();
        let mut resolved_projectiles = HashSet::new();
        for (throw_index, projectile_indexes) in projectiles_by_throw.iter().enumerate() {
            if projectile_indexes.len() > 1 || projectile_indexes.iter().any(|index| throws_by_projectile[*index].len() > 1) {
                // Do not let an ambiguous association become a match as older
                // candidates independently age out of the window.
                resolved_throws.insert(throw_index);
                resolved_projectiles.extend(projectile_indexes.iter().copied());
                continue;
            }
            let [projectile_index] = projectile_indexes.as_slice() else { continue };
            let throw = self.pending_throws[throw_index];
            let projectile = self.smoke_projectiles[*projectile_index];
            if tick <= throw.tick.saturating_add(1) || tick <= projectile.tick.saturating_add(1) {
                continue;
            }
            let detonation = self.pending_detonations.remove(&projectile.handle);
            if let Some(team) = throw.team {
                if let Some(detonation) = detonation {
                    if detonation.can_wait_for_receipt(tick, round)
                        && let Some((owner, healing)) = self.smoke_healing.get(&throw.player.slot).copied()
                        && owner == throw.player
                    {
                        self.open_smoke_cloud(detonation, team, throw.player, healing);
                    }
                } else {
                    self.smoke_receipts.insert(
                        projectile.handle,
                        SmokeReceipt {
                            team,
                            player: throw.player,
                            round: throw.round,
                        },
                    );
                }
            }
            resolved_throws.insert(throw_index);
            resolved_projectiles.insert(*projectile_index);
        }

        self.pending_throws = self
            .pending_throws
            .drain(..)
            .enumerate()
            .filter_map(|(index, throw)| {
                (!resolved_throws.contains(&index)
                    && throw.round == round
                    // A projectile can arrive one tick after its throw and needs
                    // its own adjacent tick to leave the association window.
                    && tick <= throw.tick.saturating_add(2))
                .then_some(throw)
            })
            .collect();
        self.smoke_projectiles = self
            .smoke_projectiles
            .drain(..)
            .enumerate()
            .filter_map(|(index, projectile)| {
                (!resolved_projectiles.contains(&index) && projectile.round == round && tick <= projectile.tick.saturating_add(2))
                    .then_some(projectile)
            })
            .collect();
        self.pending_detonations
            .retain(|_, detonation| detonation.can_wait_for_receipt(tick, round));
    }

    fn observe_smoke_detonation(&mut self, detonation: SmokeDetonation) -> bool {
        let handle = detonation.handle;
        if self.smokes.contains_key(&handle) {
            return false;
        }
        if let Some(receipt) = self.take_smoke_receipt_context(handle, detonation.round)
            && let Some((owner, healing)) = self.smoke_healing.get(&receipt.player.slot).copied()
            && owner == receipt.player
        {
            self.open_smoke_cloud(detonation, receipt.team, receipt.player, healing);
            return true;
        }
        // Keep the first native event, not a borrowed event pointer. Only a
        // same-round receipt for the exact full handle can turn it into a cloud.
        self.pending_detonations.entry(handle).or_insert(detonation);
        false
    }

    fn open_smoke_cloud(&mut self, detonation: SmokeDetonation, team: i32, player: PlayerIdentity, healing: SmokeHealing) {
        self.smokes.insert(
            detonation.handle,
            SmokeCloud {
                handle: detonation.handle,
                entity_index: detonation.entity_index,
                team,
                player,
                healing,
                origin: detonation.origin,
                round: detonation.round,
                next_pulse: detonation.time + healing.interval_seconds,
            },
        );
        self.next_smoke_pulse = self.smokes.values().map(|smoke| smoke.next_pulse).min_by(f64::total_cmp);
    }

    #[cfg(test)]
    fn take_smoke_receipt(&mut self, handle: i32, round: RoundGeneration) -> Option<i32> {
        self.take_smoke_receipt_context(handle, round).map(|receipt| receipt.team)
    }

    fn take_smoke_receipt_context(&mut self, handle: i32, round: RoundGeneration) -> Option<SmokeReceipt> {
        let receipt = self.smoke_receipts.remove(&handle)?;
        (receipt.round == round).then_some(receipt)
    }

    fn forget_player_latch(&mut self, slot: i32) {
        self.trampoline_latches.remove(&slot);
    }
}

pub(super) fn probe(events: &EventCapabilities, capabilities: &mut funrounds_core::Capabilities, reasons: &mut Vec<String>) {
    let mut smoke = crate::capability::Probe::default();
    crate::capability::imports!(smoke;
        __s2sdk_GetGameTime, __s2sdk_GetGameTickCount, __s2sdk_GetFirstActiveEntity, __s2sdk_GetNextActiveEntity,
        __s2sdk_GetMaxClients, __s2sdk_IsClientInGame, __s2sdk_IsClientAlive,
        __s2sdk_GetClientTeam, __s2sdk_GetClientAbsOrigin, __s2sdk_GetClientHealth, __s2sdk_SetClientHealth,
        __s2sdk_PlayerSlotToEntHandle, __s2sdk_GetEventPlayerSlot, __s2sdk_GetEventString,
        __s2sdk_GetEventInt, __s2sdk_GetEventFloat, __s2sdk_EntIndexToEntHandle,
        __s2sdk_IsValidEntHandle, __s2sdk_EntHandleToEntPointer, __s2sdk_EntPointerToEntHandle,
        __s2sdk_GetEntityClassname, __s2sdk_GetEntSchemaEnt2, __s2sdk_FindConVar, __s2sdk_GetConVarValue,
    );
    smoke.require(events.grenade_thrown, "event:grenade_thrown");
    smoke.require(events.smoke_events, "events:smokegrenade_detonate/smokegrenade_expired");
    smoke.require(events.combat_events, "events:player_spawn/player_death");
    smoke.require(
        shooting::teammates_are_friendly().is_ok(),
        "convar:mp_teammates_are_enemies (readable boolean)",
    );
    smoke.schema(GRENADE_CLASS, THROWER_FIELD);
    capabilities.medical_smoke = smoke.record("medical_smoke", reasons);

    let mut trampoline = crate::capability::Probe::default();
    crate::capability::imports!(trampoline;
        __s2sdk_GetCurrentMap, __s2sdk_GetMaxClients,
        __s2sdk_GetClientAbsOrigin, __s2sdk_GetClientAbsVelocity, __s2sdk_SetClientAbsVelocity,
        __s2sdk_GetClientFlags, __s2sdk_FindEntityByClassname, __s2sdk_IsValidEntHandle,
        __s2sdk_EntHandleToEntPointer, __s2sdk_GetEntityAbsOrigin,
        __s2sdk_GetEntSchema2, __s2sdk_GetEntSchemaVector3D2, __s2sdk_TraceHull,
    );
    for (class, field) in [
        ("SpawnPoint", "m_bEnabled"),
        ("CBaseTrigger", "m_bDisabled"),
        ("CBaseEntity", "m_pCollision"),
        ("CCollisionProperty", "m_vecMins"),
        ("CCollisionProperty", "m_vecMaxs"),
    ] {
        trampoline.schema(class, field);
    }
    trampoline.require(events.combat_events, "events:player_spawn/player_death");
    capabilities.trampoline = trampoline.record("trampoline", reasons);
}

impl Runtime {
    fn medical_smoke_enabled(&self) -> bool {
        self.classic_enabled()
            && self.effects_ready
            && active_combat_phase(self.controller.phase())
            && self.faults.capabilities().medical_smoke
            && self.demands("medical_smoke")
    }

    fn trampoline_enabled(&self) -> bool {
        self.classic_enabled()
            && self.effects_ready
            && active_combat_phase(self.controller.phase())
            && self.faults.capabilities().trampoline
            && self.controller.current_mode().is_some_and(|mode| mode.world.trampoline.is_some())
    }

    fn active_trampoline_region(&mut self) -> Option<TrampolineRegion> {
        if !self.trampoline_enabled() {
            return None;
        }
        if self.regions.trampoline_layout.is_none() {
            let map = s2sdk::GetCurrentMap();
            if map.as_str().is_empty() {
                return None;
            }
            let trampoline_settings = self.controller.current_mode().and_then(|mode| mode.world.trampoline)?;
            let layout = trampoline::discover(trampoline_settings.radius, trampoline_settings.half_height);
            match &layout {
                Some(pad) => crate::logging::emit!(
                    Debug,
                    "movement",
                    "trampoline map={} source={} center={:?}",
                    map.as_str(),
                    pad.source,
                    pad.region.center
                ),
                None => crate::logging::emit!(Warn, "movement", "trampoline inactive on {}: no safe placement", map.as_str()),
            }
            self.regions.trampoline_layout = Some(layout.map(|pad| pad.region));
        }
        self.regions.trampoline_layout.flatten()
    }

    fn sync_smoke_tracking(&mut self, enabled: bool) {
        match (enabled, self.regions.smoke_active) {
            (true, false) => {
                let existing = game::entity_handles(SMOKE_PROJECTILE)
                    .into_iter()
                    .filter(|handle| complete_entity(*handle))
                    .collect::<Vec<_>>();
                self.regions.begin_smoke_activation(existing);
            }
            (false, true) => self.regions.disable_smoke(),
            _ => {}
        }
    }

    fn scan_smoke_projectiles(&mut self, tick: i32) {
        if tick < 0 || !self.regions.smoke_active {
            return;
        }
        let round = self.controller.generation();
        self.regions.observed_smokes.retain(|handle| complete_entity(*handle));
        self.regions.smoke_receipts.retain(|handle, _| complete_entity(*handle));
        self.regions
            .smoke_projectiles
            .retain(|projectile| projectile.round == round && is_smoke_projectile(projectile.handle));

        // Discovery needs the active entity list only while a throw is awaiting
        // attribution. Existing candidates can be checked by full handle.
        if !self.regions.pending_throws.is_empty() {
            for projectile in &mut self.regions.smoke_projectiles {
                let pointer = s2sdk::EntHandleToEntPointer(projectile.handle);
                projectile.thrower = s2sdk::GetEntSchemaEnt2(pointer, &Str::from_str(GRENADE_CLASS), &Str::from_str(THROWER_FIELD), 0);
            }
            for handle in game::entity_handles(SMOKE_PROJECTILE) {
                if self.regions.observed_smokes.contains(&handle) || !complete_entity(handle) {
                    continue;
                }
                let pointer = s2sdk::EntHandleToEntPointer(handle);
                let thrower = s2sdk::GetEntSchemaEnt2(pointer, &Str::from_str(GRENADE_CLASS), &Str::from_str(THROWER_FIELD), 0);
                self.regions.observe_smoke_projectile(SmokeProjectile {
                    handle,
                    thrower,
                    tick,
                    round,
                });
            }
        }
        self.regions.pending_detonations.retain(|handle, _| is_smoke_projectile(*handle));
        self.regions.resolve_smoke_projectiles(tick, round);
    }

    /// Read the event while its borrowed engine pointer is valid; only owned identities and values persist.
    pub(super) fn on_region_event(&mut self, name: &str, event: usize) {
        match name {
            "smokegrenade_detonate" => self.start_smoke(event),
            "smokegrenade_expired" => self.expire_smoke(event),
            _ => {}
        }
    }

    pub(super) fn record_smoke_throw(&mut self, slot: i32) {
        let enabled = self.medical_smoke_enabled();
        self.sync_smoke_tracking(enabled);
        if !enabled {
            return;
        }
        let friendly = match shooting::teammates_are_friendly() {
            Ok(friendly) => friendly,
            Err(error) => {
                self.handle_fault(Fault::mechanism(Mechanism::MedicalSmoke, error));
                return;
            }
        };
        let Some(player) = LivePlayer::resolve(slot).filter(|player| player.pawn_controller() == Some(player.controller_handle)) else {
            return;
        };
        let Some(task) = self.combat_task(player) else { return };
        let healing = self.life_state(slot).and_then(|state| state.mechanisms.medical_smoke);
        // Consume native throws even when they cannot heal, so their older
        // projectiles are not rediscovered after the friendly-fire policy changes.
        let raw_team = s2sdk::GetClientTeam(slot) as i32;
        let team = if healing.is_some_and(|settings| settings.heal_enemies) {
            matches!(raw_team, 2 | 3).then_some(raw_team)
        } else {
            medical_smoke_team(raw_team, !friendly)
        };
        let tick = s2sdk::GetGameTickCount();
        if tick < 0 {
            return;
        }
        self.regions.observe_smoke_throw(SmokeThrow {
            player: task.player,
            team,
            round: task.round,
            tick,
        });
        if let Some(settings) = healing {
            self.regions.smoke_healing.insert(
                task.player.slot,
                (
                    task.player,
                    SmokeHealing {
                        radius: settings.radius,
                        interval_seconds: settings.interval_seconds,
                        heal: settings.heal,
                        heal_enemies: settings.heal_enemies,
                    },
                ),
            );
        } else {
            self.regions.smoke_healing.remove(&task.player.slot);
        }
        self.scan_smoke_projectiles(tick);
    }

    fn start_smoke(&mut self, event: usize) {
        let enabled = self.medical_smoke_enabled();
        self.sync_smoke_tracking(enabled);
        if !enabled {
            return;
        }
        let entity_index = s2sdk::GetEventInt(event, &Str::from_str("entityid"));
        let handle = s2sdk::EntIndexToEntHandle(entity_index);
        if !is_smoke_projectile(handle) {
            return;
        }
        let origin = Position {
            x: s2sdk::GetEventFloat(event, &Str::from_str("x")),
            y: s2sdk::GetEventFloat(event, &Str::from_str("y")),
            z: s2sdk::GetEventFloat(event, &Str::from_str("z")),
        };
        if !origin.is_finite() {
            return;
        }
        let now = f64::from(s2sdk::GetGameTime());
        if !now.is_finite() {
            self.handle_fault(Fault::mechanism(
                Mechanism::MedicalSmoke,
                "game time is not finite when a smoke cloud starts",
            ));
            return;
        }
        let tick = s2sdk::GetGameTickCount();
        if tick < 0 {
            return;
        }
        let matched = self.regions.observe_smoke_detonation(SmokeDetonation {
            handle,
            entity_index,
            origin,
            round: self.controller.generation(),
            tick,
            time: now,
        });
        if self.diagnostics() {
            crate::logging::emit!(Debug, "movement", "medical_smoke=detonate tick={tick} handle={handle} matched={matched}");
        }
    }

    fn expire_smoke(&mut self, event: usize) {
        let entity_index = s2sdk::GetEventInt(event, &Str::from_str("entityid"));
        let event_handle = s2sdk::EntIndexToEntHandle(entity_index);
        let mut expired = self
            .regions
            .smokes
            .iter()
            .filter_map(|(handle, smoke)| {
                (smoke.entity_index == entity_index && (event_handle == *handle || !complete_entity(*handle))).then_some(*handle)
            })
            .collect::<HashSet<_>>();
        expired.extend(
            self.regions
                .observed_smokes
                .iter()
                .copied()
                .filter(|handle| event_handle == *handle || !complete_entity(*handle)),
        );
        expired.extend(
            self.regions
                .smoke_receipts
                .keys()
                .copied()
                .filter(|handle| event_handle == *handle || !complete_entity(*handle)),
        );
        self.regions
            .pending_detonations
            .retain(|handle, _| event_handle != *handle && complete_entity(*handle));
        for handle in expired {
            self.regions.smokes.remove(&handle);
            self.regions.smoke_receipts.remove(&handle);
            self.regions.smoke_projectiles.retain(|projectile| projectile.handle != handle);
        }
        self.regions.observed_smokes.retain(|handle| complete_entity(*handle));
        // The native expiry event can arrive before deletion. Never rediscover
        // that same full handle as a new projectile during another throw.
        if is_smoke_projectile(event_handle) {
            self.regions.observed_smokes.insert(event_handle);
        }
        if self.regions.smokes.is_empty() {
            self.regions.next_smoke_pulse = None;
        }
    }

    pub(crate) fn update_regions(&mut self, now: f64) {
        let smoke_enabled = self.medical_smoke_enabled();
        self.sync_smoke_tracking(smoke_enabled);
        if smoke_enabled
            && (!self.regions.pending_throws.is_empty() || !self.regions.smoke_projectiles.is_empty() || !self.regions.pending_detonations.is_empty())
        {
            self.scan_smoke_projectiles(s2sdk::GetGameTickCount());
        }
        if self.regions.smokes.is_empty() {
            self.regions.next_smoke_pulse = None;
        } else {
            let generation = self.controller.generation();
            self.regions
                .smokes
                .retain(|_, smoke| smoke.round == generation && complete_entity(smoke.handle));
            if self.regions.smokes.is_empty() {
                self.regions.next_smoke_pulse = None;
            } else if !now.is_finite() {
                self.regions.smokes.clear();
                self.regions.next_smoke_pulse = None;
                self.handle_fault(Fault::mechanism(Mechanism::MedicalSmoke, "game time is not finite during smoke healing"));
            } else {
                let due = self
                    .regions
                    .smokes
                    .values()
                    .filter(|smoke| now >= smoke.next_pulse)
                    .copied()
                    .collect::<Vec<_>>();
                for smoke in due {
                    if let Some(current) = self.regions.smokes.get_mut(&smoke.handle) {
                        current.next_pulse = now + smoke.healing.interval_seconds;
                    }
                    self.heal_smoke_recipients(smoke);
                }
                self.regions.next_smoke_pulse = self.regions.smokes.values().map(|smoke| smoke.next_pulse).min_by(f64::total_cmp);
            }
        }

        if let Some(region) = self.active_trampoline_region() {
            self.update_trampoline_players(region);
        } else {
            self.regions.trampoline_latches.clear();
        }
    }

    fn heal_smoke_recipients(&mut self, smoke: SmokeCloud) {
        if !self.players.validates_connection(smoke.player) {
            return;
        }
        if !smoke.healing.heal_enemies {
            match shooting::teammates_are_friendly() {
                Ok(true) => {}
                Ok(false) => return,
                Err(error) => {
                    self.handle_fault(Fault::mechanism(Mechanism::MedicalSmoke, error));
                    return;
                }
            }
        }
        for slot in 0..s2sdk::GetMaxClients() {
            let Some(player) = LivePlayer::resolve(slot) else { continue };
            let team = s2sdk::GetClientTeam(slot) as i32;
            let position = position(s2sdk::GetClientAbsOrigin(slot));
            if !position.is_finite() || (!smoke.healing.heal_enemies && smoke.team != team) {
                continue;
            }
            if !position.within_sphere(smoke.origin, smoke.healing.radius) {
                continue;
            }
            let Some(task) = self.combat_task(player) else { continue };
            let Some(base) = self
                .combat
                .lives
                .get(&slot)
                .filter(|(expected, _)| *expected == task)
                .map(|(_, life)| life.attributes().health)
            else {
                continue;
            };
            if self.effects.get(&slot).is_none_or(|effect| effect.has_pending_loadout()) {
                continue;
            }
            let Some(cap) = self.life_state(slot).map(|state| state.modifiers.healing_cap_base_multiple) else {
                continue;
            };
            super::composed::heal(player, base, smoke.healing.heal, cap);
        }
    }

    fn update_trampoline_players(&mut self, region: TrampolineRegion) {
        let Some(settings) = self.controller.current_mode().and_then(|mode| mode.world.trampoline) else {
            return;
        };
        for slot in 0..s2sdk::GetMaxClients() {
            let Some(player) = LivePlayer::resolve(slot) else {
                self.regions.trampoline_latches.remove(&slot);
                continue;
            };
            let Some(task) = self.combat_task(player) else {
                self.regions.trampoline_latches.remove(&slot);
                continue;
            };
            if self.effects.get(&slot).is_none_or(|effect| effect.has_pending_loadout()) {
                continue;
            }
            let position = position(s2sdk::GetClientAbsOrigin(slot));
            let grounded = s2sdk::GetClientFlags(slot) & ON_GROUND != 0;
            let step = self.regions.trampoline_latches.entry(slot).or_default().observe_with(
                task.player,
                position,
                grounded,
                region,
                settings.radius,
                settings.half_height,
            );
            if step.triggered {
                self.launch_trampoline(player, task.player);
            }
        }
    }

    fn launch_trampoline(&mut self, player: LivePlayer, identity: PlayerIdentity) {
        if !trampoline::launch_clear(s2sdk::GetClientAbsOrigin(player.slot), player.pawn_handle) {
            return;
        }
        if let Err(error) = self.interrupt_movement_for_impulse(player) {
            self.handle_fault(error.context("trampoline movement interruption"));
            return;
        }
        if self.owned_live_player(identity) != Some(player) || !self.trampoline_enabled() {
            return;
        }
        let before = s2sdk::GetClientAbsVelocity(player.slot);
        if !finite_velocity(before) {
            self.record_fault(Fault::operation_for_slot(
                "trampoline.launch",
                player.slot,
                format!(
                    "nonfinite grounded velocity: pawn={} actual=({}, {}, {})",
                    player.pawn_handle, before.x, before.y, before.z
                ),
            ));
            return;
        }
        let requested = Vec3 {
            x: before.x,
            y: before.y,
            z: self
                .controller
                .current_mode()
                .and_then(|mode| mode.world.trampoline)
                .map_or(0.0, |settings| settings.launch_velocity_z),
        };
        s2sdk::SetClientAbsVelocity(player.slot, &requested);
        if LivePlayer::resolve(player.slot) != Some(player) || self.players.identity(player.slot) != Some(identity) {
            return;
        }
        self.say(player.slot, "trampoline.launched", &[]);
    }

    pub(super) fn clear_regions_round(&mut self) {
        self.regions.disable_smoke();
        self.regions.trampoline_latches.clear();
    }

    pub(super) fn clear_region_player_life(&mut self, slot: i32) {
        self.regions.forget_player_latch(slot);
        self.regions.smoke_healing.remove(&slot);
    }

    pub(super) fn takeover_trampoline(&mut self, previous_owners: &[i32], identity: PlayerIdentity) {
        let mut transferred = None;
        for slot in previous_owners {
            if let Some(mut latch) = self.regions.trampoline_latches.remove(slot)
                && latch.rebind(identity)
            {
                transferred = Some(latch);
            }
        }
        self.regions.trampoline_latches.remove(&identity.slot);
        if let Some(latch) = transferred {
            self.regions.trampoline_latches.insert(identity.slot, latch);
        }
    }
}

fn is_smoke_projectile(handle: i32) -> bool {
    complete_entity(handle) && s2sdk::GetEntityClassname(handle).as_str() == SMOKE_PROJECTILE
}

fn complete_entity(handle: i32) -> bool {
    crate::game::live_entity_pointer(handle).is_some()
}

fn finite_velocity(velocity: Vec3) -> bool {
    velocity.x.is_finite() && velocity.y.is_finite() && velocity.z.is_finite()
}

fn position(value: Vec3) -> Position {
    Position {
        x: value.x,
        y: value.y,
        z: value.z,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use funrounds_core::regions::MEDICAL_SMOKE_INTERVAL_SECONDS;
    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::Relaxed};

    #[test]
    fn medical_smoke_keeps_the_pulse_and_other_recipient_but_quarantines_a_shared_rule_fault() {
        static PLAYER: AtomicI32 = AtomicI32::new(90);
        static PEER: AtomicI32 = AtomicI32::new(90);
        static BAD_RULE: AtomicBool = AtomicBool::new(false);
        unsafe extern "C" fn health(slot: i32) -> i32 {
            match slot {
                2 => PLAYER.load(Relaxed),
                5 => PEER.load(Relaxed),
                _ => 90,
            }
        }
        unsafe extern "C" fn write(slot: i32, value: i32) {
            match slot {
                2 => PLAYER.store(value, Relaxed),
                5 => PEER.store(value, Relaxed),
                _ => {}
            }
        }
        unsafe extern "C" fn team(_: i32) -> s2sdk::CSTeam {
            s2sdk::CSTeam::T
        }
        unsafe extern "C" fn find(_: &Str) -> u64 {
            1
        }
        unsafe extern "C" fn rule(_: u64) -> Str {
            Str::from_str(if BAD_RULE.load(Relaxed) { "invalid" } else { "0" })
        }
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let (mut runtime, _imports) = crate::runtime::tests::composed_runtime(
            r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","abilities":{"medical_smoke":true}}]}"#,
        );
        crate::runtime::tests::add_composed_second(&mut runtime);
        unsafe {
            s2sdk::__s2sdk_GetClientHealth = Some(health);
            s2sdk::__s2sdk_SetClientHealth = Some(write);
            s2sdk::__s2sdk_GetClientTeam = Some(team);
            s2sdk::__s2sdk_FindConVar = Some(find);
            s2sdk::__s2sdk_GetConVarValue = Some(rule);
        }
        PEER.store(90, Relaxed);
        PLAYER.store(90, Relaxed);
        BAD_RULE.store(false, Relaxed);
        let round = runtime.controller.generation();
        runtime.regions.smoke_active = true;
        runtime.regions.next_smoke_pulse = Some(1.0);
        runtime.regions.smokes.insert(
            123,
            SmokeCloud {
                handle: 123,
                entity_index: 123,
                team: 2,
                player: runtime.players.identity(2).unwrap(),
                healing: SmokeHealing {
                    radius: 160.0,
                    interval_seconds: MEDICAL_SMOKE_INTERVAL_SECONDS,
                    heal: funrounds_core::HealingAmount::Fixed(5),
                    heal_enemies: false,
                },
                origin: position(s2sdk::GetClientAbsOrigin(2)),
                round,
                next_pulse: 1.0,
            },
        );
        runtime.update_regions(1.0);
        runtime.update_regions(1.0);
        assert_eq!((s2sdk::GetClientHealth(2), s2sdk::GetClientHealth(5)), (95, 95));
        assert_eq!(runtime.regions.smokes.len(), 1);
        assert_eq!(runtime.regions.next_smoke_pulse, Some(1.0 + MEDICAL_SMOKE_INTERVAL_SECONDS));
        assert_eq!(runtime.controller.generation(), round);
        assert_eq!(runtime.controller.current_mode().unwrap().id, "composed");
        assert!(runtime.faults.capabilities().medical_smoke);
        assert_eq!(runtime.faults.operation_warning_count(), 0);

        PLAYER.store(90, Relaxed);
        PEER.store(90, Relaxed);
        crate::runtime::tests::TAKEOVER_PAWN_CONTROLLER.store(107, Relaxed);
        assert_eq!(LivePlayer::resolve(2).unwrap().pawn_handle, 200);
        runtime.update_regions(1.0 + MEDICAL_SMOKE_INTERVAL_SECONDS);
        assert_eq!((s2sdk::GetClientHealth(2), s2sdk::GetClientHealth(5)), (90, 95));
        crate::runtime::tests::TAKEOVER_PAWN_CONTROLLER.store(102, Relaxed);

        BAD_RULE.store(true, Relaxed);
        runtime.update_regions(1.0 + 2.0 * MEDICAL_SMOKE_INTERVAL_SECONDS);
        assert!(!runtime.faults.capabilities().medical_smoke);
        assert!(runtime.regions.smokes.is_empty());
        unsafe {
            s2sdk::__s2sdk_GetClientTeam = None;
        }
    }

    fn round() -> RoundGeneration {
        funrounds_core::v2::RoundController::new(None, funrounds_core::v2::Capabilities::default())
            .unwrap()
            .generation()
    }

    fn identity(slot: i32, life: u64, pawn_handle: u32) -> PlayerIdentity {
        let mut players = funrounds_core::PlayerTracker::default();
        assert!(players.connect(slot));
        players.spawn(slot, life, pawn_handle).unwrap()
    }

    #[test]
    fn reenabled_smoke_receipts_match_new_projectile_handle_once() {
        let round = round();
        let mut state = State::default();
        let player = identity(3, 1, 201);
        state.begin_smoke_activation([]);
        state.smoke_healing.insert(
            player.slot,
            (
                player,
                SmokeHealing {
                    radius: 160.0,
                    interval_seconds: MEDICAL_SMOKE_INTERVAL_SECONDS,
                    heal: funrounds_core::HealingAmount::Fixed(5),
                    heal_enemies: false,
                },
            ),
        );
        state.observe_smoke_throw(SmokeThrow {
            player,
            team: Some(3),
            round,
            tick: 10,
        });
        state.observe_smoke_projectile(SmokeProjectile {
            handle: 410,
            thrower: 201,
            tick: 10,
            round,
        });
        state.resolve_smoke_projectiles(12, round);
        assert!(state.smoke_receipts.contains_key(&410));

        state.disable_smoke();
        assert!(state.smoke_receipts.is_empty());
        state.begin_smoke_activation([410]);

        state.observe_smoke_throw(SmokeThrow {
            player,
            team: Some(2),
            round,
            tick: 20,
        });
        state.observe_smoke_projectile(SmokeProjectile {
            handle: 410,
            thrower: 201,
            tick: 20,
            round,
        });
        state.observe_smoke_projectile(SmokeProjectile {
            handle: 411,
            thrower: 201,
            tick: 21,
            round,
        });

        state.resolve_smoke_projectiles(21, round);
        assert!(!state.smoke_receipts.contains_key(&411));
        state.resolve_smoke_projectiles(23, round);
        assert_eq!(state.take_smoke_receipt(410, round), None, "preexisting smoke cannot be rebuilt");
        assert_eq!(state.take_smoke_receipt(411, round), Some(2));
        assert_eq!(
            state.take_smoke_receipt(411, round),
            None,
            "duplicate detonate consumes no second receipt"
        );
    }

    #[test]
    fn adjacent_tick_smoke_pair_survives_until_both_matching_windows_close() {
        let round = round();
        let mut state = State::default();
        state.begin_smoke_activation([]);
        let player = identity(3, 1, 201);
        state.smoke_healing.insert(
            player.slot,
            (
                player,
                SmokeHealing {
                    radius: 160.0,
                    interval_seconds: MEDICAL_SMOKE_INTERVAL_SECONDS,
                    heal: funrounds_core::HealingAmount::Fixed(5),
                    heal_enemies: false,
                },
            ),
        );
        state.observe_smoke_throw(SmokeThrow {
            player,
            team: Some(2),
            round,
            tick: 40,
        });
        state.observe_smoke_projectile(SmokeProjectile {
            handle: 420,
            thrower: 201,
            tick: 41,
            round,
        });

        let origin = Position { x: 1.0, y: 2.0, z: 3.0 };
        let detonation = SmokeDetonation {
            handle: 420,
            entity_index: 20,
            origin,
            round,
            tick: 41,
            time: 1.5,
        };
        assert!(!state.observe_smoke_detonation(detonation));
        state.resolve_smoke_projectiles(41, round);
        state.resolve_smoke_projectiles(42, round);
        assert!(state.smokes.is_empty());
        assert_eq!(state.pending_throws.len(), 1);
        assert_eq!(state.smoke_projectiles.len(), 1);

        state.resolve_smoke_projectiles(43, round);
        let cloud = &state.smokes[&420];
        assert_eq!(cloud.team, 2);
        assert_eq!(cloud.origin, origin);
        assert_eq!(state.next_smoke_pulse, Some(1.5 + MEDICAL_SMOKE_INTERVAL_SECONDS));
        assert_eq!(state.take_smoke_receipt(420, round), None);
        assert!(state.pending_throws.is_empty());
        assert!(state.smoke_projectiles.is_empty());
        assert!(state.pending_detonations.is_empty());
        assert!(!state.observe_smoke_detonation(detonation));
        assert_eq!(state.smokes.len(), 1);
    }

    #[test]
    fn non_healing_throw_does_not_supply_a_receipt_after_teams_become_friendly() {
        let round = round();
        let mut state = State::default();
        let player = identity(3, 1, 201);
        state.begin_smoke_activation([]);
        state.observe_smoke_throw(SmokeThrow {
            player,
            team: None,
            round,
            tick: 40,
        });
        state.observe_smoke_projectile(SmokeProjectile {
            handle: 420,
            thrower: 201,
            tick: 40,
            round,
        });
        state.resolve_smoke_projectiles(42, round);
        assert!(state.pending_throws.is_empty());
        assert_eq!(state.take_smoke_receipt(420, round), None);

        state.observe_smoke_throw(SmokeThrow {
            player,
            team: Some(2),
            round,
            tick: 43,
        });
        // The first projectile is still live when the new throw starts.
        state.observe_smoke_projectile(SmokeProjectile {
            handle: 420,
            thrower: 201,
            tick: 43,
            round,
        });
        state.observe_smoke_projectile(SmokeProjectile {
            handle: 421,
            thrower: 201,
            tick: 43,
            round,
        });
        state.resolve_smoke_projectiles(45, round);
        assert_eq!(state.take_smoke_receipt(420, round), None);
        assert_eq!(state.take_smoke_receipt(421, round), Some(2));
    }

    #[test]
    fn captured_smoke_cloud_survives_thrower_life_and_disconnect_cleanup() {
        let round = round();
        let mut state = State::default();
        state.smokes.insert(
            610,
            SmokeCloud {
                handle: 610,
                entity_index: 10,
                team: 2,
                player: identity(3, 1, 201),
                healing: SmokeHealing {
                    radius: 160.0,
                    interval_seconds: MEDICAL_SMOKE_INTERVAL_SECONDS,
                    heal: funrounds_core::HealingAmount::Fixed(5),
                    heal_enemies: false,
                },
                origin: Position { x: 0.0, y: 0.0, z: 0.0 },
                round,
                next_pulse: 1.0 + MEDICAL_SMOKE_INTERVAL_SECONDS,
            },
        );

        state.forget_player_latch(3);
        assert!(state.smokes.contains_key(&610));
        assert_eq!(state.smokes[&610].team, 2);
    }

    #[test]
    fn ambiguous_throw_and_projectile_pairs_are_discarded_instead_of_fifo_matched() {
        let round = round();
        let mut state = State::default();
        state.begin_smoke_activation([]);
        let player = identity(3, 1, 201);
        for tick in [30, 31] {
            state.observe_smoke_throw(SmokeThrow {
                player,
                team: Some(2),
                round,
                tick,
            });
        }
        state.observe_smoke_projectile(SmokeProjectile {
            handle: 510,
            thrower: 201,
            tick: 30,
            round,
        });
        assert!(!state.observe_smoke_detonation(SmokeDetonation {
            handle: 510,
            entity_index: 10,
            origin: Position { x: 1.0, y: 2.0, z: 3.0 },
            round,
            tick: 31,
            time: 1.5,
        }));
        state.resolve_smoke_projectiles(34, round);
        state.resolve_smoke_projectiles(35, round);
        assert!(state.smokes.is_empty());
        assert!(state.pending_detonations.is_empty());
        assert!(state.smoke_receipts.is_empty());
        assert!(state.pending_throws.is_empty());
        assert!(state.smoke_projectiles.is_empty());
    }

    #[test]
    fn earlier_smoke_candidate_waits_for_an_adjacent_throw_but_cannot_age_out_of_ambiguity() {
        let round = round();
        let player = identity(3, 1, 201);
        for later_projectile in [false, true] {
            let mut state = State::default();
            state.begin_smoke_activation([]);
            state.observe_smoke_projectile(SmokeProjectile {
                handle: 610,
                thrower: 201,
                tick: 39,
                round,
            });
            state.observe_smoke_throw(SmokeThrow {
                player,
                team: Some(2),
                round,
                tick: 40,
            });
            state.resolve_smoke_projectiles(40, round);
            if later_projectile {
                state.observe_smoke_projectile(SmokeProjectile {
                    handle: 611,
                    thrower: 201,
                    tick: 41,
                    round,
                });
            }
            for tick in 41..=43 {
                state.resolve_smoke_projectiles(tick, round);
            }
            assert_eq!(state.take_smoke_receipt(610, round), (!later_projectile).then_some(2));
            assert_eq!(state.take_smoke_receipt(611, round), None);
        }
    }
}
