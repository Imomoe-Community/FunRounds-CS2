// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;

impl Runtime {
    pub(crate) fn settle_fire_rates(&mut self) {
        let Some(cycle_offset) = self.fire_rate_cycle_offset else { return };
        let tick = s2sdk::GetGameTickCount();
        let enabled = self.demands("fire_rate");
        let diagnostics = self.diagnostics();
        let mut pending = Vec::new();
        for (&slot, effect) in &mut self.effects {
            let state = effect.fire_rate();
            if !state.active() {
                continue;
            }
            let player = enabled.then(|| LivePlayer::resolve(slot)).flatten();
            if let Some(player) = player {
                state.maintain(player);
            } else {
                state.cancel();
            }
            pending.extend(state.pending.take());
        }
        for shot in pending {
            let slot = shot.player.slot;
            if !(shot.tick..=shot.tick.saturating_add(1)).contains(&tick)
                || !self.combat_life_current(shot.task, shot.player)
                || !self.visual_effect_ready(shot.task, shot.player)
                || self.primary_occupied(slot, shot.weapon)
                || s2sdk::GetClientActiveWeapon(slot) != shot.weapon
                || s2sdk::GetEntityOwner(shot.weapon) != shot.player.pawn_handle
            {
                continue;
            }
            self.effects
                .get_mut(&slot)
                .expect("matched effect")
                .fire_rate()
                .apply(shot, cycle_offset, diagnostics);
        }
    }

    pub(super) fn retry_ammo_restores(&mut self) {
        for error in self.equipment_lifecycle.ammo_recovery.retry() {
            self.record_fault(error);
        }
    }

    pub(super) fn ammo_settlement_active(&self) -> bool {
        self.classic_enabled() && matches!(self.controller.phase(), Phase::Preparing | Phase::Running | Phase::Warmup)
    }

    pub(crate) fn settle_ammo(&mut self) {
        if !self.ammo_settlement_active() {
            return;
        }
        let generation = self.controller.generation();
        let recovery = &mut self.equipment_lifecycle.ammo_recovery;
        let mut current = Vec::new();
        for effect in self.effects.values_mut() {
            let ammo = effect.state.loadout.ammo;
            if !effect.weapon_rules().needs_ammo_settlement(ammo) || effect.round != generation || effect.has_pending_loadout() {
                continue;
            }
            let Some(player) = Self::resolve_owned_live_player(effect.identity, &self.players, &self.controllers) else {
                continue;
            };
            if let Some(inventory) = effect.weapon_rules().prepare_ammo(player, ammo, recovery) {
                current.push((player, inventory));
            }
        }
        // Retire all previous owners before the receiving player may claim a picked-up weapon.
        let mut faults = recovery.retry();
        for (player, inventory) in current {
            let effect = self.effects.get_mut(&player.slot).expect("matched effect");
            if let Err(error) = effect.weapon_rules().update_ammo(player, &inventory, recovery) {
                faults.push(error.into_fault(effect.identity));
            }
        }
        for error in faults {
            self.record_fault(error);
        }
    }

    pub(super) fn visual_effect_ready(&self, task: PlayerTask, player: LivePlayer) -> bool {
        self.effects
            .get(&player.slot)
            .is_some_and(|effect| effect.identity == task.player && effect.round == task.round && !effect.has_pending_loadout())
    }

    pub(super) fn mine_rooted(&self, task: PlayerTask) -> bool {
        self.effects
            .get(&task.player.slot)
            .is_some_and(|effect| effect.identity == task.player && effect.round == task.round && effect.mine_rooted())
    }

    pub(super) fn ice_frozen(&self, task: PlayerTask) -> bool {
        self.effects
            .get(&task.player.slot)
            .is_some_and(|effect| effect.identity == task.player && effect.round == task.round && effect.ice_frozen())
    }

    pub(crate) fn blocks_target_attack(&self, pawn: i32) -> bool {
        if self.devour.is_victim_pawn(pawn) {
            return true;
        }
        let candidate = self.effects.values().find(|effect| effect.identity.pawn_handle == pawn as u32);
        let Some(effect) = candidate.filter(|effect| effect.mine_rooted() || effect.attack_hold(s2sdk::GetGameTime())) else {
            return false;
        };
        let task = PlayerTask {
            player: effect.identity,
            round: effect.round,
        };
        LivePlayer::resolve(task.player.slot).is_some_and(|player| player.pawn_handle == pawn && self.combat_life_current(task, player))
    }

    pub(super) fn sync_stasis_render(&mut self) -> Result<(), Fault> {
        if self.controller.current_mode().is_none() {
            return Ok(());
        }
        let round = self.controller.generation();
        let now = s2sdk::GetGameTime();
        for effect in self.effects.values_mut() {
            if effect.round != round || effect.has_pending_loadout() {
                continue;
            }
            let Some(player) = Self::resolve_owned_live_player(effect.identity, &self.players, &self.controllers) else {
                continue;
            };
            if effect.set_stasis_tint(self.chrono.stasis.tints(
                PlayerTask {
                    player: effect.identity,
                    round,
                },
                player,
            )) {
                effect.update_translucent(now, round)?;
            }
        }
        Ok(())
    }

    pub(super) fn release_stasis_render_pawn(&mut self, pawn: i32) -> Result<(), Fault> {
        let release = self.chrono.release_stasis_pawn(pawn);
        let render = self.sync_stasis_render();
        release.and(render)
    }

    pub(super) fn release_chrono_render_pawn(&mut self, pawn: i32) -> Result<(), Fault> {
        let release = self.chrono.release_pawn(pawn);
        let render = self.sync_stasis_render();
        release.and(render)
    }

    pub(super) fn refresh_translucent(&mut self) {
        let generation = self.controller.generation();
        let mut failure = None;
        let owned = self
            .effects
            .values_mut()
            .filter(|effect| Self::resolve_owned_live_player(effect.identity, &self.players, &self.controllers).is_some());
        for effect in owned.chain(self.retired_effects.iter_mut()) {
            if let Err(error) = effect.release_unowned_translucent_renderables(generation) {
                failure = Some(error);
                break;
            }
        }
        if let Some(error) = failure {
            self.handle_fault(error);
            return;
        }
        if self.controller.current_mode().is_none() {
            if let Err(error) = self
                .ghost
                .clear()
                .and_then(|()| self.silhouette_glow.clear())
                .and_then(|()| self.identification.clear())
            {
                self.handle_fault(error);
            }
            return;
        }
        let now = s2sdk::GetGameTime();
        let mut ghost_targets = Vec::new();
        let mut breath_sources = Vec::new();
        let mut radar = Vec::new();
        let mut player_id_policy = Vec::new();
        for effect in self.effects.values_mut() {
            if effect.has_pending_loadout() || effect.round != generation {
                continue;
            }
            let Some(player) = Self::resolve_owned_live_player(effect.identity, &self.players, &self.controllers) else {
                continue;
            };
            effect.set_stasis_tint(self.chrono.stasis.tints(
                PlayerTask {
                    player: effect.identity,
                    round: generation,
                },
                player,
            ));
            if let Err(error) = effect.update_translucent(now, generation) {
                failure = Some(error);
                break;
            }
            if let Some(hide) = effect.state.visual.hud.hide_radar_override {
                radar.push((player, hide));
            }
            if let Some(hide) = effect.state.visual.hud.hide_player_identification {
                player_id_policy.push((player, hide));
            }
            if let Some(settings) = effect.active_ghost() {
                if effect.is_fully_invisible_ghost() && player.pawn_handle != -1 {
                    ghost_targets.push((player.slot, player.pawn_handle, settings.suppress_passive_sounds));
                }
                breath_sources.push(crate::effects::GhostBreathSource {
                    identity: effect.identity,
                    round: generation,
                    player,
                    settings,
                });
            }
        }
        if let Some(error) = failure {
            self.handle_fault(error);
            return;
        }
        let swallowed = self.devour.swallowed_ghost_targets();
        for &(slot, pawn) in &swallowed {
            if !ghost_targets.iter().any(|&(s, _, _)| s == slot) {
                ghost_targets.push((slot, pawn, true));
            }
        }
        if let Err(error) = self.ghost.publish_targets(&ghost_targets) {
            self.handle_fault(error);
            return;
        }
        if let Err(error) = self.ghost.sync_radar(&breath_sources, &swallowed) {
            self.handle_fault(error);
            return;
        }
        if let Err(error) = self.ghost.sync_breaths(&breath_sources, now) {
            self.handle_fault(error);
            return;
        }
        let mut identified = breath_sources.iter().map(|source| source.player).collect::<Vec<_>>();
        for &(slot, _) in &swallowed {
            if let Some(player) = LivePlayer::resolve(slot)
                && !identified.iter().any(|existing| existing.slot == player.slot)
            {
                identified.push(player);
            }
        }
        if let Err(error) = self
            .identification
            .sync_opponents(&identified, &player_id_policy)
            .and_then(|()| self.identification.sync_radar(&radar))
        {
            self.handle_fault(error);
            return;
        }
        if let Err(error) = self.sync_silhouette_glow(generation) {
            self.handle_fault(error);
        }
    }

