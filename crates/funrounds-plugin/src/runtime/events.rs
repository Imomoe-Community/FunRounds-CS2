// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;

impl Runtime {
    pub(crate) fn suppress_chicken_ragdoll(&mut self, pawn: i32) {
        if let Err(fault) = self.death_presentation.suppress_ragdoll(pawn) {
            self.handle_fault(fault);
        }
    }

    pub(super) fn restore_death_ragdoll_gates(&mut self) {
        if let Err(fault) = self.death_presentation.restore_ragdoll_gates() {
            self.handle_fault(fault);
        }
    }

    pub(crate) fn chicken_death_pose(&mut self, event: usize) -> Option<(i32, plugify::Vec3)> {
        if !self.classic_round() || !self.demands("chicken_pose") {
            return None;
        }
        let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
        let effect = self.effects.get_mut(&slot)?;
        if !effect.is_chicken() || effect.round != self.controller.generation() || self.players.identity(slot) != Some(effect.identity) {
            return None;
        }
        let pawn = s2sdk::GetClientPawn(slot);
        if pawn == 0 {
            return None;
        }
        let handle = s2sdk::EntPointerToEntHandle(pawn);
        if handle as u32 != effect.identity.pawn_handle {
            return None;
        }
        effect.retain_chicken_death_render(&mut self.death_presentation);
        Some((handle, s2sdk::GetEntityAbsOrigin(handle)))
    }

