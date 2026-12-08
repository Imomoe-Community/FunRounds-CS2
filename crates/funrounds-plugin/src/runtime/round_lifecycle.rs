// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;

impl Runtime {
    pub(super) fn cleanup_before_new_round(&mut self, key: RoundKey) {
        if self.controller.is_new_round(key) {
            self.hostage_rescue.clear_attempts();
            if let Some(previous) = self.round {
                self.controller.end_round(previous);
            }
            self.round = None;
            self.cleanup_round_effects(false);
            self.restore_team_names();
        }
    }

    pub(super) fn refresh_map_name(&mut self) {
        if let Some(get_map) = unsafe { s2sdk::__s2sdk_GetCurrentMap } {
            let map = unsafe { get_map() };
            if self.controller.map_name() != map.as_str() {
                if !self.controller.map_name().is_empty() {
                    self.football.discard_map();
                }
                self.controller.set_map_name(map.as_str());
            }
        }
    }

    pub(super) fn query_football_layouts(&mut self, query: football::LayoutQuery<'_>) {
        let map = self.controller.map_name();
        if !map.is_empty()
            && self.controller.capabilities().football
            && let Some(config) = self.controller.next_config()
        {
            let ready = self.football.query_layouts(map, &config.modes, query);
            self.controller.set_football_sites(ready);
        }
    }

    pub(super) fn refresh_rule_capabilities(&mut self) {
        let Some(config) = self.controller.next_config() else { return };
        let wants = |name| config.active_modes().any(|mode| mode_demands(config, mode, name));
        let capabilities = self.faults.capabilities();
        let inspect = !capabilities.recipe_inspect && wants("recipe_inspect") && recipes::inspect_capability(&mut Vec::new());
        let aim = !capabilities.recipe_inspect_target
            && wants("recipe_inspect_target")
            && spatial_transfer::probe().record("recipe_inspect_target", &mut Vec::new());
        let transfer = !capabilities.spatial_transfer && wants("spatial_transfer") && recipes::transfer_capability(&mut Vec::new());
        let attack = self.faults.awaiting_target_attack_support()
            && wants("target_attack_hold")
            && target_attack_probe().record("target_attack_hold", &mut Vec::new());
        if !(inspect || aim || transfer || attack) {
            return;
        }
        self.faults.enable_recipe_capabilities(inspect, aim, transfer);
        if attack {
            self.faults.enable_target_attack_hold();
        }
        self.capability_reasons.retain(|reason| {
            !(inspect && reason.starts_with("recipe_inspect:")
                || aim && reason.starts_with("recipe_inspect_target:")
                || transfer && reason.starts_with("spatial_transfer:")
                || attack && reason.starts_with("target_attack_hold:"))
        });
        self.publish_capabilities();
    }

    pub(super) fn refresh_next_mode_capabilities(&mut self) {
        self.refresh_chrono_capability();
        self.refresh_rewind_capability();
        self.refresh_rule_capabilities();
        if self
            .controller
            .next_config()
            .is_some_and(|config| config.active_modes().any(|mode| mode_demands(config, mode, "weapon_charge")))
        {
            self.refresh_weapon_charge_capability();
        }
        if self.controller.next_config().is_some_and(|config| {
            config.active_modes().any(|mode| {
                mode_demands(config, mode, "view_magnet")
                    || mode_demands(config, mode, "los_auto_discharge")
                    || mode_demands(config, mode, "smoke_line_of_sight")
            })
        }) {
            self.refresh_assist_capabilities();
        }
    }

    pub(super) fn refresh_next_mode_eligibility(&mut self, query: football::LayoutQuery<'_>) {
        self.refresh_next_mode_capabilities();
        self.refresh_map_name();
        if !matches!(query, football::LayoutQuery::Preview) || self.round.is_some() {
            self.query_football_layouts(query);
        }
    }