    pub(super) fn sync_silhouette_glow(&mut self, generation: RoundGeneration) -> Result<(), Fault> {
        let any_glow_active = self
            .effects
            .values()
            .any(|effect| !effect.has_pending_loadout() && effect.round == generation && effect.active_silhouette_glow().is_some());
        if !any_glow_active {
            return self.silhouette_glow.clear();
        }
        let mut targets = Vec::new();
        let mut target_by_slot = HashMap::new();
        let mut pawn_to_slot = HashMap::new();
        for effect in self.effects.values() {
            if effect.has_pending_loadout() || effect.round != generation {
                continue;
            }
            let Some(player) = Self::resolve_owned_live_player(effect.identity, &self.players, &self.controllers) else {
                continue;
            };
            let follow_handle = effect.disguise_proxy_handle().unwrap_or(player.pawn_handle);
            let scale = s2sdk::GetEntityModelScale(follow_handle);
            let index = targets.len();
            targets.push(crate::effects::SilhouetteTargetSnapshot {
                slot: player.slot,
                identity: effect.identity,
                team: s2sdk::GetClientTeam(player.slot) as i32,
                follow_handle,
                model: s2sdk::GetEntityModel(follow_handle).to_string(),
                scale: if scale.is_finite() && scale > 0.0 { scale } else { 1.0 },
                origin: s2sdk::GetEntityAbsOrigin(follow_handle),
                is_fully_invisible_ghost: effect.is_fully_invisible_ghost(),
                is_devoured: self.devour.is_victim_slot(player.slot),
            });
            target_by_slot.insert(player.slot, index);
            pawn_to_slot.insert(player.pawn_handle, player.slot);
        }
        let ffa = crate::identification::teammates_are_enemies().map_err(|error| Fault::mechanism(Mechanism::SilhouetteGlow, error.to_string()))?;
        let viewers: Vec<_> = (0..s2sdk::GetMaxClients())
            .filter(|&slot| s2sdk::IsClientInGame(slot))
            .map(|slot| {
                if let Some(&idx) = target_by_slot.get(&slot) {
                    let target = &targets[idx];
                    let settings = self.effects.get(&slot).and_then(Effect::active_silhouette_glow);
                    crate::effects::SilhouetteViewerSnapshot {
                        slot,
                        alive: true,
                        team: target.team,
                        origin: target.origin,
                        settings,
                        spectated_slot: None,
                        spectated_team: None,
                        spectated_origin: None,
                        spectated_settings: None,
                    }
                } else {
                    let spec_slot = crate::effects::silhouette_glow_spectated_target_pawn(slot).and_then(|pawn| pawn_to_slot.get(&pawn).copied());
                    let (spectated_team, spectated_origin, spectated_settings) = match spec_slot.and_then(|s| target_by_slot.get(&s)) {
                        Some(&idx) => {
                            let target = &targets[idx];
                            let settings = self.effects.get(&target.slot).and_then(Effect::active_silhouette_glow);
                            (Some(target.team), Some(target.origin), settings)
                        }
                        None => (None, None, None),
                    };
                    crate::effects::SilhouetteViewerSnapshot {
                        slot,
                        alive: false,
                        team: s2sdk::GetClientTeam(slot) as i32,
                        origin: plugify::Vec3::default(),
                        settings: None,
                        spectated_slot: spec_slot,
                        spectated_team,
                        spectated_origin,
                        spectated_settings,
                    }
                }
            })
            .collect();
        self.silhouette_glow.sync(&targets, &viewers, ffa)
    }

    pub(super) fn sync_reload_policy(&mut self) {
        let reload_policy = if self.classic_enabled() && active_combat_phase(self.controller.phase()) {
            self.controller
                .current_mode()
                .map_or(reload_sync::Policy::OFF, |mode| reload_sync::Policy {
                    synchronize: mode.world.reload_sync,
                    allow_full_magazine: mode.allow_full_magazine_reload(),
                })
        } else {
            reload_sync::Policy::OFF
        };
        if let Err(fault) = self.reload_sync.apply(reload_policy) {
            self.handle_fault(fault);
        }
    }

    pub(super) fn refresh_classic(&mut self, slots: Option<&[i32]>) {
        if !self.classic_round() || !active_combat_phase(self.controller.phase()) {
            return;
        }
        let now = s2sdk::GetGameTime();
        let mut failure = None;
        let mut warnings = Vec::new();
        let owned_effects = self
            .effects
            .values()
            .filter_map(|effect| {
                let task = PlayerTask {
                    player: effect.identity,
                    round: effect.round,
                };
                self.owned_live_task_player(task).map(|player| (task, player))
            })
            .collect::<Vec<_>>();
        for &(task, player) in &owned_effects {
            if self.effects[&player.slot].overlay_recovery_pending()
                && let Err(error) = self.retry_player_overlay(task)
            {
                warnings.push(error);
            }
        }
        for (_, player) in owned_effects {
            let effect = self.effects.get_mut(&player.slot).expect("verified effect");
            if effect.has_pending_loadout() || slots.is_some_and(|slots| !slots.contains(&player.slot)) {
                continue;
            }
            if let Err(error) = effect.update_classic(player, now, self.suicides.active(player) || self.chrono.stasis.owns_speed(player)) {
                if matches!(error.scope, Scope::Operation(_)) {
                    warnings.push(error);
                } else {
                    failure = Some(error);
                    break;
                }
            }
        }
        for warning in warnings {
            self.record_fault(warning);
        }
        if let Some(error) = failure {
            self.handle_fault(error);
        }
    }

