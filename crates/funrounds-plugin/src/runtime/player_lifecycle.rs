// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;

impl Runtime {
    pub(super) fn queue_rule_weapon_upgrade(&mut self, task: PlayerTask, plan: v2::WeaponsPlan, fired: Option<&FiredWeapon>, on_kill: bool) {
        let Some(player) = LivePlayer::resolve(task.player.slot) else { return };
        let Some(effect) = self.effects.get(&player.slot).filter(|effect| effect.identity == task.player) else {
            return;
        };
        if self.combat_task(player) != Some(task) {
            return;
        }
        let target = rule_upgrade_target(effect, player, fired, on_kill);
        if let Some(target) = target {
            self.engine_actions.push(EngineAction::Upgrade(task, player, Some(target), plan));
        }
    }

    pub(super) fn queue_rule_loadout_plan(&mut self, task: PlayerTask, plan: v2::WeaponsPlan) {
        let Some(player) = LivePlayer::resolve(task.player.slot) else { return };
        if self.combat_task(player) != Some(task) {
            return;
        }
        let equipment = self.sample_player_weapons(task, &plan);
        if !equipment.is_empty() {
            self.engine_actions.push(EngineAction::RuleLoadout(task, player, equipment));
        }
    }

    pub(super) fn restore_chicken_body_on_spawn(&mut self, pawn: i32) -> Option<()> {
        if let Err(fault) = self.death_presentation.restore_bodies(|handle| handle == pawn) {
            self.handle_fault(fault);
            None
        } else {
            Some(())
        }
    }

    pub(super) fn prepare_birth(&mut self, task: PlayerTask) {
        let slot = task.player.slot;
        if self.birth_layers.get(&slot).is_some_and(|(expected, _, _)| *expected == task) {
            return;
        }
        let Some(mode) = self.controller.current_mode() else { return };
        let team = s2sdk::GetClientTeam(slot);
        if !matches!(team, s2sdk::CSTeam::T | s2sdk::CSTeam::CT) {
            return;
        }
        let mut layers = player_overlay::LifeLayers::sample(mode, team == s2sdk::CSTeam::T, &mut self.rng);
        let world = self.mutators.as_ref().map_or(&[][..], mutators::State::player_layers);
        let state = layers.resolve(world, &mut self.rng);
        let life = v2::CombatLife::from_v2(&state, s2sdk::GetGameTime());
        if state.mechanisms.healthshot.is_some() || self.controller.config().is_some_and(|config| config.chicken.is_some()) {
            self.chickens.observe_life(task, life.attributes().health);
        }
        self.combat.lives.insert(slot, (task, life));
        self.birth_layers.insert(slot, (task, layers, state));
    }