    pub(super) fn select_round(&mut self, key: RoundKey, warmup: bool, effects_ready: bool) -> bool {
        self.refresh_map_name();
        if !warmup {
            if self.controller.is_new_round(key) {
                self.begin_round_log(key);
            }
            self.refresh_next_mode_capabilities();
            if effects_ready && self.controller.enabled() && self.controller.is_new_round(key) {
                self.query_football_layouts(football::LayoutQuery::Round);
            }
        }
        let pending = self.controller.pending_config();
        let had_pending = pending.is_some();
        let tint_changed = pending.is_some_and(|pending| {
            let current = self.controller.config().and_then(|config| config.night_vision.as_ref());
            pending
                .night_vision
                .as_ref()
                .and_then(|settings| settings.post_processing_resource.as_deref())
                != current.and_then(|settings| settings.post_processing_resource.as_deref())
        });
        let selected = self
            .controller
            .start_round(key, round_selection_waits(warmup, effects_ready), &mut self.rng);
        if had_pending && self.controller.pending_config().is_none() {
            self.listener_demand = ModeListenerDemand::from_config(self.controller.config());
            self.texts = self.pending_texts.take().expect("queued configuration and text catalog are paired");
            logging::event(LogLevel::Info, "config", "event=config_applied Gameplay configuration applied");
            if tint_changed || self.controller.config().is_some_and(|config| config.night_vision.is_none()) {
                self.night_vision.cleanup_all();
            }
        }
        self.refresh_round_demands();
        if let Some(mode) = self.controller.current_mode() {
            self.public_properties.configure_world_scale(&mode.world.world_scale);
        } else if selected && !warmup && self.round_log.key == Some(key) {
            self.round_log.ordinary_reason = Some(self.ordinary_round_reason(!effects_ready));
        }
        if selected && !warmup {
            // RoundController advances the player-action generation once more when selecting
            // the round after prestart cleanup. Retag preserved live entities to that identity.
            self.advance_chicken_round(self.controller.generation());
            if self.controller.config().is_none_or(|config| config.chicken.is_none())
                || self.controller.current_mode().is_some_and(|mode| !mode.world.ordinary_chickens)
            {
                self.cleanup_ordinary_chickens();
            }
        }
        selected
    }

    pub(super) fn prepare_round(&mut self, key: RoundKey, warmup: bool) -> bool {
        if self.controller.is_new_round(key) {
            self.cleanup_before_new_round(key);
            self.finish_round_transition_recovery();
        }
        self.select_round(key, warmup, self.effects_ready)
    }

    pub(super) fn cancel_pending(&mut self, action: PendingAction) {
        if let PendingAction::Grenade(id) = action {
            self.equipment_lifecycle.cancel(id);
        }
    }