    pub(super) fn refresh_view(&mut self) {
        if !self.classic_round() {
            return;
        }
        let mode = self.controller.current_mode();
        let generation = self.controller.generation();
        let now = s2sdk::GetGameTime();
        let mut failure = None;
        let mut operation_faults = Vec::new();
        for effect in self.effects.values_mut() {
            if effect.has_pending_loadout() || Self::resolve_owned_live_player(effect.identity, &self.players, &self.controllers).is_none() {
                continue;
            }
            if let Err(error) = effect.release_inactive_weapon_gates(generation, now)
                && error.scope != Scope::Cancelled
            {
                if matches!(error.scope, Scope::Operation(_)) {
                    operation_faults.push(error);
                } else {
                    failure = Some(error);
                    break;
                }
            }
        }
        if let Some(error) = failure {
            self.handle_fault(error);
            return;
        }
        if mode.is_none() {
            return;
        }
        let mut fan_presses = Vec::new();
        for effect in self.effects.values_mut() {
            if effect.has_pending_loadout() {
                continue;
            }
            let Some(player) = Self::resolve_owned_live_player(effect.identity, &self.players, &self.controllers) else {
                continue;
            };
            let slot = player.slot;
            let update = (|| {
                if effect.state.loadout.fast_switch && effect.round == generation {
                    effect.update_fast_switch(player, |weapon| {
                        let [wood_primary, wood_secondary] = self.wood_build.deadlines(slot, weapon);
                        let [charge_primary, charge_secondary] = self.weapon_charge.deadlines(slot, weapon);
                        [charge_primary.or(wood_primary), charge_secondary.or(wood_secondary)]
                    })?;
                }
                effect.update_view(now, generation)
            })();
            match update {
                Ok(Some(weapon)) => fan_presses.push((
                    PlayerTask {
                        player: effect.identity,
                        round: generation,
                    },
                    player,
                    weapon,
                )),
                Ok(None) => {}
                Err(error) if error.scope == Scope::Cancelled => {}
                Err(error) if matches!(error.scope, Scope::Operation(_)) => operation_faults.push(error),
                Err(error) => {
                    failure = Some(error);
                    break;
                }
            }
            if effect.presentation_needs_update(now) {
                self.engine_actions.push(EngineAction::Presentation(
                    PlayerTask {
                        player: effect.identity,
                        round: generation,
                    },
                    player,
                ));
            }
        }
        if let Some(error) = failure {
            self.handle_fault(error);
        }
        for error in operation_faults {
            self.handle_fault(error);
        }
        if active_combat_phase(self.controller.phase()) {
            for (task, player, weapon) in fan_presses {
                let Some(settings) = self.player_state(player).and_then(|state| state.mechanisms.knife_fan) else {
                    continue;
                };
                match knife_fan::launches(player, weapon, settings, self.diagnostics()) {
                    Ok(launches) => self.engine_actions.extend(
                        self.projectiles
                            .queue_fan(task, player, launches, settings.knife)
                            .into_iter()
                            .map(EngineAction::Projectile),
                    ),
                    Err(error) => self.handle_fault(error),
                }
            }
        }
    }

    pub(super) fn refresh_periodic_movement(&mut self) {
        if !self.classic_round() || !active_combat_phase(self.controller.phase()) {
            return;
        }
        let generation = self.controller.generation();
        let scale = self
            .periodic_movement
            .as_mut()
            .filter(|(round, _)| *round == generation)
            .and_then(|(_, movement)| {
                movement.update(s2sdk::GetGameTime(), &mut self.rng);
                movement.current()
            });
        let Some(scale) = scale else { return };
        let mut failure = None;
        let mut warnings = Vec::new();
        for effect in self.effects.values_mut() {
            if effect.has_pending_loadout() || effect.round != generation {
                continue;
            }
            if Self::resolve_owned_live_player(effect.identity, &self.players, &self.controllers).is_none() {
                continue;
            }
            if let Err(error) = effect.update_periodic_movement(scale) {
                match error.scope {
                    Scope::Operation(_) => warnings.push(error),
                    Scope::Cancelled => {}
                    _ => {
                        failure = Some(error);
                        break;
                    }
                }
            }
        }
        for warning in warnings {
            self.record_fault(warning);
        }
        if let Some(error) = failure {
            self.handle_fault(error);
        }
    }

    pub(super) fn announce_movement_controls(&self) {
        if self.demands("grapple") {
            self.broadcast("movement.grapple_help", &[]);
        }
        if self.demands("wall_hang") {
            self.broadcast("movement.wall_hang_help", &[]);
        }
    }

    pub(super) fn wall_hang_active(&self) -> bool {
        active_combat_phase(self.controller.phase()) && self.faults.capabilities().wall_hang && self.demands("wall_hang")
    }

    pub(super) fn refresh_movement(&mut self) {
        let enabled = self.wall_hang_active();
        let movement_requested = enabled || self.grapple_mode_active();
        let generation = self.controller.generation();
        let mut warnings = Vec::new();
        let mut failure = None;
        for effect in self.effects.values_mut() {
            if effect.has_pending_loadout() {
                continue;
            }
            let Some(player) = Self::resolve_owned_live_player(effect.identity, &self.players, &self.controllers) else {
                continue;
            };
            let slot = player.slot;
            let result = if self.suicides.active(player) && (movement_requested || effect.temporary_movement_owner().is_some()) {
                effect.interrupt_temporary_movement()
            } else {
                effect.update_wall_hang(enabled)
            };
            if let Err(error) = result
                && error.scope != Scope::Cancelled
            {
                let error = error.context(format!("wall hang slot={slot} round={generation:?}"));
                if matches!(error.scope, Scope::Operation(_)) {
                    warnings.push(error);
                } else {
                    failure = Some(error);
                    break;
                }
            }
        }
        for warning in warnings {
            self.record_fault(warning);
        }
        if let Some(error) = failure {
            self.handle_fault(error);
        }
    }

    pub(super) fn refresh_wall_hang_capability(&mut self) {
        if self.faults.capabilities().wall_hang || self.faults.recovery == Recovery::Stopped {
            return;
        }
        let mut reasons = Vec::new();
        if !wall_hang_capability(&mut reasons) || !self.faults.enable_wall_hang() {
            return;
        }
        self.capability_reasons.retain(|reason| !reason.starts_with("wall_hang:"));
        self.publish_capabilities();
        logging::event(
            LogLevel::Info,
            "capabilities",
            "event=capability_ready capability=wall_hang Wall hang is available after initializing the map movement receiver",
        );
    }

    pub(crate) fn interrupt_movement_for_impulse(&mut self, player: LivePlayer) -> Result<(), Fault> {
        if let Some(identity) = self
            .players
            .identity(player.slot)
            .filter(|identity| identity.pawn_handle == player.pawn_handle as u32)
        {
            self.cancel_grapple(identity, grapple::StopReason::Impulse);
        }
        let movement_requested = self.wall_hang_active() || self.grapple_mode_active();
        let Some(effect) = self.effects.get_mut(&player.slot).filter(|effect| {
            !effect.has_pending_loadout()
                && effect.identity.pawn_handle == player.pawn_handle as u32
                && Some(effect.identity) == self.players.identity(player.slot)
                && self.controllers.get(&player.slot) == Some(&player.controller_handle)
                && effect.round == self.controller.generation()
        }) else {
            return Ok(());
        };
        if effect.temporary_movement_owner().is_none() && !movement_requested {
            return Ok(());
        }
        effect.interrupt_temporary_movement()
    }

    pub(super) fn send_welcomes(&mut self) {
        if !self.classic_enabled() {
            self.welcomes.clear();
            return;
        }
        let now = s2sdk::GetGameTime();
        for (identity, due) in std::mem::take(&mut self.welcomes) {
            if !self.players.validates_connection(identity)
                || !s2sdk::IsClientInGame(identity.slot)
                || self.controllers.get(&identity.slot) != Some(&s2sdk::PlayerSlotToEntHandle(identity.slot))
            {
                continue;
            }
            if now < due {
                self.welcomes.push((identity, due));
                continue;
            }
            if !s2sdk::IsFakeClient(identity.slot) {
                self.say(identity.slot, "welcome", &[("version", funrounds_core::VERSION)]);
            }
        }
    }