    pub(super) fn spawn(&mut self, slot: i32, tick: i32, apply_effects: bool) {
        self.abandon_quick_defuse_player(slot);
        if slot < 0 || tick < 0 || !s2sdk::IsClientInGame(slot) {
            return;
        }
        self.connect(slot);
        let controller = s2sdk::PlayerSlotToEntHandle(slot);
        if !s2sdk::IsValidEntHandle(controller) {
            return;
        }
        let previous = self.players.identity(slot).or_else(|| self.players.pending_identity(slot));
        let live = LivePlayer::resolve(slot);
        let pawn = if let Some(player) = live {
            if self.restore_chicken_body_on_spawn(player.pawn_handle).is_none() {
                return;
            }
            player.pawn_handle as u32
        } else {
            u32::MAX
        };
        self.players.spawn(slot, tick as u64, pawn);
        let identity = self.players.identity(slot).or_else(|| self.players.pending_identity(slot));
        if previous != identity {
            self.forget_boss_battle_entrant(slot);
            self.death_explosives.spawned(slot, identity, &self.players);
            if let Some(previous) = previous {
                self.clear_chicken_life(previous);
            }
            self.ordinary_chickens.forget_input(slot);
            self.healthshot.cancel_purchase(slot, &mut self.engine_actions);
            self.ordinary_chickens.cancel_purchase(slot, &mut self.engine_actions);
            self.respawning.cancel_round_respawn(slot);
            self.birth_layers.remove(&slot);
            self.combat.cancel_spawn_work(slot);
            self.suicides.discard_life(slot);
            self.equipment_lifecycle.cancel_player(slot);
            self.retire_effect(slot);
            self.pending.retain(|(task, _, _)| task.player.slot != slot);
        }
        if let Some(player) = live
            && let Some(identity) = self.players.identity(slot)
            && identity.pawn_handle == player.pawn_handle as u32
        {
            self.bind_personal_death_spot(identity, player);
        }
        if apply_effects
            && self.controller.phase() != Phase::Idle
            && let Some(identity) = identity
        {
            self.prepare_birth(PlayerTask {
                player: identity,
                round: self.controller.generation(),
            });
            self.queue(identity, tick, PendingAction::Loadout);
        }
        if !apply_effects
            && self.classic_round()
            && self.demands("healthshot")
            && let Some(player) = identity
        {
            self.prepare_birth(PlayerTask {
                player,
                round: self.controller.generation(),
            });
        }
        if let Some(identity) = identity.filter(|_| {
            (tracks_chicken_life(self.controller.phase()) && self.controller.config().is_some_and(|config| config.chicken.is_some()))
                || self
                    .birth_layers
                    .get(&slot)
                    .is_some_and(|(task, _, state)| task.round == self.controller.generation() && state.mechanisms.healthshot.is_some())
        }) {
            let task = PlayerTask {
                player: identity,
                round: self.controller.generation(),
            };
            // Loadout writes happen on a later tick; the engine may still report the old HP.
            let base_health = self
                .combat
                .lives
                .get(&slot)
                .filter(|(expected, _)| *expected == task)
                .map_or_else(|| s2sdk::GetClientHealth(slot), |(_, life)| life.attributes().health);
            if base_health > 0 {
                self.chickens.observe_life(task, base_health);
            } else {
                self.chickens.clear_slot(slot);
            }
        } else {
            self.chickens.clear_slot(slot);
        }
    }

    pub(super) fn connect(&mut self, slot: i32) {
        if slot < 0 || slot >= s2sdk::GetMaxClients() || !s2sdk::IsClientInGame(slot) {
            return;
        }
        let controller = s2sdk::PlayerSlotToEntHandle(slot);
        if !s2sdk::IsValidEntHandle(controller) || self.controllers.get(&slot) == Some(&controller) {
            return;
        }
        self.forget_player(slot);
        self.controllers.insert(slot, controller);
        self.players.connect(slot);
        if self.classic_enabled()
            && !s2sdk::IsFakeClient(slot)
            && let Some(identity) = self.players.connection_identity(slot)
        {
            self.welcomes.push((identity, s2sdk::GetGameTime() + 15.0));
        }
    }

    pub(super) fn queue_bot_takeover(&mut self, slot: i32) {
        if !self.team_conversions.is_clean() {
            let pawn = LivePlayer::resolve_present(slot).map(|player| player.pawn_handle);
            self.team_conversions.takeover(slot, pawn);
        }
        if slot < 0 || slot >= s2sdk::GetMaxClients() || !s2sdk::IsClientInGame(slot) {
            return;
        }
        self.connect(slot);
        let controller_handle = s2sdk::PlayerSlotToEntHandle(slot);
        if !s2sdk::IsValidEntHandle(controller_handle) || self.controllers.get(&slot) != Some(&controller_handle) {
            return;
        }
        let Some(expected) = self.players.connection_identity(slot) else {
            return;
        };
        let event_tick = s2sdk::GetGameTickCount();
        if event_tick < 0 {
            return;
        }
        self.pending_takeovers.retain(|pending| pending.slot != slot);
        self.pending_takeovers.push(PendingTakeover {
            rollback_only: !self.controller.enabled(),
            slot,
            controller_handle,
            expected,
            round: self.controller.generation(),
            event_tick,
        });
    }

    pub(super) fn retain_takeover_rollbacks(&mut self) {
        self.pending_takeovers.retain_mut(|takeover| {
            takeover.rollback_only = true;
            self.retired_effects.iter().any(|effect| takeover.covers_aborted_birth(effect))
        });
    }

    pub(super) fn takeover_current(&self, takeover: PendingTakeover) -> bool {
        (takeover.rollback_only || takeover.round == self.controller.generation())
            && self.controllers.get(&takeover.slot) == Some(&takeover.controller_handle)
            && s2sdk::PlayerSlotToEntHandle(takeover.slot) == takeover.controller_handle
            && self.players.connection_identity(takeover.slot) == Some(takeover.expected)
    }