    pub(super) fn activate_round(&mut self, key: RoundKey, tick: i32, purchase_prepared: bool) -> Result<(), Fault> {
        if self.controller.phase() != Phase::Idle {
            self.round_transition_waiting = false;
        }
        self.round = Some(key);
        self.sync_c4_access();
        self.sync_weapon_charge_hook()?;
        self.sync_assist_hook()?;
        if !self.classic_enabled() {
            self.restore_team_names();
            self.welcomes.clear();
        }
        self.shared_weapon_draws.clear();
        self.player_weapon_draws.clear();
        if let Some(mode) = self.controller.current_mode() {
            let demands = self.round_parameter_demands();
            let apply = if purchase_prepared {
                self.parameters.apply_after_prestart(mode, demands)
            } else {
                self.parameters.apply(mode, demands)
            };
            apply?;
            let random_plant = mode
                .world
                .bomb
                .as_ref()
                .filter(|bomb| !mode.world.block_c4_plant && !matches!(bomb.plant_time, v2::DrawValue::Fixed(_)))
                .map(|bomb| bomb.plant_time.clone());
            let round_respawn = mode.world.round_respawn;
            self.mutators = self.prepare_v2_world_mutators()?;
            if let Some(setting) = &random_plant {
                self.bombs.seed_random_plant_times(
                    self.controller.generation(),
                    setting,
                    (0..s2sdk::GetMaxClients()).filter_map(|slot| self.players.connection_identity(slot)),
                    &mut self.rng,
                );
            }
            self.respawning.start_wave();
            if self.demands("dodgeball") {
                self.projectiles.baseline_decoys();
            }
            for slot in 0..s2sdk::GetMaxClients() {
                if round_respawn == RoundRespawn::All {
                    self.queue_round_respawn(slot, tick, 0.1);
                } else if purchase_prepared
                    && self.pending.iter().any(|(task, _, action)| {
                        task.player.slot == slot && task.round == self.controller.generation() && *action == PendingAction::Loadout
                    })
                {
                    // A prestart birth already has a task, even if its pawn is still binding.
                    continue;
                } else if LivePlayer::resolve(slot).is_some() {
                    self.spawn(slot, tick, true);
                } else if round_respawn == RoundRespawn::Dead {
                    self.queue_respawn(slot, funrounds_core::RespawnTiming::Delay(0.1));
                }
            }
        }
        self.schedule_personal_round();
        if let Some(floor) = self.controller.current_mode().and_then(|mode| mode.world.round_money_floor) {
            self.apply_money_floor(floor)?;
        }
        if let Some(mode) = self.controller.current_mode() {
            let banner_available = crate::round_banner_hud::is_available();
            for slot in 0..s2sdk::GetMaxClients() {
                if !s2sdk::IsClientInGame(slot) {
                    continue;
                }
                let banner_shown = banner_available
                    && unsafe { s2sdk::__s2sdk_IsFakeClient }.is_some_and(|is_fake| !unsafe { is_fake(slot) })
                    && self.show_round_banner_for_slot(slot);
                let language = crate::i18n::language(slot, &self.texts);
                if !banner_shown {
                    for line in mode.localized_chat(&self.texts, &language).expect("validated mode announcement") {
                        crate::i18n::send_chat_unmodified(slot, &line);
                    }
                }
                let console = separate_console_output(crate::i18n::plain_text(
                    &mode.localized_console(&self.texts, &language).expect("validated console announcement"),
                ));
                for part in crate::i18n::console_parts(&console) {
                    s2sdk::PrintToConsole(slot, &Str::from_str(part));
                }
            }
            self.last_name =
                Some(crate::i18n::ModeNames::capture(&mode.name, mode.name_key.as_deref(), &self.texts).expect("validated previous team name"));
            self.pending_round_bgm = mode.world.round_bgm_cue.clone();
            let boss_battle = mode.world.boss_battle.is_some();
            self.start_boss_evolution();
            if boss_battle && let Err(fault) = self.start_boss_battle() {
                self.handle_fault(fault);
            }
        }
        Ok(())
    }

    pub(super) fn begin_round_log(&mut self, key: RoundKey) {
        self.finish_round_log("next_round");
        self.round_log.sequence += 1;
        self.round_log.key = Some(key);
        self.round_log.ordinary_reason = None;
        logging::set_round(Some(self.round_log.sequence));
    }

    pub(super) fn finish_round_log(&mut self, reason: &str) {
        self.summarize_round_warnings();
        if let Some(key) = self.round_log.key.take() {
            if self.round_log.last_start.is_some_and(|(started, _)| started == key) {
                logging::event(LogLevel::Info, "round", &format!("event=round_ended reason={reason} Round ended"));
            }
            logging::set_round(None);
        }
    }

    pub(super) fn ordinary_round_reason(&self, selection_blocked: bool) -> (LogLevel, String) {
        if !self.controller.enabled() {
            (LogLevel::Info, "disabled".into())
        } else if selection_blocked || self.faults.recovery != Recovery::Ready {
            (LogLevel::Warn, format!("cleanup_or_recovery_pending recovery={:?}", self.faults.recovery))
        } else if let Some(config) = self.controller.config() {
            let excluded = self.excluded_mode_reasons(config);
            if excluded.is_empty() && !config.modes.iter().any(|mode| mode.enabled) {
                (LogLevel::Info, "no_enabled_modes".into())
            } else {
                (LogLevel::Warn, format!("no_eligible_modes excluded={excluded}"))
            }
        } else {
            (LogLevel::Warn, "config_unavailable".into())
        }
    }