    pub(super) fn c4_defuse_wanted(&self) -> bool {
        self.controller.enabled() && self.faults.capabilities().c4_defuse_access
    }

    pub(super) fn restore_c4_defuse(&mut self) {
        if let Err(fault) = self.c4_access.defuse(false) {
            self.record_fault(fault);
        }
    }

    pub(super) fn sync_c4_access(&mut self) {
        if self.c4_defuse_wanted()
            && let Err(fault) = self.c4_access.defuse(true)
        {
            self.handle_fault(fault);
        }
        let block = self.classic_enabled()
            && self.faults.capabilities().block_c4_plant
            && self.controller.current_mode().is_some_and(|mode| mode.world.block_c4_plant);
        if let Err(fault) = self.c4_access.plant(block) {
            self.handle_fault(fault);
        }
    }

    pub(super) fn update_football(&mut self, now: f64) -> Option<EngineAction> {
        let round = self.controller.generation();
        if self.classic_enabled()
            && self.controller.phase() == Phase::Running
            && let Some(settings) = self.controller.current_mode().and_then(|mode| mode.world.football.as_ref())
        {
            match self
                .football
                .update(round, settings, self.controller.map_name(), now, &self.players, &mut self.rng)
            {
                Ok(Some(football::Event::Action(action))) => return Some(EngineAction::Football(action)),
                Ok(Some(football::Event::Goal(team))) => {
                    let reason = if team == 2 {
                        s2sdk::CSRoundEndReason::TerroristWin
                    } else {
                        s2sdk::CSRoundEndReason::CTWin
                    };
                    return Some(EngineAction::FootballGoal(round, reason));
                }
                Ok(None) => return None,
                Err(error) => self.handle_fault(Fault::mechanism(Mechanism::Football, error)),
            }
        }
        self.take_football_cleanup().map(EngineAction::Football)
    }

    pub(super) fn sync_player_ground_support(&mut self, tick: i32) {
        let active = tick >= 0
            && self.classic_enabled()
            && active_combat_phase(self.controller.phase())
            && self.controller.current_mode().is_some_and(|mode| mode.world.player_ground_as_world);
        if let Err(error) = self.player_ground_support.apply_player_ground_support(active) {
            self.handle_fault(error);
        }
    }

    #[cfg(test)]
    pub fn update(&mut self) -> Vec<EngineAction> {
        self.update_with_spawned_entities(Vec::new())
    }