    pub(super) fn rebind_aborted_births(&mut self, takeover: PendingTakeover, player: LivePlayer, task: PlayerTask) {
        for effect in &mut self.retired_effects {
            if !takeover.covers_aborted_birth(effect) {
                continue;
            }
            // A rollback-only event may arrive after disable advances the generation.
            // Keep the receipt's birth round; the verified pawn binds it to the new controller.
            if effect.rebind_aborted_birth_pawn(player, PlayerTask { round: effect.round, ..task }) && !takeover.rollback_only {
                self.equipment_lifecycle.abort_birth(task);
            }
        }
    }

    pub(super) fn apply_pending_takeovers(&mut self, tick: i32) {
        let pending = std::mem::take(&mut self.pending_takeovers);
        for takeover in pending {
            if !self.takeover_current(takeover) {
                continue;
            }
            if tick <= takeover.event_tick {
                self.pending_takeovers.push(takeover);
                continue;
            }
            let player = LivePlayer::resolve(takeover.slot).filter(|player| {
                player.controller_handle == takeover.controller_handle && player.pawn_controller() == Some(takeover.controller_handle)
            });
            let Some(player) = player else {
                self.pending_takeovers.push(takeover);
                continue;
            };
            let Some(identity) = self.players.takeover_identity(takeover.expected, player.pawn_handle as u32) else {
                continue;
            };
            let task = PlayerTask {
                player: identity,
                round: takeover.round,
            };
            self.public_properties.rebind_grant_body_scale(task);
            if takeover.rollback_only {
                if self
                    .retired_effects
                    .iter()
                    .any(|effect| takeover.covers_aborted_birth(effect) && effect.identity.pawn_handle == identity.pawn_handle)
                    && self.players.takeover(takeover.expected, player.pawn_handle as u32) == Some(identity)
                {
                    self.rebind_aborted_births(takeover, player, task);
                }
                continue;
            }
            self.cancel_grapple_player(takeover.slot);
            let mut owners = self.tracked_pawn_owners(player.pawn_handle as u32);
            owners.sort_unstable();
            let effect_sources = owners
                .iter()
                .copied()
                .filter(|slot| {
                    self.effects.get(slot).is_some_and(|effect| {
                        effect.round == takeover.round
                            && effect.identity.pawn_handle == player.pawn_handle as u32
                            && self.players.identity(effect.identity.slot) == Some(effect.identity)
                    })
                })
                .collect::<Vec<_>>();
            let suicide_sources = owners
                .iter()
                .copied()
                .filter(|slot| {
                    let entry_owns_pawn = self.suicides.entries.get(slot).is_some_and(|entry| {
                        entry.task.round == takeover.round
                            && entry.task.player.pawn_handle == player.pawn_handle as u32
                            && entry.player.pawn_handle as u32 == player.pawn_handle as u32
                            && self.players.identity(entry.task.player.slot) == Some(entry.task.player)
                    });
                    let pending_finish_owns_pawn = self.suicides.pending.iter().any(|action| {
                        matches!(
                            action,
                            crate::suicide::Action::Finish {
                                task: queued,
                                player: queued_player,
                                after_round_end: true,
                                ..
                            } if queued.player.slot == *slot
                                && queued.player.pawn_handle == player.pawn_handle as u32
                                && queued_player.slot == *slot
                                && queued_player.pawn_handle == player.pawn_handle
                                && self.players.identity(queued.player.slot) == Some(queued.player)
                        )
                    });
                    entry_owns_pawn || pending_finish_owns_pawn
                })
                .collect::<Vec<_>>();
            let previous_target_pawn = self.players.identity(takeover.slot).map(|current| current.pawn_handle);
            let mut failures = Vec::new();
            let mut retired = Vec::new();
            let takeover_context = format!(
                "slot={} pawn={} controller={}",
                takeover.slot, player.pawn_handle, player.controller_handle
            );
            let suicide_source = match self.suicides.takeover(&suicide_sources, player, task) {
                Ok(source) => source,
                Err(error) => {
                    failures.push(Fault::operation("bot_takeover.suicide", error).context(&takeover_context));
                    failures.extend(
                        self.suicides
                            .retire_takeover(&suicide_sources, player, takeover.round)
                            .into_iter()
                            .map(|error| Fault::mechanism(Mechanism::Suicide, error).context("bot takeover cleanup")),
                    );
                    None
                }
            };
            let effect_source = effect_sources
                .iter()
                .copied()
                .find(|slot| *slot == takeover.slot)
                .or_else(|| effect_sources.first().copied());
            let committed_birth = effect_source.is_some_and(|slot| {
                self.equipment_lifecycle.birth_committed(PlayerTask {
                    player: self.effects[&slot].identity,
                    round: takeover.round,
                })
            });
            let resume_overlay_loadout = effect_source.is_some_and(|slot| {
                let effect = &self.effects[&slot];
                self.equipment_lifecycle
                    .overlay_request(PlayerTask {
                        player: effect.identity,
                        round: takeover.round,
                    })
                    .is_some()
            });
            self.cancel_takeover_work(&owners, previous_target_pawn, task, player, suicide_source);
            if self.effects.get(&takeover.slot).is_some_and(|effect| {
                effect.identity.pawn_handle != player.pawn_handle as u32 || self.players.identity(effect.identity.slot) != Some(effect.identity)
            }) && let Some(mut effect) = self.effects.remove(&takeover.slot)
            {
                self.public_properties.release_body_scale(effect.identity);
                if let Err(error) = effect.restore_retired_state(&mut self.equipment_lifecycle) {
                    failures.push(error.context(format!("effect restoration deferred for slot={}", takeover.slot)));
                    retired.push((takeover.slot, effect));
                } else if !effect.recovery_complete() {
                    retired.push((takeover.slot, effect));
                }
            }

            let mut previous_effect_owner = None;
            if let Some(source) = effect_source
                && let Some(mut effect) = self.effects.remove(&source)
            {
                let previous_identity = effect.identity;
                previous_effect_owner = Some(PlayerTask {
                    player: previous_identity,
                    round: takeover.round,
                });
                let transfer = self.controller.current_mode().map_or_else(
                    || Err(Fault::operation("bot_takeover.effect", "active pawn effect has no current mode")),
                    |_| effect.takeover(player, identity, takeover.round),
                );
                match transfer {
                    Ok(()) => {
                        if let Err(error) = effect.release_movement_hold() {
                            failures.push(error.context(&takeover_context));
                        }
                        if self
                            .personal_grants
                            .native_dirty
                            .remove(&source)
                            .is_some_and(|dirty| dirty.player == previous_identity)
                        {
                            self.personal_grants.native_dirty.insert(takeover.slot, task);
                        }
                        self.effects.insert(takeover.slot, effect);
                    }
                    Err(error) => {
                        let error = if error.scope == Scope::Global {
                            error
                        } else {
                            Fault::operation("bot_takeover.effect", error.to_string())
                        };
                        failures.push(error.context(format!("{takeover_context} source_slot={source}")));
                        self.public_properties.release_body_scale(task.player);
                        retired.push((source, effect));
                    }
                }
            }
            for source in effect_sources.into_iter().filter(|source| Some(*source) != effect_source) {
                failures.push(Fault::operation(
                    "bot_takeover.effect",
                    format!("{takeover_context} source_slot={source}: duplicate effect owner was retired"),
                ));
                if let Some(effect) = self.effects.remove(&source) {
                    retired.push((source, effect));
                }
            }

            self.combat.takeover(&owners, task, &self.players);
            let armed = self.death_explosives.takeover(&owners, task, &self.players);

            if self.players.takeover(takeover.expected, player.pawn_handle as u32) != Some(identity) {
                failures
                    .push(Fault::operation("bot_takeover.identity", "player identity changed while applying takeover").context(&takeover_context));
                if let Some(effect) = self.effects.remove(&takeover.slot) {
                    retired.push((takeover.slot, effect));
                }
                self.engine_actions.retain_mut(|action| match action {
                    EngineAction::Suicide(action) => !matches!(action, suicide::Action::SelfDestruct(action) if action.task() == task),
                    _ => true,
                });
                failures.extend(
                    self.suicides
                        .retire_takeover(&suicide_sources, player, takeover.round)
                        .into_iter()
                        .map(|error| Fault::mechanism(Mechanism::Suicide, error).context("bot takeover cleanup")),
                );
            } else {
                self.rebind_aborted_births(takeover, player, task);
                if committed_birth && self.effects.contains_key(&takeover.slot) {
                    self.equipment_lifecycle.commit_birth(task);
                }
                for &slot in &owners {
                    if slot != takeover.slot {
                        self.birth_layers.remove(&slot);
                    }
                }
                let now = s2sdk::GetGameTime();
                self.reconcile_personal_takeover(&owners, task, previous_effect_owner);
                self.rebind_boss_evolution(previous_effect_owner, task);
                if let Err(fault) = self.revoke_takeover_overlays(task, now, resume_overlay_loadout) {
                    failures.push(fault);
                }
                if armed {
                    self.say(takeover.slot, "death_explosion.armed", &[]);
                }
                self.chickens.takeover_pawn(task);
                self.afterburns.takeover_pawn(task, player);
                self.takeover_composed(task, player);
                self.takeover_trampoline(&owners, task.player);
                self.chrono.takeover(task, player);
            }
            for (slot, mut effect) in retired {
                self.public_properties.release_body_scale(effect.identity);
                match effect.restore_retired_state(&mut self.equipment_lifecycle) {
                    Ok(()) if !effect.recovery_complete() => self.retired_effects.push(effect),
                    Ok(()) => {}
                    Err(error) => {
                        self.retired_effects.push(effect);
                        failures.push(error.context(format!("effect restoration deferred for slot={slot}")));
                    }
                }
            }
            for error in failures {
                self.handle_fault(error);
            }
        }
    }