    pub fn event(&mut self, name: &str, event: usize) {
        if name == "weapon_reload" {
            self.cancel_fire_rate(s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid")));
            return;
        }
        let spawn_slot = (name == "player_spawn").then(|| s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid")));
        self.observe_tick(Some(name), spawn_slot);
        if matches!(name, "smokegrenade_detonate" | "smokegrenade_expired") {
            self.on_region_event(name, event);
        }
        match name {
            "item_equip" | "item_pickup" => {
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                self.public_properties.observe_weapon_event(
                    slot,
                    self.controller.enabled(),
                    &self.players,
                    self.controller.generation(),
                    &mut self.rng,
                );
                if name == "item_equip" {
                    self.cancel_fire_rate(slot);
                    self.parry_item_equip(slot);
                }
            }
            "round_prestart" => {
                self.reset_personal_round();
                self.close_quick_defuse();
                self.close_ended_chickens();
                self.recipe_hurt.clear();
                self.rules.clear();
                self.prestart_context = None;
                self.prestarted_round = None;
                self.bombs.begin_round_prestart_cleanup();
                self.retain_takeover_rollbacks();
                self.suicides.cancel_round_end_finishes();
                // Native C4 allocation precedes round_start, even when a restart omits round_end.
                if let Err(error) = self.parameters.restore_c4_assignment() {
                    self.handle_fault(Fault::round(error));
                }
                let tick = s2sdk::GetGameTickCount();
                if tick < 0 {
                    self.prestarted_round = None;
                    self.prestart_context = None;
                    if let Err(error) = self.bombs.cleanup() {
                        self.handle_fault(Fault::round(error).context("bomb prestart cleanup"));
                    }
                    self.bombs.finish_round_prestart_cleanup();
                    return;
                }
                let key = self.controller.round_key(tick as u64);
                if game::warmup() != Some(true) {
                    if self.controller.is_new_round(key) {
                        self.cleanup_before_new_round(key);
                    } else if let Err(error) = self.bombs.cleanup() {
                        self.handle_fault(Fault::round(error).context("bomb prestart cleanup"));
                    }
                }
                self.prestart_context = Some((tick, game::warmup() != Some(false)));
            }
            "bomb_exploded" => {
                let target = match event_bomb(event) {
                    EventBomb::Explicit(handle) => {
                        let Some(handle) = valid_planted_bomb(handle) else { return };
                        Some(handle)
                    }
                    EventBomb::Missing => None,
                };
                let planter = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                if let Some(handle) = self.bombs.capture_explosion(self.controller.generation(), target, planter) {
                    crate::quick_defuse_hud::close_bomb(handle);
                    for slot in self.bombs.take_closed_plant_slots() {
                        crate::quick_defuse_hud::close_plant_for_slot(slot);
                    }
                }
            }
            "bomb_beginplant" | "bomb_begindefuse" => {
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                let planting = name == "bomb_beginplant";
                self.stop_grapple_for_bomb_use(slot, !planting);
                let Some(mode) = self.controller.current_mode() else { return };
                if !active_combat_phase(self.controller.phase()) {
                    return;
                }
                let has_bomb_timing = mode.world.bomb.is_some();
                let round = self.controller.generation();
                let task = self.players.identity(slot).map(|player| PlayerTask { player, round });
                if planting {
                    crate::quick_defuse_hud::close_slot(slot);
                    if let Err(error) = self.bombs.begin_plant(round, slot, task) {
                        self.handle_fault(Fault::operation_for_slot("bomb_tracking.arming_restore", slot, error));
                    }
                    if let Some((settings, bridge)) = self.quick_defuse_available()
                        && let Some(task) = task
                        && self.bombs.is_planting_wire_window(round, task)
                        && self.quick_defuse_player(task).is_some()
                    {
                        crate::quick_defuse_hud::open(bridge, settings, task, crate::quick_defuse_hud::View::Plant, |key| {
                            self.text(slot, key, &[])
                        });
                    }
                } else {
                    let Some(task) = task else { return };
                    if !has_bomb_timing && self.quick_defuse_available().is_none() {
                        return;
                    }
                    let kit = s2sdk::GetEventBool(event, &Str::from_str("haskit"));
                    let origin = LivePlayer::resolve_present(slot).map(|player| s2sdk::GetEntityAbsOrigin(player.pawn_handle));
                    self.bombs.begin_defuse(task, kit, origin);
                    for slot in self.bombs.close_settled_plant_graces(s2sdk::GetGameTime()) {
                        crate::quick_defuse_hud::close_plant_for_slot(slot);
                    }
                }
            }
            "bomb_abortplant" => {
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                crate::quick_defuse_hud::close_plant_for_slot(slot);
                self.finish_grapple_bomb_use(slot);
                if let Err(error) = self.bombs.abort_plant(slot) {
                    self.handle_fault(Fault::operation_for_slot("bomb_tracking.arming_restore", slot, error));
                }
            }
            "bomb_abortdefuse" => {
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                crate::quick_defuse_hud::close_defuse_for_slot(slot);
                self.finish_grapple_bomb_use(slot);
                if let Err(error) = self.bombs.abort_defuse_for_slot(slot) {
                    self.handle_fault(error);
                }
            }
            "bomb_defused" => {
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                match event_bomb(event) {
                    EventBomb::Explicit(handle) => {
                        if let Some(handle) = valid_planted_bomb(handle) {
                            crate::quick_defuse_hud::close_bomb(handle);
                        }
                    }
                    EventBomb::Missing => crate::quick_defuse_hud::close_defuse_for_slot(slot),
                }
                self.finish_grapple_bomb_use(slot);
            }
            "bomb_planted" => {
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                self.finish_grapple_bomb_use(slot);
                if active_combat_phase(self.controller.phase())
                    && let Some(mode) = self.controller.current_mode()
                {
                    let kind = mode
                        .world
                        .bomb
                        .as_ref()
                        .map_or(funrounds_core::BombKind::Native, |settings| settings.kind);
                    let round = self.controller.generation();
                    let task = self.players.identity(slot).map(|player| PlayerTask { player, round });
                    let team = if slot >= 0 && s2sdk::IsClientInGame(slot) {
                        s2sdk::GetClientTeam(slot) as i32
                    } else {
                        -1
                    };
                    let origin = LivePlayer::resolve_present(slot).map(|player| s2sdk::GetEntityAbsOrigin(player.pawn_handle));
                    if let Err(error) = self.bombs.planted(
                        crate::bombs::PlantCompletion {
                            slot,
                            round,
                            task,
                            origin,
                            event_handle: match event_bomb(event) {
                                EventBomb::Explicit(handle) => Some(handle),
                                EventBomb::Missing => None,
                            },
                            team,
                            tick: s2sdk::GetGameTickCount(),
                            kind,
                            chicken_scale: mode.world.world_scale.c4_chicken.clone(),
                        },
                        &mut self.rng,
                    ) {
                        self.handle_fault(Fault::operation_for_slot("bomb_tracking.completion", slot, error));
                    }
                }
                if !self.bombs.plant_wire_grace_open(slot) {
                    crate::quick_defuse_hud::close_plant_for_slot(slot);
                }
            }
            "round_start" => {
                let tick = s2sdk::GetGameTickCount();
                // The prestart key can precede the actual start by a tick. A duplicate
                // callback after consuming that key must not start a second round.
                if tick < 0 || (self.prestarted_round.is_none() && self.round_log.last_start.is_some_and(|(_, previous)| previous == tick)) {
                    return;
                }
                self.close_ended_chickens();
                self.pending_round_bgm = None;
                let (key, purchase_prepared) = self
                    .prestarted_round
                    .take()
                    .map_or((self.controller.round_key(tick as u64), false), |key| (key, true));
                let new_round = purchase_prepared || self.controller.is_new_round(key);
                let selected_before_reset = if purchase_prepared {
                    self.controller.current_mode().map(|mode| mode.id.clone())
                } else {
                    None
                };
                let started = if purchase_prepared {
                    if self.confirm_prestarted_round_reset() {
                        self.round_transition_waiting = false;
                        true
                    } else {
                        self.round_log.ordinary_reason = Some(self.ordinary_round_reason(true));
                        self.controller.end_round(key);
                        let waiting = self.cleanup_after_round_start_wait();
                        self.restore_team_names();
                        if waiting {
                            self.finish_round_transition_recovery();
                        } else {
                            self.finish_recovery();
                        }
                        false
                    }
                } else {
                    self.prepare_round(key, game::warmup() != Some(false))
                };
                let report = new_round && self.round_log.key == Some(key);
                let selected = if report {
                    self.round_log.last_start = Some((key, tick));
                    selected_before_reset.or_else(|| self.controller.current_mode().map(|mode| mode.id.clone()))
                } else {
                    None
                };
                let mut failure = None;
                if started && let Err(fault) = self.activate_round(key, tick, purchase_prepared) {
                    failure = report.then(|| fault.to_string());
                    self.handle_fault(fault);
                }
                if report {
                    self.report_round_outcome(started, selected.as_deref(), failure.as_deref());
                }
            }
            "round_freeze_end" => {
                if let Some(round) = self.round {
                    let started = self.controller.freeze_end(round);
                    if started {
                        logging::event(LogLevel::Debug, "round", "event=round_freeze_ended Freeze time ended");
                        self.update_personal_round(s2sdk::GetGameTime());
                        if let Err(fault) = self.boss_battle_end_freeze() {
                            self.handle_fault(fault);
                            return;
                        }
                        if self.chrono_enabled()
                            && let Err(fault) = self.update_chrono(s2sdk::GetGameTime())
                        {
                            self.handle_fault(fault);
                            return;
                        }
                        if let Err(fault) = self.sync_recoil_impulse() {
                            self.handle_fault(fault);
                            return;
                        }
                        if let Err(fault) = self.sync_team_flash() {
                            self.handle_fault(fault);
                            return;
                        }
                        self.announce_movement_controls();
                        self.start_death_explosives();
                        self.queue_c4_assignment();

                        self.start_periodic_movement();
                    }
                    if started
                        && self
                            .controller
                            .current_mode()
                            .is_some_and(|mode| mode.world.win_condition == funrounds_core::WinCondition::TeamDeathmatch)
                    {
                        match game::round_duration().and_then(|duration| TeamDeathmatch::start(s2sdk::GetGameTime(), duration)) {
                            Ok(game) => {
                                logging::event(
                                    LogLevel::Info,
                                    "team_match",
                                    &format!("event=team_match_started duration={}", game.remaining(s2sdk::GetGameTime())),
                                );
                                self.team_match = Some(game);
                            }
                            Err(error) => self.handle_fault(Fault::mechanism(Mechanism::TeamDeathmatch, error)),
                        }
                    }
                }
            }
            "round_end" => {
                self.close_quick_defuse();
                let chickens = self.chicken_blast_context();
                if let Some(round) = self.round
                    && self.controller.end_round(round)
                {
                    self.retain_ended_chickens(chickens);
                    self.cleanup_round_effects(true);
                }
                self.finish_round_log("round_end");
            }
            "player_spawn" => self.spawn(
                s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid")),
                s2sdk::GetGameTickCount(),
                true,
            ),
            "grenade_thrown" => {
                let weapon = s2sdk::GetEventString(event, &Str::from_str("weapon")).to_string();
                let kind = match weapon.strip_prefix("weapon_").unwrap_or(&weapon) {
                    "hegrenade" => Some(equipment::GrenadeKind::He),
                    "flashbang" => Some(equipment::GrenadeKind::Flash),
                    "smokegrenade" => Some(equipment::GrenadeKind::Smoke),
                    "decoy" => Some(equipment::GrenadeKind::Decoy),
                    "molotov" => Some(equipment::GrenadeKind::Molotov),
                    "incgrenade" => Some(equipment::GrenadeKind::Incendiary),
                    _ => None,
                };
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                let route = grenade_thrown_route(self.life_state(slot), kind);
                if kind == Some(equipment::GrenadeKind::Smoke) {
                    self.record_smoke_throw(slot);
                }
                if matches!(
                    kind,
                    Some(
                        equipment::GrenadeKind::He
                            | equipment::GrenadeKind::Molotov
                            | equipment::GrenadeKind::Incendiary
                            | equipment::GrenadeKind::Decoy
                    )
                ) {
                    self.record_regeneration_combat(slot);
                }
                self.observe_proximity_throw(slot, kind);
                if route.track_dodgeball_decoy
                    && let Some(identity) = self.players.identity(slot)
                {
                    let touches = self.projectiles.observe_decoy_throw(
                        PlayerTask {
                            player: identity,
                            round: self.controller.generation(),
                        },
                        s2sdk::GetGameTime(),
                    );
                    for handle in touches {
                        if let Err(error) = self.projectiles.register_dodgeball_touch(handle) {
                            self.handle_fault(Fault::mechanism(Mechanism::Dodgeball, error));
                            break;
                        }
                    }
                }
                if route.replenish
                    && let Some(kind) = kind
                    && let Some(identity) = self.players.identity(slot)
                    && let Some(player) = LivePlayer::resolve(slot)
                    && player.pawn_handle as u32 == identity.pawn_handle
                    && self.controllers.get(&slot) == Some(&player.controller_handle)
                {
                    let task = PlayerTask {
                        player: identity,
                        round: self.controller.generation(),
                    };
                    let (id, spent) = self.equipment_lifecycle.queue(task, player, kind);
                    // The native throw continues to use the spent entity after dispatching this event.
                    self.queue(identity, s2sdk::GetGameTickCount(), PendingAction::Grenade(id));
                    if self.diagnostics() {
                        logging::event(
                            LogLevel::Debug,
                            "equipment",
                            &format!("event=grenade_refill_queued slot={slot} weapon={weapon} spent_handle={spent:?} transaction={id}"),
                        );
                    }
                }
            }
            "bullet_impact" => self.bullet_impact(event),
            "weapon_fire" => {
                let weapon = s2sdk::GetEventString(event, &Str::from_str("weapon")).to_string();
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                if let Some(task) = LivePlayer::resolve(slot).and_then(|player| self.combat_task(player)) {
                    self.clear_rule_invulnerability_on_attack(task);
                }
                self.register_fire_rate(slot, &weapon);
                self.capture_shot(slot, &weapon);
                self.capture_fire_recipe(slot, &weapon);
                self.observe_charged_fire(slot, &weapon);
                // Empty clicks use weapon_fire_on_empty, not this native event.
                let firearm = crate::effects::firearm_event(&weapon);
                let knife = crate::projectiles::knife_fire_event(&weapon);
                if knife {
                    self.record_primary_knife_swing(slot);
                }
                let knife_settings = LivePlayer::resolve(slot)
                    .and_then(|player| self.player_state(player))
                    .and_then(|state| state.mechanisms.throwing_knives);
                let knife_mode = knife_settings.is_some() && active_combat_phase(self.controller.phase());
                if knife_mode && self.diagnostics() {
                    self.trace_knife_fire(slot, &weapon, knife);
                }
                if firearm || knife {
                    self.record_regeneration_combat(slot);
                }
                if let Some(settings) = knife_settings.filter(|_| knife && knife_mode) {
                    self.combat.native_self_damage_shots.remove(&slot);
                    if let Some(player) = self.players.identity(slot) {
                        self.projectiles.schedule_knife(
                            PlayerTask {
                                player,
                                round: self.controller.generation(),
                            },
                            s2sdk::GetGameTickCount(),
                            settings,
                        );
                    }
                    return;
                }
                if !firearm {
                    self.combat.native_self_damage_shots.remove(&slot);
                    return;
                }
                let Some(player) = LivePlayer::resolve(slot) else {
                    self.combat.native_self_damage_shots.remove(&slot);
                    return;
                };

                self.capture_native_self_damage_shot(player, &weapon);
                let Some(mode) = self.controller.current_mode() else { return };
                let identity = self.players.identity(slot);
                let push_settings = self.player_state(player).and_then(|state| state.mechanisms.self_push.as_ref());
                let forced = push_settings.is_some_and(|settings| settings.forced);
                let self_push = push_settings.is_some_and(|settings| settings.enabled)
                    && self.classic_round()
                    && matches!(self.controller.phase(), Phase::Running | Phase::Warmup)
                    && self.controllers.get(&slot) == Some(&player.controller_handle);
                if self_push
                    && let Some(effect) = self.effects.get_mut(&slot).filter(|effect| {
                        Some(effect.identity) == identity && effect.identity.pawn_handle == player.pawn_handle as u32 && !effect.has_pending_loadout()
                    })
                    && (forced
                        || self
                            .preferences
                            .as_mut()
                            .expect("preferences active")
                            .value(slot, crate::preferences::authenticated_id(slot))
                            .permits(s2sdk::GetClientFlags(slot) & 1 != 0))
                    && let Err(error) = effect.self_push(player, &weapon)
                {
                    self.handle_fault(error);
                    return;
                }
                if matches!(mode.world.self_damage, Some(SelfDamage::MissPenalty))
                    && funrounds_core::low_health_finish(s2sdk::GetClientHealth(slot))
                    && let Some(player) = identity
                {
                    let task = PlayerTask {
                        player,
                        round: self.controller.generation(),
                    };
                    self.respawning.queue_finish(task);
                }
                let diagnostics = self.diagnostics();
                let recoil_effect = self.life_state(slot).is_some_and(|state| state.modifiers.recoil_view_scale.is_some());
                if !diagnostics && !recoil_effect {
                    return;
                }
                let Some(effect) = self
                    .effects
                    .get_mut(&slot)
                    .filter(|effect| Some(effect.identity) == identity && !effect.has_pending_loadout())
                else {
                    return;
                };
                match effect.weapon_fire(player) {
                    Ok(diagnostic) => {
                        if let Some(diagnostic) = diagnostic {
                            logging::event(LogLevel::Debug, "shooting", &diagnostic);
                        }
                        if diagnostics
                            && matches!(effect.effective_ammo(), Ammo::Clip | Ammo::Reserve)
                            && let Some(identity) = identity
                        {
                            self.queue(
                                identity,
                                s2sdk::GetGameTickCount(),
                                PendingAction::AmmoObservation(s2sdk::GetClientActiveWeapon(player.slot)),
                            );
                        }
                    }
                    Err(error) => {
                        if !recoil_effect {
                            logging::event(
                                LogLevel::Debug,
                                "shooting",
                                &format!("event=shot_observation_unavailable Shooting diagnostic unavailable: {error}"),
                            );
                            return;
                        }
                        self.handle_fault(error.context("shooting effect failed"));
                    }
                }
            }
            "player_disconnect" => {
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                crate::menu::queue_close_slot(slot, crate::menu::bound_authenticated_id(slot), self.command_connection_id(slot));
                self.hud.forget(slot);
                self.identification.on_disconnect(slot);
                self.forget_player(slot);
            }
            "player_death" => {
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                let respawn = self.respawn_settings(slot);
                let attacker = s2sdk::GetEventPlayerSlot(event, &Str::from_str("attacker"));
                let parry_return = crate::damage::parry_return_frame(slot, attacker);
                let punishment = self.is_teamkill_punishment(slot);
                if !punishment
                    && !parry_return
                    && let Some(dead) = LivePlayer::resolve_present(slot)
                    && let Some(task) = self.combat_task(dead)
                    && self
                        .rule_life_state(task)
                        .is_some_and(|state| state.rules.iter().any(|rule| matches!(rule.when, v2::RuleTrigger::OnDeath {})))
                    && let Some(death) = rules::DeathReceipt::capture(self, dead)
                {
                    self.queue_rule_event(
                        dead,
                        None,
                        v2::RuleEvent::Death,
                        rules::RuleReceipts {
                            death: Some(death),
                            ..Default::default()
                        },
                    );
                }
                self.abandon_personal_player(slot);
                self.abandon_quick_defuse_player(slot);
                self.public_properties.observe_weapon_event(
                    slot,
                    self.controller.enabled(),
                    &self.players,
                    self.controller.generation(),
                    &mut self.rng,
                );
                self.forget_boss_battle_entrant(slot);
                self.record_carrier_chicken_death(slot);
                self.observe_c4_revenge_death(slot, attacker);
                self.observe_chicken_death(slot, attacker);
                self.stasis_death_event(slot, attacker);
                if let Some(identity) = self.players.identity(slot) {
                    self.retire_boss_evolution(identity);
                    self.boss_battle_eliminate(identity);
                }
                if !punishment && !parry_return {
                    self.boss_evolution_kill(slot, attacker);
                }
                if !punishment {
                    self.count_teamkill(slot, attacker);
                }
                self.forget_teamkill(slot);
                let chicken_weapon = self.take_chicken_blast_kill_weapon(slot, attacker);
                if let Some(identity) = self.players.identity(slot) {
                    self.clear_chicken_life(identity);
                }
                self.ordinary_chickens.cancel_purchase(slot, &mut self.engine_actions);
                self.combat.native_self_damage_shots.remove(&slot);
                self.projectiles
                    .retire_player(slot, self.players.identity(slot).map(|player| player.pawn_handle));
                if self.diagnostics() && self.demands("headshots") {
                    logging::event(
                        LogLevel::Debug,
                        "damage",
                        &format!(
                            "event=headshot_death victim={slot} attacker={attacker} weapon={} headshot={}",
                            s2sdk::GetEventString(event, &Str::from_str("weapon")),
                            s2sdk::GetEventBool(event, &Str::from_str("headshot"))
                        ),
                    );
                }
                if !punishment && !parry_return {
                    let dead = LivePlayer::resolve_present(slot);
                    if let Some(killer) = LivePlayer::resolve(attacker).filter(|_| attacker != slot) {
                        let kill_actions = self.life_state(killer.slot).into_iter().flat_map(|state| {
                            state
                                .rules
                                .iter()
                                .filter(|rule| matches!(rule.when, v2::RuleTrigger::OnKill { .. }))
                                .flat_map(|rule| rule.iter_actions())
                        });
                        let needs_weapon = kill_actions.clone().any(|action| {
                            matches!(
                                action,
                                v2::RuleAction::GrantLoadout {
                                    mode: v2::GrantLoadoutMode::UpgradeOne,
                                    ..
                                } | v2::RuleAction::DisarmOrSwitchWeapon { .. }
                            )
                        });
                        let needs_corpse = kill_actions
                            .into_iter()
                            .any(|action| matches!(action, v2::RuleAction::WorldChicken { .. }));
                        let source = needs_weapon
                            .then(|| {
                                chicken_weapon
                                    .map(|source| FiredWeapon {
                                        handle: source.handle,
                                        classname: source.classname,
                                        item_definition: source.item_definition,
                                    })
                                    .or_else(|| {
                                        let attacker = self.players.identity(attacker)?;
                                        let name = s2sdk::GetEventString(event, &Str::from_str("weapon"));
                                        let source = event_weapon_snapshot(killer, attacker, name.as_str())?;
                                        Some(FiredWeapon {
                                            handle: source.handle,
                                            classname: source.classname,
                                            item_definition: source.item_definition,
                                        })
                                    })
                            })
                            .flatten();
                        self.queue_rule_event(
                            killer,
                            dead,
                            v2::RuleEvent::Kill,
                            rules::RuleReceipts {
                                fired: source.as_ref(),
                                death: dead.filter(|_| needs_corpse).and_then(|dead| rules::DeathReceipt::capture(self, dead)),
                                ..Default::default()
                            },
                        );
                    }
                }
                if !punishment
                    && self.controller.phase() == Phase::Running
                    && let Some(game) = self.team_match.as_mut()
                    && attacker >= 0
                    && slot >= 0
                    && s2sdk::IsClientInGame(attacker)
                    && s2sdk::IsClientInGame(slot)
                    && game.record_kill(
                        s2sdk::GetGameTime(),
                        s2sdk::GetClientTeam(attacker) as i32,
                        s2sdk::GetClientTeam(slot) as i32,
                        attacker != slot,
                    )
                {
                    logging::event(
                        LogLevel::Debug,
                        "team_match",
                        &format!("event=team_score t={} ct={}", game.scores()[0], game.scores()[1]),
                    );
                }
                self.announce_suicide_interruption(slot);
                if let Err(error) = self.suicides.forget(slot) {
                    self.handle_fault(Fault::mechanism(Mechanism::Suicide, error).context("suicide death cleanup"));
                }
                self.track_player_death(slot);
                self.devour_player_died(slot);
                self.team_conversion_player_died(slot);
                self.pending_takeovers.retain(|pending| pending.slot != slot);
                self.respawning.cancel_round_respawn(slot);
                self.combat.remove_life(slot);
                self.equipment_lifecycle.cancel_player(slot);
                self.retire_effect(slot);
                self.pending.retain(|(task, _, _)| task.player.slot != slot);
                if let Some(respawn) = respawn {
                    self.queue_respawn(slot, respawn);
                }
            }
            "player_blind" => {
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                crate::sounds::play("funrounds.flavor.player_blind", slot);
                self.queue_long_flash(slot, event);
            }
            "player_hurt" => {
                let victim = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                let attacker = s2sdk::GetEventPlayerSlot(event, &Str::from_str("attacker"));
                let weapon = s2sdk::GetEventString(event, &Str::from_str("weapon")).to_string();
                let health_damage = s2sdk::GetEventInt(event, &Str::from_str("dmg_health"));
                let armor_damage = s2sdk::GetEventInt(event, &Str::from_str("dmg_armor"));
                self.settle_recipe_hurt(event, victim, attacker);
                if health_damage > 0 || armor_damage > 0 {
                    self.observe_personal_hit(attacker, victim);
                }
                if (health_damage > 0 || armor_damage > 0)
                    && let Some(player) = LivePlayer::resolve(victim)
                    && self.controllers.get(&victim) == Some(&player.controller_handle)
                    && let Err(error) = self.interrupt_movement_for_impulse(player)
                {
                    self.handle_fault(error.context("received damage interrupted temporary movement"));
                }
                if health_damage > 0 || armor_damage > 0 {
                    self.stasis_hurt(victim);
                    self.record_regeneration_combat(victim);
                }
                if self.diagnostics()
                    && self.controller.current_mode().is_some_and(|mode| {
                        self.demands("lifesteal")
                            || matches!(mode.world.self_damage, Some(SelfDamage::MissPenalty))
                            || self.demands("headshots")
                            || (mode.world.win_condition == funrounds_core::WinCondition::TeamDeathmatch)
                    })
                {
                    logging::event(
                        LogLevel::Debug,
                        "damage",
                        &format!(
                            "event=headshot_hurt victim={victim} attacker={attacker} weapon={} dmg_health={} dmg_armor={} health={} armor={} hitgroup={}",
                            weapon,
                            s2sdk::GetEventInt(event, &Str::from_str("dmg_health")),
                            s2sdk::GetEventInt(event, &Str::from_str("dmg_armor")),
                            s2sdk::GetEventInt(event, &Str::from_str("health")),
                            s2sdk::GetEventInt(event, &Str::from_str("armor")),
                            s2sdk::GetEventInt(event, &Str::from_str("hitgroup"))
                        ),
                    );
                }
                self.suicide_hurt(event, victim, attacker);
                let healed = match crate::damage::internal_damage_hurt(victim, attacker) {
                    Ok(true) => None,
                    Ok(false) => self.lifesteal(event, attacker, victim),
                    Err(error) => {
                        self.handle_fault(error);
                        None
                    }
                };
                let random_healed = self.settle_random_heal(victim, attacker, event);
                self.refresh_classic(Some(&[victim, random_healed.or(healed).unwrap_or(-1)]));
            }
            "player_connect_full" => {
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                self.connect(slot);
                if self.controller.phase() == Phase::Warmup {
                    if let Some(player) = LivePlayer::resolve(slot) {
                        if self.warmup_loadout_needed(player) {
                            self.spawn(slot, s2sdk::GetGameTickCount(), true);
                        }
                    } else if let Some(respawn) = self.respawn_settings(slot) {
                        self.queue_respawn(slot, respawn);
                    }
                }
            }
            "bot_takeover" => {
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                self.cancel_fire_rate(slot);
                if self.fire_rate_factor(slot).is_some()
                    && let Some(player) = LivePlayer::resolve_present(slot)
                {
                    self.yield_fire_rate_weapon(s2sdk::GetClientActiveWeapon(player.slot));
                }
                if self.chrono.has_stasis_state()
                    && let Some(player) = LivePlayer::resolve_present(slot).filter(|player| player.pawn_controller().is_some())
                    && let Err(fault) = self.release_stasis_render_pawn(player.pawn_handle)
                {
                    self.record_fault(fault);
                }
                self.devour_player_left(slot, true, true);
                self.queue_bot_takeover(slot);
            }
            "player_team" => {
                let slot = s2sdk::GetEventPlayerSlot(event, &Str::from_str("userid"));
                let previous = s2sdk::GetEventInt(event, &Str::from_str("oldteam"));
                let next = s2sdk::GetEventInt(event, &Str::from_str("team"));
                if previous == next {
                    return;
                }
                self.abandon_personal_player(slot);
                self.forget_personal_grants(slot);
                self.abandon_quick_defuse_player(slot);
                if self.owns_team_conversion_event(slot, previous, next) {
                    return;
                }
                self.team_conversions.relinquish(slot);
                self.rewind.forget(slot);
                self.rules.forget_life(slot);
                self.recipe_hurt.forget(slot);
                if self.owns_boss_team_event(slot, previous, next) {
                    return;
                }
                self.forget_boss_battle_entrant(slot);
                self.relinquish_boss_team(slot);
                self.death_explosives.forget(slot);
                self.forget_teamkill(slot);
                if let Some(identity) = self.players.identity(slot) {
                    self.retire_boss_evolution(identity);
                    self.boss_battle_eliminate(identity);
                    self.clear_chicken_life(identity);
                }
                self.ordinary_chickens.cancel_purchase(slot, &mut self.engine_actions);
                self.combat.forget_player(slot);
                self.pending_takeovers.retain(|pending| pending.slot != slot);
                if let Err(error) = self.suicides.forget(slot) {
                    self.handle_fault(Fault::mechanism(Mechanism::Suicide, error).context("suicide team-change cleanup"));
                }
                // SwitchClientTeam can keep the living pawn and emit no player_spawn.
                let retains_live_pawn =
                    matches!((previous, next), (2, 3) | (3, 2)) && LivePlayer::resolve(slot).is_some_and(|live| self.combat_task(live).is_some());
                self.players.change_team(slot, retains_live_pawn);
                self.equipment_lifecycle.cancel_player(slot);
                if retains_live_pawn && let Some(player) = self.players.identity(slot) {
                    self.equipment_lifecycle.abort_birth(PlayerTask {
                        player,
                        round: self.controller.generation(),
                    });
                }
                self.pending.retain(|(task, ..)| task.player.slot != slot);
                self.devour_player_left(slot, retains_live_pawn, true);
                self.retire_effect(slot);
                self.respawning.cancel_player_respawns(slot);
            }
            _ => {}
        }
    }
}