    pub(crate) fn update_with_spawned_entities(&mut self, spawned_entities: Vec<proximity::SpawnObservation>) -> Vec<EngineAction> {
        self.update_healthshot();
        if let Some(feedback) = self.preferences.as_mut().map(crate::preferences::Preferences::check_worker) {
            use crate::preferences::{WorkerFeedback, authenticated_id};
            for event in feedback {
                match event {
                    WorkerFeedback::Cycle { slot, id, result } => {
                        if authenticated_id(slot) == Some(id) && self.controllers.get(&slot) == Some(&s2sdk::PlayerSlotToEntHandle(slot)) {
                            crate::i18n::send_chat(slot, &self.knock_feedback(slot, result));
                        }
                    }
                    WorkerFeedback::Failure { id: Some(id), error } => {
                        if let Some(slot) = (0..s2sdk::GetMaxClients()).find(|slot| authenticated_id(*slot) == Some(id)) {
                            self.record_fault(Fault::operation_for_slot(
                                "preferences.save",
                                slot,
                                format!("Latest choice retained for retry: {error}"),
                            ));
                            self.say(slot, "preference.save_failed", &[("error", &error)]);
                        } else {
                            self.record_fault(Fault::operation("preferences.save", format!("Latest choice retained for retry: {error}")));
                        }
                    }
                    WorkerFeedback::Failure { id: None, error } => {
                        self.record_fault(Fault::operation("preferences.load", error));
                    }
                }
            }
        }
        let tick = self.observe_tick(None, None);
        if !self.effects.is_empty() {
            // A deadline belongs to the effect that acquired the hold, not to mode capability demand.
            let now = s2sdk::GetGameTime();
            let faults: Vec<_> = self
                .effects
                .values_mut()
                .filter_map(|effect| effect.expire_recipe_holds(now).err())
                .collect();
            for fault in faults {
                self.handle_fault(fault);
            }
        }
        self.restore_death_ragdoll_gates();
        self.night_vision.update();
        if tick >= 0 {
            self.sync_c4_access();
        }
        let reverse = (tick >= 0 && self.classic_enabled() && active_combat_phase(self.controller.phase()))
            .then(|| self.controller.current_mode().and_then(|mode| mode.world.ground_reverse))
            .flatten();
        if let Err(error) = self.ground_reverse.apply(reverse) {
            self.handle_fault(error);
        }
        self.sync_player_ground_support(tick);
        self.apply_pending_takeovers(tick);
        let air_strafe = tick >= 0 && self.air_strafe_active();
        if let Err(error) = self.air_strafe.apply(air_strafe) {
            self.handle_fault(error);
        }
        let pose_motion = tick >= 0 && (self.chicken_motion_active() || self.effects.values().any(|effect| effect.blocks_move_input));
        if let Err(error) = self.pose_motion.apply_pose(pose_motion) {
            self.handle_fault(error);
        }
        let player_bunnyhop = tick >= 0 && self.player_bunnyhop_active();
        if let Err(error) = self.player_bunnyhop.apply_player_bunnyhop(player_bunnyhop) {
            self.handle_fault(error);
        }
        self.release_chicken_use_buttons();
        self.combat.expire_combat_receipts(tick, &self.players);
        self.ordinary_chickens
            .expire_chicken_blast_kills(tick, self.controller.generation(), &self.players);
        self.recover_incomplete_effects();
        if self.effects_ready {
            self.retry_retired_effects();
        }
        if !self.ammo_settlement_active() {
            self.retry_ammo_restores();
        }
        let warmup = game::warmup();
        self.sync_warmup(warmup, tick, None);
        if let Err(fault) = self.sync_recoil_impulse() {
            self.handle_fault(fault);
        }
        if let Err(fault) = self.sync_team_flash() {
            self.handle_fault(fault);
        }
        self.arm_death_explosives();
        let world_scale = self
            .controller
            .current_mode()
            .map_or_else(v2::WorldScaleV2::default, |mode| mode.world.world_scale.clone());
        let now = s2sdk::GetGameTime();
        self.public_properties.configure_world_scale(&world_scale);
        self.public_properties
            .expire_body_scales(now, &self.players, self.controller.generation(), self.classic_round());
        self.public_properties
            .update(self.controller.enabled(), &self.players, self.controller.generation(), &mut self.rng);
        if self.warmup_active && self.controller.phase() == Phase::Warmup && !self.warmup_activation_pending && self.effects_ready && tick >= 0 {
            self.reconcile_warmup_players(tick);
        }
        self.update_proximity_with_spawned_entities(tick, &spawned_entities);
        self.update_teamkills();
        self.settle_shooting(tick);
        self.retry_takeover_overlays(now);
        self.update_personal_round(now);
        self.expire_rule_buffs(now);
        self.update_composed(f64::from(now), tick);
        self.update_afterburns(f64::from(now));
        self.update_grenade_rain(f64::from(now));
        self.sync_reload_policy();
        let states = self.hud_running();
        let hud = self.hud.due(now, states).then(|| EngineAction::Hud(self.controller.generation()));
        let mut actions = self
            .take_afterburn_cleanup()
            .into_iter()
            .map(|handle| EngineAction::Afterburn(afterburn::Action::Remove(handle)))
            .collect::<Vec<_>>();
        self.suicides.feedback.expire(now);
        actions.extend(
            self.take_suicide_feedback_cleanup()
                .into_iter()
                .map(|handle| EngineAction::Suicide(suicide::Action::RemoveFeedback(handle))),
        );
        self.leave_chicken.expire(now);
        actions.extend(
            self.take_chicken_cleanup()
                .into_iter()
                .map(|handle| EngineAction::Chicken(chickens::Action::Remove(handle))),
        );
        actions.extend(std::mem::take(&mut self.engine_actions));
        actions.extend(self.poll_chickens());
        self.collect_knife_parry(now, tick, &mut actions);
        self.queue_chicken_population();
        actions.extend(std::mem::take(&mut self.engine_actions));
        actions.extend(self.take_rollbacks());
        actions.extend(self.apply_pending(tick));
        actions.extend(self.pending_loadout_settlement_actions(tick));
        self.queue_c4_assignment();
        actions.extend(std::mem::take(&mut self.engine_actions));
        actions.extend(self.update_suicides(tick));
        if let Err(fault) = self.update_boss_evolution(now) {
            self.handle_fault(fault);
        }
        if let Err(fault) = self.update_boss_battle(now) {
            self.handle_fault(fault);
        }
        self.refresh_translucent();
        self.refresh_combat();
        self.refresh_periodic_movement();
        self.refresh_classic(None);
        self.refresh_view();
        if self.wood_active() {
            actions.push(EngineAction::WoodBuild(self.controller.generation(), now));
        } else if !self.wood_build.is_clean() {
            self.wood_build.clear();
        }
        actions.extend(self.update_potato_mines(tick, now));
        actions.extend(self.update_launcher(now, tick));
        self.refresh_movement();
        self.observe_grapple_buttons(tick);
        actions.extend(std::mem::take(&mut self.engine_actions));
        self.update_money_income();
        self.send_welcomes();
        let bomb_settings = self.controller.current_mode().and_then(|mode| mode.world.bomb.as_ref());
        let bounce_available = self.controller.enabled() && self.faults.capabilities().bomb_bounce;
        let bomb_update = self.bombs.update(
            bomb_settings,
            bounce_available,
            self.controller.generation(),
            &self.players,
            &mut self.rng,
        );
        self.report_applied_plant_time();
        for handle in bomb_update.retired.into_iter().chain(bomb_update.replaced_defuses) {
            crate::quick_defuse_hud::close_bomb(handle);
        }
        self.restore_completed_native_bomb_scales();
        while let Some(handle) = self.bombs.take_native_model_scale_candidate() {
            if self.controller.enabled() && self.bombs.is_live_planted(handle) {
                self.public_properties.scale_model(
                    handle,
                    public_properties::ScaleKind::PlantedC4,
                    world_scale.planted_c4.as_ref(),
                    &mut self.rng,
                );
            }
        }
        for fault in bomb_update.faults {
            self.handle_fault(fault);
        }
        self.update_quick_defuse(now);
        actions.extend(hud);
        actions.extend(self.take_equipment_cleanup().into_iter().map(EngineAction::Equipment));
        actions.extend(std::mem::take(&mut self.impacts).into_iter().map(EngineAction::ProjectileImpact));
        actions.extend(self.bombs.take_actions().into_iter().map(EngineAction::Bomb));
        self.combat.collect_reflections(tick, &mut actions);
        self.update_chicken_digestion(f64::from(now));
        let fires = self.take_fire_recipes(tick);
        self.finish_bullet_damage_rules(tick, &fires);
        self.combat.collect_delayed_damage(now, &mut actions);
        if active_combat_phase(self.controller.phase()) {
            if self.demands("dodgeball") {
                let touches = self.projectiles.discover_decoys(now, self.controller.generation(), &self.players);
                for handle in touches {
                    if let Err(error) = self.projectiles.register_dodgeball_touch(handle) {
                        self.handle_fault(Fault::mechanism(Mechanism::Dodgeball, error));
                        break;
                    }
                }
            }
            if self.throwing_knives_active() {
                actions.extend(
                    self.projectiles
                        .take_due_knives(tick, self.controller.generation(), &self.players)
                        .into_iter()
                        .map(EngineAction::Projectile),
                );
            }
            self.projectiles.sweep(now, self.controller.generation(), &self.players);
            self.projectiles.update_trails();
        }
        actions.extend(self.take_projectile_cleanup().into_iter().map(EngineAction::Projectile));
        if let Some(result) = self.team_match.as_mut().and_then(|game| game.finish(now)) {
            let reason = match result.winner {
                Some(2) => s2sdk::CSRoundEndReason::TerroristWin,
                Some(3) => s2sdk::CSRoundEndReason::CTWin,
                _ => s2sdk::CSRoundEndReason::Draw,
            };
            let t = result.scores[0].to_string();
            let ct = result.scores[1].to_string();
            self.broadcast("team.finished", &[("t", &t), ("ct", &ct)]);
            self.respawning.clear_respawns();
            actions.push(EngineAction::EndRound(self.controller.generation(), reason));
        }
        actions.extend(self.update_football(f64::from(now)));
        if let Err(fault) = self.update_chrono(now) {
            self.handle_fault(fault);
        }
        if let Err(fault) = self.update_stasis(now, &mut actions) {
            self.handle_fault(fault);
        }
        self.update_devour(now, &mut actions);
        if let Err(fault) = self.sync_stasis_render() {
            self.handle_fault(fault);
        }
        if let Err(fault) = self.update_weapon_charge(now, tick) {
            self.handle_fault(fault);
        }
        self.weapon_charge.collect_feedback_actions(&mut actions);
        if let Err(fault) = self.update_assist() {
            self.handle_fault(fault);
        }
        for fire in fires {
            if !fire.actor.current(self) {
                continue;
            }
            self.queue_rule_event(
                fire.actor.player,
                None,
                v2::RuleEvent::Fire,
                rules::RuleReceipts {
                    fire: Some(fire),
                    ..Default::default()
                },
            );
        }
        self.record_rewind_history(now, tick);
        self.update_rule_observers(now);
        self.collect_respawn_actions(now, &mut actions);
        actions
    }

    pub fn take_weapon_charge_feedback_cleanup(&mut self) -> Vec<i32> {
        self.weapon_charge.take_feedback_cleanup()
    }

    pub(super) fn update_money_income(&mut self) {
        if !active_combat_phase(self.controller.phase()) || !self.demands("money") {
            self.money_income.clear();
            return;
        }
        let now = s2sdk::GetGameTime();
        if !now.is_finite() {
            self.handle_fault(Fault::mechanism(Mechanism::Money, "game time is not finite during money income"));
            return;
        }
        let mut due = Vec::new();
        let mut next = HashMap::new();
        for player in (0..s2sdk::GetMaxClients())
            .filter_map(LivePlayer::resolve)
            .filter(|player| player.pawn_controller().is_some())
        {
            let Some(task) = self.combat_task(player) else { continue };
            let Some(income) = self.player_state(player).and_then(|state| state.mechanisms.money_income) else {
                continue;
            };
            let mut deadline = self
                .money_income
                .get(&player.slot)
                .filter(|(owner, settings, _)| *owner == task && *settings == income)
                .map_or(now + income.interval_seconds, |(_, _, deadline)| *deadline);
            if now >= deadline {
                let Some(next_due) = funrounds_core::next_money_income_due(income.interval_seconds, deadline, now) else {
                    self.handle_fault(Fault::mechanism(Mechanism::Money, "money income schedule could not advance"));
                    return;
                };
                deadline = next_due;
                due.push((player, income.amount));
            }
            next.insert(player.slot, (task, income, deadline));
        }
        self.money_income = next;
        if due.is_empty() {
            return;
        }
        let limit = match crate::cash::reward_limit() {
            Ok(limit) => limit,
            Err(error) => {
                self.handle_fault(error);
                return;
            }
        };
        for (player, amount) in due {
            if let Err(error) = crate::cash::grant_income(player, amount, limit) {
                self.record_fault(error);
            }
        }
    }