    pub(super) fn tracked_pawn_owners(&self, pawn_handle: u32) -> Vec<i32> {
        self.players.pawn_owners(pawn_handle)
    }

    pub(super) fn cancel_takeover_work(
        &mut self,
        owners: &[i32],
        previous_target_pawn: Option<u32>,
        takeover_task: PlayerTask,
        takeover_player: LivePlayer,
        suicide_source: Option<i32>,
    ) {
        let target = takeover_task.player.slot;
        let pawn = takeover_task.player.pawn_handle;
        if let Err(fault) = self.weapon_charge.release_pawn(pawn as i32) {
            self.record_fault(fault);
        }
        if let Err(fault) = self.weapon_charge.release_slot(target) {
            self.record_fault(fault);
        }
        if let Err(fault) = self.release_stasis_render_pawn(pawn as i32) {
            self.record_fault(fault);
        }
        if let Some(previous) = previous_target_pawn.filter(|previous| *previous != pawn)
            && let Err(fault) = self.release_stasis_render_pawn(previous as i32)
        {
            self.record_fault(fault);
        }
        let mut slots = owners.to_vec();
        slots.push(target);
        slots.sort_unstable();
        slots.dedup();
        for &slot in &slots {
            self.cancel_fire_rate(slot);
            self.assist.forget_slot(slot);
            self.rewind.forget(slot);
            self.rules.forget_life(slot);
            self.recipe_hurt.forget(slot);
        }
        self.knife_strikes.retain(|_, lease| !slots.iter().any(|slot| lease.involves(*slot)));
        self.takeover_teamkills(&slots, takeover_task, takeover_player);
        self.takeover_shockwave_targets(&slots, takeover_task);
        self.combat.cancel_actions_for(&slots);
        let mut pending = std::mem::take(&mut self.pending);
        pending.retain(|(task, _, action)| {
            if slots.contains(&task.player.slot) {
                self.cancel_pending(*action);
                false
            } else {
                true
            }
        });
        self.pending = pending;
        self.impacts
            .retain(|impact| !slots.contains(&impact.task.player.slot) && !slots.contains(&impact.victim_task.player.slot));
        self.respawning.cancel_slots(&slots);
        self.ordinary_chickens.cancel_purchases_for_slots(&slots);
        self.healthshot.cancel_purchases_for_slots(&slots);
        self.engine_actions.retain_mut(|action| match action {
            EngineAction::Composed(action) => !slots.contains(&action.task().player.slot),
            EngineAction::Shooting(action) => !action.involves(&slots),
            EngineAction::Stasis(finish) => !finish.involves(&slots),
            EngineAction::Devour(devour::Action::Capture { devourer, victim }) => {
                !slots.contains(&devourer.player.slot) && !slots.contains(&victim.player.slot)
            }
            EngineAction::Devour(devour::Action::Digest(action)) => {
                !slots.contains(&action.devourer.player.slot) && !slots.contains(&action.victim.player.slot)
            }
            EngineAction::Rules(action) => {
                !slots.contains(&action.task.player.slot) && action.target.is_none_or(|task| !slots.contains(&task.player.slot))
            }
            EngineAction::RuleLoadout(task, ..) => !slots.contains(&task.player.slot),
            // The executor releases the prepared leases if this life changed.
            EngineAction::Proximity(action) => !action.involves(&slots),
            EngineAction::GrenadeGuidance(action) => !action.involves(&slots),
            EngineAction::GrenadeGuidanceFuseRestore(..) => true,
            EngineAction::Grapple(grapple::Action::Acquire { task, .. } | grapple::Action::Pull { task, .. }) => !slots.contains(&task.player.slot),
            EngineAction::Grapple(grapple::Action::RemoveBeam { .. }) => true,
            EngineAction::Shockwave(action) => !action.involves(&slots),
            EngineAction::RandomGrenadeFuse(_) | EngineAction::RandomFuseRelease(_) => true,
            EngineAction::Teamkill(action) => !action.involves(&slots),
            EngineAction::Rollback(task, _)
            | EngineAction::Loadout(task, _, _)
            | EngineAction::OverlayLoadout(task, _, _)
            | EngineAction::SettleLoadout(task, _, _)
            | EngineAction::Upgrade(task, ..)
            | EngineAction::Presentation(task, _) => !slots.contains(&task.player.slot),
            EngineAction::Chicken(action) => !action.involves(&slots),
            EngineAction::Healthshot(action) => !action.involves(&slots),
            EngineAction::Afterburn(action) => !action.involves(&slots),
            EngineAction::Respawn(action) => !action.involves(&slots),
            EngineAction::Suicide(action) => action.retain_for_takeover(&slots, suicide_source, takeover_task, takeover_player),
            EngineAction::PotatoMine(blast) => !slots.contains(&blast.source.slot),
            EngineAction::GrenadeLauncher(shot) => !slots.contains(&shot.task.player.slot),
            EngineAction::WeaponChargeFeedback(action) => !action.involves(&slots),
            EngineAction::KnifeParry(action) => !action.involves(&slots),
            EngineAction::Combat(action) => !action.involves(&slots),
            EngineAction::ChainDamage(hit) => !hit.involves(&slots),
            EngineAction::ProjectileImpact(impact) => !slots.contains(&impact.task.player.slot) && !slots.contains(&impact.victim_task.player.slot),
            EngineAction::Projectile(action) => match action.kind {
                crate::projectiles::ActionKind::SpawnKnife { task, .. } => !slots.contains(&task.player.slot),
                crate::projectiles::ActionKind::Remove { .. } => true,
            },
            EngineAction::HostageRescue(action) => !slots.contains(&action.task.player.slot),
            EngineAction::Equipment(equipment::Action::Refill(refill)) => !slots.contains(&refill.task.player.slot),
            EngineAction::GroundKnives(batch) => !slots.contains(&batch.task.player.slot),
            EngineAction::GrenadeRain(action) => !slots.contains(&action.task.player.slot),
            EngineAction::Equipment(equipment::Action::Remove { .. })
            | EngineAction::Bomb(_)
            | EngineAction::EndRound(_, _)
            | EngineAction::FootballGoal(_, _)
            | EngineAction::Football(_)
            | EngineAction::WoodBuild(..)
            | EngineAction::Hud(_) => true,
        });
        for slot in slots {
            self.equipment_lifecycle.cancel_player(slot);
            let owned_pawn = if slot == target {
                previous_target_pawn.or(Some(pawn))
            } else {
                Some(pawn)
            };
            self.projectiles.retire_player(slot, owned_pawn);
        }
    }