    pub(super) fn report_round_outcome(&mut self, attempted_activation: bool, selected: Option<&str>, failure: Option<&str>) {
        if attempted_activation
            && failure.is_none()
            && let Some(mode) = self.controller.current_mode()
        {
            let name = self
                .last_name
                .as_ref()
                .expect("activated mode name")
                .for_default(self.texts.default_language());
            logging::round_start(&format!(
                "event=round_started mode_id={} mode_name={name:?} map={:?} Mode started",
                mode.id,
                self.controller.map_name()
            ));
            return;
        }

        // Report the selection-time eligibility, not the possibly newer readiness at round_start.
        let (level, reason) = if attempted_activation && selected.is_some() {
            let detail = failure.map(|fault| format!(" fault={fault:?}")).unwrap_or_default();
            (LogLevel::Warn, format!("activation_failed recovery={:?}{detail}", self.faults.recovery))
        } else {
            self.round_log.ordinary_reason.take().unwrap_or_else(|| self.ordinary_round_reason(false))
        };
        let selected = selected.map(|id| format!(" selected_mode_id={id}")).unwrap_or_default();
        logging::event(
            level,
            "round",
            &format!("event=ordinary_round mode_id=ordinary reason={reason}{selected} No FunRounds mode started"),
        );
    }

    pub(super) fn excluded_mode_reasons(&self, config: &Config) -> String {
        config
            .modes
            .iter()
            .filter(|mode| mode.enabled)
            .filter_map(|mode| {
                let missing = self.controller.missing_for_mode(mode, config);
                (!missing.is_empty()).then(|| format!("{}:[{}]", mode.id, missing.join(",")))
            })
            .collect::<Vec<_>>()
            .join(";")
    }

    pub(super) fn summarize_round_warnings(&mut self) {
        self.faults
            .finish_operation_round()
            .for_each(|warning| Self::log_operation_summary(warning, "boundary"));
        logging::summarize_warnings();
    }

    pub(super) fn player_operation_recovered(&mut self, player: PlayerIdentity, operation: &'static str, grenade: Option<equipment::GrenadeKind>) {
        self.faults
            .finish_player_operation(player, operation, grenade)
            .for_each(|warning| Self::log_operation_summary(warning, "recovered"));
    }

    pub(super) fn log_operation_summary(warning: crate::fault::OperationWarning, outcome: &str) {
        let Scope::Operation(name) = warning.fault.scope else { return };
        let fields = operation_log_fields(&warning.fault, warning.fault.connection_id);
        logging::event(
            LogLevel::Warn,
            operation_category(name),
            &format!(
                "event=operation_failures_summary operation={name}{fields} occurrences={} outcome={outcome}: {}",
                warning.occurrences, warning.fault
            ),
        );
    }

    pub(crate) fn handle_fault(&mut self, fault: Fault) {
        if fault.scope == Scope::Cancelled {
            if self.diagnostics() {
                logging::event(LogLevel::Debug, "runtime", &format!("event=action_cancelled {fault}"));
            }
            return;
        }
        let requires_recovery = fault.requires_recovery();
        self.record_fault(fault);
        if requires_recovery {
            self.cleanup_effects(false);
            self.restore_team_names();
        }
    }