    pub(super) fn apply_money_floor(&mut self, floor: u32) -> Result<(), Fault> {
        let mut slots = (0..s2sdk::GetMaxClients())
            .filter(|&slot| s2sdk::IsClientInGame(slot) && matches!(s2sdk::GetClientTeam(slot) as i32, 2 | 3))
            .peekable();
        if slots.peek().is_none() {
            return Ok(());
        }
        let limit = crate::cash::reward_limit()?;
        for slot in slots {
            if let Err(error) = crate::cash::raise_to_floor(slot, floor, limit) {
                self.record_fault(error);
            }
        }
        Ok(())
    }

    pub(super) fn start_periodic_movement(&mut self) {
        self.periodic_movement = None;
        let Some((speed, gravity)) = self
            .controller
            .current_mode()
            .map(|mode| (mode.world.periodic_speed.clone(), mode.world.periodic_gravity.clone()))
        else {
            return;
        };
        if speed.is_none() && gravity.is_none() {
            return;
        }
        match PeriodicMovement::start(s2sdk::GetGameTime(), speed, gravity) {
            Ok(movement) => self.periodic_movement = Some((self.controller.generation(), movement)),
            Err(error) => self.handle_fault(Fault::mechanism(Mechanism::PeriodicMovement, error)),
        }
    }

    pub(super) fn observe_tick(&mut self, event: Option<&str>, spawn_slot: Option<i32>) -> i32 {
        let tick = s2sdk::GetGameTickCount();
        let previous = self.last_tick;
        if observe_lifecycle_tick(&mut self.last_tick, tick, event) {
            self.close_quick_defuse();
            crate::menu::queue_close_all();
            crate::round_banner_hud::close_all();
            self.finish_round_log("map_changed");
            self.round_log.last_start = None;
            logging::event(
                LogLevel::Info,
                "lifecycle",
                &format!("game lifecycle tick moved backwards previous={previous:?} current={tick}; discarding map state"),
            );
            // The new map may reuse old handles; old pawn properties no longer belong to us.
            self.third_person_map_detach_pending = true;
            if let Err(error) = self.retry_third_person_map_detach() {
                // Old-map native targets may still point at entities that will be reused.
                self.record_fault(Fault::global(error));
            }
            discard_map_effects(&mut self.effects, &mut self.retired_effects);
            self.death_presentation.discard_map();
            self.public_properties.discard_map_state();
            self.ordinary_chickens.discard_map_state();
            if let Err(fault) = self.bombs.discard_map_state() {
                self.record_fault(fault);
            }
            self.restore_c4_defuse();
            self.football.discard_map();
            self.chrono.discard_map();
            self.devour.discard_map_state();
            self.rewind.clear();
            self.recipe_hurt.clear();
            self.rules.clear();
            self.leave_chicken = leave_chicken::State::default();
            self.assist.discard_map();
            self.weapon_charge.discard_map();
            self.projectiles.discard_map_state();
            self.clear_regions_round();
            self.regions.reset_trampoline_layout();
            self.wood_build = Default::default();
            self.afterburns.discard_map_state();
            self.composed = composed::State::default();
            self.night_vision.discard_map_state();
            self.ghost.discard_map_state();
            self.silhouette_glow.discard_map_state();
            self.identification.discard_map_state();
            self.suicides.discard_map_state();

            self.equipment_lifecycle.discard_map_state();
            self.proximity = proximity::State::default();
            self.impacts.clear();
            self.pending_takeovers.clear();
            self.players.clear();
            self.controllers.clear();
            self.discard_grapple_map_state();
            self.welcomes.clear();
            self.preferences.as_mut().expect("preferences active").clear_sessions();
            self.last_name = None;
            self.restore_team_names();
            self.cleanup_effects(false);
            self.round_transition_waiting = false;
            self.controller.reset();
            self.round = None;
            self.prestarted_round = None;
            self.warmup_active = false;
            self.warmup_activation_pending = false;
            self.warmup_round_faulted = false;
        }
        self.sync_warmup(game::warmup(), tick, spawn_slot);
        tick
    }

    pub(super) fn sync_warmup(&mut self, state: Option<bool>, tick: i32, spawn_slot: Option<i32>) {
        if state != Some(true) {
            if state == Some(false) {
                self.warmup_round_faulted = false;
            }
            if self.warmup_active {
                self.warmup_active = false;
                self.warmup_activation_pending = false;
                if self.controller.phase() == Phase::Warmup {
                    self.cleanup_effects(false);
                    self.restore_team_names();
                    self.controller.stop_warmup();
                    self.round = None;
                    self.prestarted_round = None;
                    self.finish_recovery();
                }
            } else if state.is_none() && self.controller.phase() != Phase::Idle && self.controller.phase() != Phase::Warmup {
                self.cleanup_effects(false);
                self.restore_team_names();
                self.controller.clear_active_round();
                self.round = None;
                self.prestarted_round = None;
                self.finish_recovery();
            }
            return;
        }

        if self.warmup_round_faulted {
            return;
        }

        if self.controller.phase() == Phase::Idle && self.controller.enabled() && self.effects_ready && tick >= 0 {
            let missing = self
                .controller
                .config()
                .and_then(|config| {
                    let warmup = config.warmup.as_ref().filter(|warmup| warmup.enabled)?;
                    Some(v2::missing_capabilities_for_mode(Capabilities::default(), &warmup.mode, config, false))
                })
                .unwrap_or_default();
            if missing.contains(&"wall_hang") {
                self.refresh_wall_hang_capability();
            }
            if missing.contains(&"grapple") {
                self.refresh_grapple_capability();
            }
            if missing.contains(&"weapon_charge") {
                self.refresh_weapon_charge_capability();
            }
            if missing.contains(&"view_magnet") || missing.contains(&"los_auto_discharge") || missing.contains(&"smoke_line_of_sight") {
                self.refresh_assist_capabilities();
            }
        }

        if !self.warmup_active {
            self.warmup_active = true;
            self.warmup_activation_pending = true;
        } else if warmup_reactivation_needed(
            state,
            self.warmup_active,
            self.controller.phase(),
            self.warmup_activation_pending,
            self.warmup_activation_available(),
        ) {
            logging::event(
                LogLevel::Debug,
                "round",
                "event=warmup_reactivated Reactivating after a gameplay state reset",
            );
            self.warmup_activation_pending = true;
        }
        if self.controller.phase() == Phase::Warmup {
            if self.warmup_activation_pending && self.effects_ready && tick >= 0 {
                self.activate_warmup(tick, spawn_slot);
                self.warmup_activation_pending = false;
            }
            return;
        }
        if !self.warmup_activation_pending {
            return;
        }

        if self.controller.phase() != Phase::Idle || self.round.is_some() || self.prestarted_round.is_some() {
            self.cleanup_effects(false);
            self.restore_team_names();
            self.controller.clear_active_round();
            self.round = None;
            self.prestarted_round = None;
            self.finish_recovery();
        }
        if !self.effects_ready || tick < 0 {
            return;
        }
        if !self.controller.start_warmup() {
            self.warmup_activation_pending = false;
            return;
        }
        if self.effects_ready && tick >= 0 {
            self.activate_warmup(tick, spawn_slot);
            self.warmup_activation_pending = false;
        }
    }