    pub(super) fn queue(&mut self, player: PlayerIdentity, tick: i32, action: PendingAction) {
        let task = PlayerTask {
            player,
            round: self.controller.generation(),
        };
        if !self.pending.iter().any(|(pending, _, queued)| *pending == task && *queued == action) {
            self.pending.push((task, tick, action));
        }
    }

    pub(super) fn forget_player(&mut self, slot: i32) {
        self.abandon_personal_player(slot);
        self.forget_personal_grants(slot);
        self.abandon_quick_defuse_player(slot);
        self.forget_boss_battle_entrant(slot);
        self.team_conversions.relinquish(slot);
        self.team_conversions.changed_life(slot);
        self.rewind.forget(slot);
        self.devour_player_left(slot, false, true);
        self.rules.forget(slot);
        self.recipe_hurt.forget(slot);
        self.assist.forget_slot(slot);
        if let Err(fault) = self.weapon_charge.release_slot(slot) {
            self.record_fault(fault);
        }
        if let Some(identity) = self.players.identity(slot) {
            if let Err(fault) = self.release_stasis_render_pawn(identity.pawn_handle as i32) {
                self.record_fault(fault);
            }
            self.retire_boss_evolution(identity);
            self.boss_battle_eliminate(identity);
        }
        self.death_explosives.forget(slot);
        self.clear_region_player_life(slot);
        self.forget_teamkill(slot);
        self.ordinary_chickens.clear_pending_chicken_blast_for_slot(slot);
        if let Some(identity) = self.players.identity(slot) {
            self.clear_composed_life(identity);
            self.afterburns.clear_life(PlayerTask {
                round: self.controller.generation(),
                player: identity,
            });
        }
        self.ordinary_chickens.cancel_purchase(slot, &mut self.engine_actions);
        self.healthshot.cancel_purchase(slot, &mut self.engine_actions);
        self.chickens.clear_slot(slot);
        self.ordinary_chickens.forget_input(slot);
        self.combat.forget_player(slot);
        self.pending_takeovers.retain(|pending| pending.slot != slot);
        if let Err(error) = self.suicides.forget(slot) {
            self.handle_fault(Fault::mechanism(Mechanism::Suicide, error).context("suicide disconnect cleanup"));
        }
        self.equipment_lifecycle.cancel_player(slot);
        self.projectiles
            .retire_player(slot, self.players.identity(slot).map(|player| player.pawn_handle));
        self.retire_effect(slot);
        self.players.disconnect(slot);
        self.controllers.remove(&slot);
        if let Some(preferences) = self.preferences.as_mut() {
            preferences.forget(slot);
        }
        self.welcomes.retain(|(identity, _)| identity.slot != slot);
        self.pending.retain(|(task, _, _)| task.player.slot != slot);
        self.respawning.cancel_player_respawns(slot);
    }