    pub(crate) fn record_fault(&mut self, fault: Fault) {
        if let Scope::Operation(name) = fault.scope {
            let connection_id = fault
                .connection_id
                .or_else(|| fault.slot.and_then(|slot| self.command_connection_id(slot)));
            if self.faults.record_operation(&fault, connection_id) {
                let fields = operation_log_fields(&fault, connection_id);
                logging::event(
                    LogLevel::Warn,
                    operation_category(name),
                    &format!("event=operation_failed operation={name}{fields}: {fault}"),
                );
            }
            return;
        }
        if fault.scope == Scope::Cancelled {
            return;
        }
        self.round_transition_waiting = false;
        if fault.scope == Scope::Global {
            crate::legacy_textmsg::set_enabled(false);
        }
        let recovery_before = self.faults.recovery;
        let changed = self.faults.record(&fault);
        if fault.scope != Scope::Round {
            self.prestarted_round = None;
        }
        self.controller.set_capabilities(self.faults.capabilities());
        if self.warmup_active {
            self.warmup_round_faulted = true;
            self.warmup_activation_pending = false;
        }
        if fault.scope == Scope::Round || self.controller.phase() != Phase::Idle {
            self.controller.clear_active_round();
        }
        self.effects_ready = false;
        self.welcomes.clear();
        if changed || recovery_before != self.faults.recovery {
            let level = if fault.scope == Scope::Global {
                LogLevel::Critical
            } else {
                LogLevel::Error
            };
            logging::event(
                level,
                "recovery",
                &format!("event=runtime_fault scope={:?} recovery={:?}: {fault}", fault.scope, self.faults.recovery),
            );
        }
    }

    pub(super) fn cleanup_complete(&self) -> bool {
        self.cleanup_complete_without_bombs()
            && self.equipment_lifecycle.ammo_recovery.is_clean()
            && self.bombs.is_clean()
            && !crate::CHICKEN_FOLLOW_BLOCK_CLEANUP_PENDING.load(std::sync::atomic::Ordering::Acquire)
    }

    pub(super) fn cleanup_complete_without_bombs(&self) -> bool {
        self.cleanup_complete_except_prestart_parameters_and_bombs()
            && self.parameters.is_restored()
            && self.healthshot.settled(self.healthshot_override_wanted())
    }

    pub(super) fn cleanup_complete_for_round_transition_without_bombs(&self) -> bool {
        self.cleanup_complete_for_round_transition_except_prestart_parameters_and_bombs()
            && self.parameters.is_restored()
            && self.healthshot.settled(self.healthshot_override_wanted())
    }

    pub(super) fn cleanup_complete_except_prestart_parameters_and_bombs(&self) -> bool {
        self.cleanup_complete_except_pending_and_prestart_parameters_and_bombs() && self.pending.is_empty()
    }

    pub(super) fn cleanup_complete_for_round_transition_except_prestart_parameters_and_bombs(&self) -> bool {
        self.cleanup_complete_for_round_transition_except_pending_and_prestart_parameters_and_bombs() && self.pending.is_empty()
    }

    pub(super) fn cleanup_complete_except_pending_and_prestart_parameters_and_bombs(&self) -> bool {
        self.cleanup_complete_except_pending_and_prestart_parameters_and_bombs_with_round_lifetime(false)
    }

    pub(super) fn cleanup_complete_for_round_transition_except_pending_and_prestart_parameters_and_bombs(&self) -> bool {
        self.cleanup_complete_except_pending_and_prestart_parameters_and_bombs_with_round_lifetime(true)
    }