    pub(super) fn activate_warmup(&mut self, tick: i32, skip_spawn: Option<i32>) {
        let Some(mode) = self.controller.current_mode().cloned() else { return };
        self.refresh_round_demands();
        self.shared_weapon_draws.clear();
        self.player_weapon_draws.clear();
        if let Err(error) = self.parameters.apply(&mode, self.round_parameter_demands()) {
            self.handle_fault(error);
            return;
        }
        if let Err(fault) = self.sync_team_flash() {
            self.handle_fault(fault);
            return;
        }
        if let Err(fault) = self.sync_weapon_charge_hook() {
            self.handle_fault(fault);
            return;
        }
        if let Err(fault) = self.sync_assist_hook() {
            self.handle_fault(fault);
            return;
        }
        self.respawning.start_wave();
        if self.demands("dodgeball") {
            self.projectiles.baseline_decoys();
        }
        if let Some(floor) = mode.world.round_money_floor
            && let Err(error) = self.apply_money_floor(floor)
        {
            self.handle_fault(error);
            return;
        }

        self.start_periodic_movement();
        for slot in 0..s2sdk::GetMaxClients() {
            if !s2sdk::IsClientInGame(slot) || !matches!(s2sdk::GetClientTeam(slot) as i32, 2 | 3) {
                continue;
            }
            if LivePlayer::resolve(slot).is_some() {
                if Some(slot) != skip_spawn {
                    self.spawn(slot, tick, true);
                }
            } else if let Some(respawn) = self.respawn_settings(slot) {
                self.queue_respawn(slot, respawn);
            }
        }
        self.queue_c4_assignment();
        self.announce_movement_controls();
    }

    pub(super) fn reconcile_warmup_players(&mut self, tick: i32) {
        for slot in 0..s2sdk::GetMaxClients() {
            if !s2sdk::IsClientInGame(slot) {
                continue;
            }
            let team = s2sdk::GetClientTeam(slot) as i32;
            if !matches!(team, 2 | 3) {
                continue;
            }
            self.connect(slot);
            if let Some(player) = LivePlayer::resolve(slot) {
                if self.warmup_loadout_needed(player) {
                    self.spawn(slot, tick, true);
                }
            } else if let Some(respawn) = self.respawn_settings(slot) {
                self.queue_respawn(slot, respawn);
            }
        }
    }

    pub(super) fn warmup_loadout_needed(&self, player: LivePlayer) -> bool {
        let identity = self.players.identity(player.slot);
        let generation = self.controller.generation();
        let effect_applied = identity.is_some_and(|identity| {
            self.equipment_lifecycle.birth_aborted(PlayerTask {
                player: identity,
                round: generation,
            }) || self
                .effects
                .get(&player.slot)
                .is_some_and(|effect| effect.identity == identity && effect.round == generation)
        });
        let loadout_pending = identity.is_some_and(|identity| {
            let task = PlayerTask {
                player: identity,
                round: generation,
            };
            self.pending
                .iter()
                .any(|(pending, _, action)| *pending == task && *action == PendingAction::Loadout)
        });
        warmup_spawn_needed(identity, player, effect_applied, loadout_pending)
    }

    pub(super) fn bind_pending_spawn(&mut self, task: PlayerTask, player: LivePlayer) -> Option<PlayerIdentity> {
        let identity = self.players.bind_spawn(task.player, player.pawn_handle as u32)?;
        self.restore_chicken_body_on_spawn(player.pawn_handle)?;
        let base_health = self.chickens.base_health(task).ok();
        self.chickens.clear_life(task);
        if let Some((combat_task, _)) = self.combat.lives.get_mut(&player.slot)
            && *combat_task == task
        {
            combat_task.player = identity;
        }
        if let Some((birth_task, _, _)) = self.birth_layers.get_mut(&player.slot)
            && *birth_task == task
        {
            birth_task.player = identity;
        }
        if let Some(base_health) = base_health {
            self.chickens.observe_life(PlayerTask { player: identity, ..task }, base_health);
        }
        self.death_explosives.bind_candidate(task.player, identity);
        self.bind_personal_death_spot(identity, player);
        Some(identity)
    }

    pub(super) fn apply_pending(&mut self, tick: i32) -> Vec<EngineAction> {
        let mut actions = Vec::new();
        let pending = std::mem::take(&mut self.pending);
        for (mut task, scheduled, action) in pending {
            if task.round != self.controller.generation() || self.controller.phase() == Phase::Idle {
                self.cancel_pending(action);
                continue;
            }
            if tick <= scheduled
                || (action == PendingAction::Loadout && self.controller.phase() == Phase::Preparing && self.prestarted_round.is_some())
            {
                self.pending.push((task, scheduled, action));
                continue;
            }
            let slot = task.player.slot;
            if self.players.identity(slot).or_else(|| self.players.pending_identity(slot)) != Some(task.player) {
                self.cancel_pending(action);
                continue;
            }
            let Some(player) = LivePlayer::resolve(slot) else {
                self.pending.push((task, scheduled, action));
                continue;
            };
            if self.controllers.get(&player.slot) != Some(&player.controller_handle) {
                self.cancel_pending(action);
                continue;
            }
            if task.player.pawn_handle != u32::MAX && task.player.pawn_handle != player.pawn_handle as u32 {
                self.cancel_pending(action);
                continue;
            }
            if (action == PendingAction::Loadout || task.player.pawn_handle == u32::MAX) && player.pawn_controller() != Some(player.controller_handle)
            {
                self.pending.push((task, scheduled, action));
                continue;
            }
            let reported_birth = task;
            if task.player.pawn_handle == u32::MAX {
                let Some(identity) = self.bind_pending_spawn(task, player) else {
                    continue;
                };
                task.player = identity;
            }
            if !self.players.validates(task, self.controller.generation(), player.pawn_handle as u32) {
                self.cancel_pending(action);
                continue;
            }
            if action == PendingAction::Loadout
                && let Err(fault) = self.boss_battle_birth_ready(reported_birth, task.player)
            {
                self.handle_fault(fault);
                continue;
            }
            if let PendingAction::AmmoObservation(handle) = action {
                if self.diagnostics()
                    && let Some(effect) = self.effects.get(&player.slot).filter(|effect| effect.identity == task.player)
                    && self
                        .controller
                        .current_mode()
                        .is_some_and(|_| matches!(effect.effective_ammo(), Ammo::Clip | Ammo::Reserve))
                {
                    match effect.observe_ammo(handle) {
                        Ok(diagnostic) => logging::event(LogLevel::Debug, "equipment", &diagnostic),
                        Err(error) => logging::event(
                            LogLevel::Debug,
                            "equipment",
                            &format!("event=ammo_observation_unavailable Post-shot ammo unavailable: {error}"),
                        ),
                    }
                }
                continue;
            }
            if let PendingAction::Grenade(id) = action {
                if let Some(action) = self.equipment_lifecycle.start(id) {
                    actions.push(EngineAction::Equipment(action));
                }
                continue;
            }
            if self.effects.get(&player.slot).is_some_and(|effect| effect.identity == task.player) {
                continue;
            }
            self.prepare_birth(task);
            let Some((_, _, state)) = self.birth_layers.get(&player.slot) else {
                continue;
            };
            let plan = state.loadout.weapons.clone();
            let equipment = self.sample_player_weapons(task, &plan);
            actions.push(EngineAction::Loadout(task, player, equipment));
        }
        actions
    }