    pub(super) fn retire_effect(&mut self, slot: i32) {
        self.personal_grants.native_dirty.remove(&slot);
        if let Some(effect) = self.effects.get(&slot) {
            self.public_properties.release_body_scale(effect.identity);
        }
        self.knife_strikes.retain(|_, lease| !lease.involves(slot));
        self.cancel_grapple_player(slot);
        self.night_vision.remove_player(slot);
        if let Err(error) = self.identification.remove_player(slot) {
            self.record_fault(error);
        }
        if let Err(error) = self.ghost.remove_player(slot) {
            self.handle_fault(error);
        }
        if let Err(error) = self.silhouette_glow.remove_player(slot) {
            self.handle_fault(error);
        }
        let has_pending_loadout = self.effects.get(&slot).is_some_and(Effect::has_pending_loadout);
        if has_pending_loadout && self.controller.current_mode().is_some_and(|mode| mode.world.c4_count.is_some()) {
            self.suicides.c4_assigned = false;
            self.engine_actions
                .retain(|action| !matches!(action, EngineAction::Suicide(suicide::Action::GrantC4(task, _)) if task.player.slot == slot));
        }
        let Some(effect) = self.effects.remove(&slot) else { return };
        let index = self.retired_effects.len();
        self.retired_effects.push(effect);
        if let Err(error) = restore_or_retain(&mut self.retired_effects, index, |effect| {
            effect.restore_retired_state(&mut self.equipment_lifecycle)?;
            Ok(effect.recovery_complete())
        }) {
            self.handle_fault(error.context(format!("effect restoration deferred for slot={slot}")));
        }
    }
}