    pub(super) fn cleanup_complete_except_pending_and_prestart_parameters_and_bombs_with_round_lifetime(&self, round_transition: bool) -> bool {
        !self.third_person_map_detach_pending
            && self.grapple.is_clean()
            && self.ground_reverse.is_clean()
            && self.player_ground_support.is_clean()
            && self.football.cleanup_complete()
            && self.wood_build.is_clean()
            && self.chrono.is_clean()
            && self.devour.is_clean()
            && self.rewind.is_clean()
            && self.rules.is_clean()
            && self.leave_chicken.is_clean()
            && self.assist.is_clean()
            && self.weapon_charge.is_clean()
            && self.c4_access.plant_clean()
            && self.c4_access.defuse_settled(self.c4_defuse_wanted())
            && self.reload_sync.is_clean()
            && self.recoil_impulse.is_clean()
            && self.team_flash.is_clean()
            && self.air_strafe.is_clean()
            && self.pose_motion.is_clean()
            && self.player_bunnyhop.is_clean()
            && self.boss.battle.is_none()
            && self.team_conversions.is_clean()
            && self.ghost.is_clean()
            && self.silhouette_glow.is_clean()
            && self.identification.is_clean()
            && self.public_properties.cleanup_complete(self.controller.enabled())
            && self.equipment_in_flight == 0
            && self.suicides.cleanup_complete(round_transition, s2sdk::GetGameTime())
            && !self.has_guidance_fuse_recovery()
            && self.ordinary_chickens.cleanup_complete(round_transition)
            && self.composed.is_clean()
            && self.afterburns.is_clean()
            && self.effects.is_empty()
            && self.retired_effects.iter().all(|effect| round_transition && effect.can_leave_round())
            && self.death_presentation.is_clean(round_transition)
            && self.team_names.is_restored()
            && self.equipment_lifecycle.is_clean()
            && self.projectiles.is_clean()
            && self.impacts.is_empty()
    }

    pub(super) fn finish_recovery(&mut self) {
        self.finish_owned_cleanup(self.cleanup_complete());
    }

    pub(super) fn finish_round_transition_recovery(&mut self) {
        let complete = self.cleanup_complete_for_round_transition_without_bombs()
            && self.bombs.is_clean()
            && !crate::CHICKEN_FOLLOW_BLOCK_CLEANUP_PENDING.load(std::sync::atomic::Ordering::Acquire);
        self.finish_owned_cleanup(complete);
    }

    pub(super) fn finish_owned_cleanup(&mut self, complete: bool) {
        if self.faults.finish_cleanup(complete) {
            self.summarize_round_warnings();
            logging::event(
                LogLevel::Info,
                "recovery",
                "event=runtime_recovered Owned cleanup complete; waiting for the next round with available capabilities",
            );
        }
        self.effects_ready = complete && self.faults.recovery == Recovery::Ready;
    }

    pub(super) fn recover_incomplete_effects(&mut self) {
        if !self.effects_ready && self.prestarted_round.is_none() {
            let waiting = self.cleanup_after_round_start_wait();
            self.restore_team_names();
            if !self.c4_defuse_wanted() {
                self.restore_c4_defuse();
            }
            if !self.controller.enabled() {
                self.public_properties.restore_all();
            }
            if waiting {
                self.finish_round_transition_recovery();
            } else {
                self.finish_recovery();
            }
        }
    }

    pub(super) fn retry_third_person_map_detach(&mut self) -> Result<(), String> {
        if self.third_person_map_detach_pending {
            crate::effects::discard_third_person_map_targets()?;
            self.third_person_map_detach_pending = false;
        }
        Ok(())
    }

    pub(super) fn cleanup_effects(&mut self, round_end: bool) {
        self.round_transition_waiting = false;
        self.cleanup_effects_with_round_lifetime(round_end, false);
    }

    pub(super) fn cleanup_after_round_start_wait(&mut self) -> bool {
        let waiting_for_selection = self.round_transition_waiting
            && self.faults.recovery == Recovery::Ready
            && self.controller.enabled()
            && self.controller.phase() == Phase::Idle
            && self.controller.current_mode().is_none();
        if waiting_for_selection {
            self.cleanup_round_effects(false);
        } else {
            self.cleanup_effects(false);
        }
        waiting_for_selection
    }

    pub(super) fn cleanup_round_effects(&mut self, round_end: bool) {
        self.round_transition_waiting = true;
        self.cleanup_effects_with_round_lifetime(round_end, true);
    }