    pub(super) fn sample_player_weapons(&mut self, task: PlayerTask, plan: &v2::WeaponsPlan) -> Vec<String> {
        match plan.draw {
            v2::WeaponDrawScope::Shared => self.shared_weapon_draws.sample(plan, &mut self.rng),
            v2::WeaponDrawScope::PerPlayer => {
                let connection = task.player.connection_generation();
                let draws = self.player_weapon_draws.entry(task.player.slot).or_insert_with(|| PlayerWeaponDraws {
                    connection,
                    plans: HashMap::new(),
                });
                if draws.connection != connection {
                    draws.connection = connection;
                    draws.plans.clear();
                }
                if let Some(equipment) = draws.plans.get(plan) {
                    return equipment.clone();
                }
                let equipment = v2::sample_weapons_plan(plan, &mut self.rng);
                draws.plans.insert(plan.clone(), equipment.clone());
                equipment
            }
            v2::WeaponDrawScope::PerSpawn => v2::sample_weapons_plan(plan, &mut self.rng),
        }
    }

    pub(super) fn quick_defuse_settings(&self) -> Option<&funrounds_core::QuickDefuseSettings> {
        let settings = self.controller.config()?.quick_defuse.as_ref()?;
        // A layout change closes the old view immediately but activates at the next round.
        if self
            .controller
            .pending_config()
            .is_some_and(|config| config.quick_defuse.as_ref() != Some(settings))
        {
            return None;
        }
        Some(settings)
    }

    pub(super) fn quick_defuse_available(&self) -> Option<(&funrounds_core::QuickDefuseSettings, crate::custom_hud::Bridge)> {
        if !self.classic_enabled() || !active_combat_phase(self.controller.phase()) || !self.controller.capabilities().bomb_timing {
            return None;
        }
        Some((self.quick_defuse_settings()?, crate::custom_hud::Bridge::probe()?))
    }

    pub(super) fn quick_defuse_player(&self, task: PlayerTask) -> Option<LivePlayer> {
        let slot = task.player.slot;
        if task.round != self.controller.generation()
            || self.players.identity(slot) != Some(task.player)
            || !s2sdk::IsClientInGame(slot)
            || !s2sdk::IsClientAlive(slot)
            || s2sdk::IsFakeClient(slot)
        {
            return None;
        }
        LivePlayer::resolve(slot).filter(|live| live.pawn_handle as u32 == task.player.pawn_handle)
    }

    pub(super) fn update_quick_defuse(&mut self, now: f32) {
        for slot in self.bombs.close_settled_plant_graces(now) {
            crate::quick_defuse_hud::close_plant_for_slot(slot);
        }
        let plant_deadlines: Vec<(i32, f32)> = self.bombs.plant_grace_deadlines().collect();
        for (slot, deadline) in plant_deadlines {
            if deadline > now {
                crate::quick_defuse_hud::update_countdown(slot, ((deadline - now).ceil() as u32).max(1));
            }
        }
        for (task, wire) in self.bombs.take_resolved_plant_wires(self.controller.generation(), &self.players) {
            let slot = task.player.slot;
            self.say(slot, "wire.plant_selected", &[("wire", &self.text(slot, wire.text_key(), &[]))]);
        }
        for (task, bomb, kit) in self.bombs.take_defuse_presentations() {
            let Some(live) = self.quick_defuse_player(task) else { continue };
            if self.bombs.begin_quick_defuse(task, live, bomb)
                && let Some((settings, bridge)) = self.quick_defuse_available()
            {
                let percent = self.bombs.quick_defuse_no_kit_percent(bomb).to_string();
                crate::quick_defuse_hud::open(bridge, settings, task, crate::quick_defuse_hud::View::Defuse { bomb, kit }, |key| {
                    if key == "wire.hud.defuse.subtitle_no_kit" {
                        self.text(task.player.slot, key, &[("percent", &percent)])
                    } else {
                        self.text(task.player.slot, key, &[])
                    }
                });
            }
        }
        for (slot, bomb) in self.bombs.active_quick_defuse_bombs() {
            if let Some(blow_time) = crate::bombs::carrier_fuse(bomb)
                && blow_time > now
            {
                crate::quick_defuse_hud::update_countdown(slot, ((blow_time - now).ceil() as u32).max(1));
            }
        }
    }

    pub(super) fn report_applied_plant_time(&mut self) {
        while let Some((slot, duration)) = self.bombs.take_applied_plant_time() {
            if (duration - 3.0).abs() > 0.05 {
                let seconds = format!("{duration:.2}");
                let seconds = seconds.trim_end_matches('0').trim_end_matches('.');
                self.say(slot, "bomb.plant_time", &[("seconds", seconds)]);
            }
        }
    }

    pub(super) fn close_quick_defuse(&mut self) {
        self.bombs.close_plant_wire();
        self.bombs.abort_quick_defuse();
        crate::quick_defuse_hud::close_all();
    }

    pub(super) fn abandon_quick_defuse_player(&mut self, slot: i32) {
        self.bombs.abandon_quick_defuse_player(slot);
        crate::quick_defuse_hud::close_slot(slot);
    }

    pub(crate) fn quick_defuse_click(
        &mut self,
        task: PlayerTask,
        view: crate::quick_defuse_hud::View,
        wire: Option<crate::bombs::WireColor>,
        hud: u64,
    ) {
        use crate::bombs::{PlantWireSelection, QuickCutError, QuickCutOutcome, QuickCutRequest};
        let slot = task.player.slot;
        if self.quick_defuse_available().is_none() {
            return;
        }
        let Some(live) = self.quick_defuse_player(task) else { return };
        let Some(wire) = wire else {
            if view == crate::quick_defuse_hud::View::Plant {
                self.bombs.ignore_plant_wire(task);
            }
            return;
        };
        let result = match view {
            crate::quick_defuse_hud::View::Plant => match self.bombs.select_plant_wire(task.round, task, wire) {
                Ok(PlantWireSelection::Applied) => {
                    self.say(slot, "wire.plant_selected", &[("wire", &self.text(slot, wire.text_key(), &[]))]);
                    Ok(())
                }
                Ok(PlantWireSelection::Deferred) => return,
                Err(error) => Err(QuickCutError::Rejected(error)),
            },
            crate::quick_defuse_hud::View::Defuse { bomb, .. } => self
                .bombs
                .quick_cut(QuickCutRequest::new(live, task, bomb, wire), &self.players, &mut self.rng)
                .map(|report| {
                    let (key, correct) = match report.outcome {
                        QuickCutOutcome::Defused if report.kit => ("wire.announce.defused", None),
                        QuickCutOutcome::Defused => ("wire.announce.defused_no_kit", None),
                        QuickCutOutcome::Exploded if wire == report.correct_wire => ("wire.announce.exploded_no_kit", None),
                        QuickCutOutcome::Exploded => ("wire.announce.exploded", Some(report.correct_wire)),
                    };
                    let player = crate::game::player_name(slot);
                    self.broadcast_with(|recipient| {
                        let selected = self.text(recipient, wire.text_key(), &[]);
                        let player = ("player", player.as_str());
                        let wire = ("wire", selected.as_str());
                        if let Some(correct) = correct {
                            let correct = self.text(recipient, correct.text_key(), &[]);
                            self.text(recipient, key, &[player, wire, ("correct", &correct)])
                        } else {
                            self.text(recipient, key, &[player, wire])
                        }
                    });
                }),
        };
        match result {
            Ok(()) => {}
            Err(QuickCutError::Rejected(error)) => {
                self.record_fault(Fault::operation_for_slot("quick_defuse.click", slot, error).context(format!("hud={hud}")))
            }
            Err(QuickCutError::Operation(fault)) => self.record_fault(fault.context(format!("hud={hud}"))),
        }
    }
}