    pub(super) fn cleanup_effects_with_round_lifetime(&mut self, round_end: bool, round_transition: bool) {
        self.reset_personal_round();
        self.close_quick_defuse();
        self.wood_build.clear();
        self.launcher_flights.clear();
        self.knife_strikes.clear();
        self.team_conversions.release_all();
        self.begin_boss_cleanup();
        self.devour_cleanup_all(!round_end && !round_transition);
        // On the terminal kill, retain corpse masking through the round-end
        // presentation; prestart restores it before the engine reuses the Pawn.
        if !round_end && let Err(fault) = self.death_presentation.restore_bodies(|_| true) {
            self.record_fault(fault);
        }
        self.cancel_all_grapples(grapple::StopReason::RoundEnded);
        self.settling_loadouts.clear();
        if let Err(error) = self.retry_third_person_map_detach() {
            // Do not resume with old-map native targets still published.
            self.record_fault(Fault::global(error));
        }
        self.public_properties.clear_round_inventory();
        self.night_vision.cleanup_all();
        if round_transition {
            self.clear_chicken_round_work();
            if !self.has_ended_chickens() {
                self.advance_chicken_round(self.controller.generation());
            }
            self.suicides.feedback.expire(s2sdk::GetGameTime());
        } else {
            self.cleanup_ordinary_chickens();
        }
        self.healthshot.clear_round();
        if let Err(error) = self.healthshot.restore() {
            self.disable_healthshot(error.to_string());
        }
        self.clear_regions_round();
        self.mutators = None;
        self.cleanup_composed();
        self.shooting = shooting::State::default();
        self.stop_grenade_guidance_for_cleanup();
        self.teamkills = teamkill::State::default();
        self.afterburns.clear_all();

        if let Err(error) = self.air_strafe.apply(false) {
            self.record_fault(error);
        }
        if let Err(error) = self.pose_motion.apply_pose(false) {
            self.record_fault(error);
        }
        if let Err(error) = self.player_bunnyhop.apply_player_bunnyhop(false) {
            self.record_fault(error);
        }
        if let Err(error) = self.ground_reverse.apply(None) {
            self.record_fault(error);
        }
        if let Err(error) = self.player_ground_support.apply_player_ground_support(false) {
            self.record_fault(error);
        }
        if let Err(error) = self.ghost.clear() {
            self.record_fault(error);
        }
        if let Err(error) = self.silhouette_glow.clear() {
            self.record_fault(error);
        }
        if let Err(error) = self.identification.clear() {
            self.record_fault(error);
        }
        self.retain_takeover_rollbacks();
        let suicide_cleanup = if round_end {
            self.suicides.cleanup_after_round_end()
        } else {
            self.suicides.cleanup()
        };
        if let Err(error) = suicide_cleanup {
            self.record_fault(Fault::mechanism(Mechanism::Suicide, error).context("suicide round cleanup"));
        }
        if !round_transition {
            self.suicides.feedback.clear();
        }
        self.combat.clear();
        self.clear_grenade_rain();
        if let Err(fault) = self.recoil_impulse.apply(false) {
            self.record_fault(fault);
        }
        if let Err(fault) = self.team_flash.apply(false) {
            self.record_fault(fault);
        }
        if let Err(fault) = self.reload_sync.apply(reload_sync::Policy::OFF) {
            self.record_fault(fault);
        }
        self.impacts.clear();
        self.chicken_impacts.clear();
        self.projectiles.clear();
        self.pending.clear();
        self.birth_layers.clear();
        self.shared_weapon_draws.clear();
        self.player_weapon_draws.clear();
        self.team_match = None;
        self.football.clear_round();
        self.rewind.clear();
        self.recipe_hurt.clear();
        self.rules.clear();
        self.leave_chicken.retire();
        if let Err(fault) = self.chrono.cleanup() {
            self.record_fault(fault);
        }
        if let Err(fault) = self.weapon_charge.cleanup() {
            self.record_fault(fault);
        }
        if let Err(fault) = self.assist.cleanup() {
            self.record_fault(fault);
        }
        if let Err(fault) = self.c4_access.plant(false) {
            self.record_fault(fault);
        }
        self.periodic_movement = None;
        self.money_income.clear();
        self.suicides.c4_assigned = false;
        self.death_explosives = suicide::DeathExplosions::default();
        self.potato_mines = potato_mine::State::default();
        self.engine_actions.retain(|action| {
            matches!(action, EngineAction::GrenadeGuidanceFuseRestore(_) | EngineAction::RandomFuseRelease(_))
                || (round_end && matches!(action, EngineAction::Suicide(suicide::Action::DeathBlast(_))))
        });
        self.respawning.clear();
        let bomb_cleanup = if round_end {
            self.bombs.cleanup_after_round_end(self.controller.generation())
        } else {
            self.bombs.cleanup()
        };
        self.restore_completed_native_bomb_scales();
        if let Err(error) = bomb_cleanup {
            self.record_fault(Fault::round(error).context("bomb round cleanup"));
        }
        let previously_retired = self.retired_effects.len();
        let slots = self.effects.keys().copied().collect::<Vec<_>>();
        for slot in slots {
            let effect = self.effects.get_mut(&slot).expect("effect slot exists");
            let result = if self.players.identity(effect.identity.slot) == Some(effect.identity) {
                effect.restore(&mut self.equipment_lifecycle, round_transition)
            } else {
                effect.restore_retired_state(&mut self.equipment_lifecycle)
            };
            match result {
                Ok(()) if effect.recovery_complete() => {
                    self.effects.remove(&slot);
                }
                Ok(()) => {}
                Err(error) => {
                    if effect.pawn_properties_retired() {
                        let retired = self.effects.remove(&slot).expect("restoring this effect");
                        if retired.pawn_retry_pending() {
                            self.retired_effects.push(retired);
                        }
                    }
                    self.record_fault(error);
                }
            }
        }
        // Cleanup can outlive its gameplay generation; transfer only aborted-birth receipts.
        if !self.pending_takeovers.is_empty() {
            self.apply_pending_takeovers(s2sdk::GetGameTickCount());
        }
        for index in (0..previously_retired).rev() {
            if let Err(error) = self.restore_retired_equipment(index, round_transition) {
                self.record_fault(error);
            }
        }
        self.retain_takeover_rollbacks();
        // Drop queued plans only after moving their live weapon receipts into equipment recovery.
        self.equipment_lifecycle.cancel_all();
        self.retry_ammo_restores();
        if let Err(error) = self.parameters.restore() {
            self.record_fault(Fault::round(error));
        }
    }
    pub fn shutdown(&mut self) -> Result<(), String> {
        // Native hook cleanup runs before Runtime shutdown, so a configured healthshot override is no longer wanted.
        self.healthshot.stop_hooks();
        self.ground_reverse.retry_cleanup();
        self.player_ground_support.retry_cleanup();
        if let Err(error) = self.reload_sync.shutdown() {
            self.record_fault(error);
        }
        self.air_strafe.retry_cleanup();
        self.pose_motion.retry_cleanup();
        self.player_bunnyhop.retry_cleanup();
        self.restore_death_ragdoll_gates();
        self.public_properties.restore_all();
        self.welcomes.clear();
        if let Err(fault) = self.bombs.acknowledge_shutdown_removals() {
            self.record_fault(fault);
        }
        self.restore_c4_defuse();
        self.cleanup_effects(false);
        self.restore_team_names();
        crate::menu::queue_close_all();
        crate::round_banner_hud::close_all();
        if let Err(error) = self.healthshot.restore() {
            self.record_fault(error);
        }
        self.finish_round_log("unload");
        if self.target_attack_callback_attempted {
            if !set_target_attack_callback(false) {
                return Err("could not release attack command callback".into());
            }
            self.target_attack_callback_attempted = false;
        }
        if self.cleanup_complete() && self.public_properties.is_restored() && self.c4_access.is_clean() {
            Ok(())
        } else {
            Err("owned properties or ConVars remain unrestored; snapshots retained for shutdown retry".into())
        }
    }

    pub(super) fn restore_team_names(&mut self) {
        if let Err(error) = self.team_names.restore() {
            // Keep the owned global names in the cleanup gate until restored.
            self.record_fault(Fault::round(error).context("team names"));
        }
    }
}
