// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use crate::fault::{PlayerFailure, PlayerResult};

impl Runtime {
    pub fn take_equipment_effect(&mut self, action: &EngineAction) -> PlayerResult<Option<PreparedEquipmentEffect>> {
        if !self.action_valid(action) {
            return Ok(None);
        }
        match action {
            EngineAction::Upgrade(task, player, fallback)
                if self
                    .effects
                    .get(&player.slot)
                    .is_some_and(|effect| effect.identity == task.player && !effect.equipment_restored()) =>
            {
                self.engine_actions.push(EngineAction::Upgrade(*task, *player, fallback.clone()));
                return Ok(None);
            }
            EngineAction::Presentation(task, player)
                if self
                    .effects
                    .get(&player.slot)
                    .is_some_and(|effect| effect.identity == task.player && effect.has_pending_loadout()) =>
            {
                self.engine_actions.push(EngineAction::Presentation(*task, *player));
                return Ok(None);
            }
            _ => {}
        }
        let mode = self.controller.current_mode().expect("active mode").clone();
        let map_epoch = self.world_item_epoch();
        let prepared = match action {
            EngineAction::Loadout(task, player, equipment) => {
                if self.equipment_lifecycle.birth_aborted(*task) || self.effects.contains_key(&player.slot) {
                    return Ok(None);
                }
                // Do not take a new snapshot of a pawn or controller value that is still owned.
                if self.retired_effects.iter().any(|effect| {
                    effect.identity.pawn_handle == task.player.pawn_handle
                        || (mode.fov.is_some()
                            && effect.identity.same_connection(task.player)
                            && effect.owns_aborted_birth_fov(player.controller_handle))
                }) {
                    self.engine_actions.push(EngineAction::Loadout(*task, *player, equipment.clone()));
                    return Ok(None);
                }
                let attributes = self
                    .combat
                    .lives
                    .get(&player.slot)
                    .filter(|(life_task, _)| life_task == task)
                    .map(|(_, life)| life.attributes())
                    .ok_or_else(|| PlayerFailure::stale("birth attributes missing before loadout"))?;
                let effect = Effect::capture(*player, task.player, task.round, &mode, attributes).inspect_err(|_| {
                    self.equipment_lifecycle.abort_birth(*task);
                })?;
                Some(PreparedEquipmentEffect {
                    map_epoch,
                    effect,
                    mode,
                    upgrade: None,
                })
            }
            EngineAction::Upgrade(task, player, fallback) => {
                if mode.kill_loadout.is_none() {
                    return Ok(None);
                }
                let Some(effect) = self.effects.get(&player.slot).filter(|effect| effect.identity == task.player) else {
                    return Ok(None);
                };
                let tracked = tracked_upgrade_weapon(effect, *player);
                let fallback = fallback.as_ref().and_then(|target| {
                    if target.attacker != task.player {
                        return None;
                    }
                    let valid = s2sdk::IsValidEntHandle(target.handle);
                    if !valid {
                        return None;
                    }
                    let owner = s2sdk::GetEntityOwner(target.handle);
                    let inventory = s2sdk::GetClientWeapons(player.slot).iter().copied().collect::<Vec<_>>();
                    let classname = s2sdk::GetEntityClassname(target.handle).to_string();
                    let item_definition_reader =
                        unsafe { crate::effects::__s2sdk_GetWeaponItemDefinition }.expect("required native ABI checked at startup");
                    let item_definition = unsafe { item_definition_reader(target.handle) };
                    kill_weapon_target_readback_matches(target, task.player, valid, owner, &inventory, &classname, item_definition)
                        .then(|| target.clone())
                });
                let Some(target) = tracked.or(fallback) else {
                    return Ok(None);
                };
                let Some(upgrade) = prepare_kill_loadout_upgrade(&mode, &mut self.rng, &target) else {
                    return Ok(None);
                };
                self.effects.remove(&player.slot).map(|effect| PreparedEquipmentEffect {
                    map_epoch,
                    effect,
                    mode,
                    upgrade: Some(upgrade),
                })
            }
            EngineAction::Presentation(task, player) => {
                if self.effects.get(&player.slot).is_none_or(|effect| effect.identity != task.player) {
                    return Ok(None);
                }
                self.effects.remove(&player.slot).map(|effect| PreparedEquipmentEffect {
                    map_epoch,
                    effect,
                    mode,
                    upgrade: None,
                })
            }
            _ => None,
        };
        if prepared.is_some() {
            self.equipment_in_flight += 1;
        }
        Ok(prepared)
    }

    pub fn take_rollbacks(&self) -> Vec<EngineAction> {
        self.effects
            .values()
            .chain(self.retired_effects.iter().filter(|effect| effect.birth_aborted()))
            .filter(|effect| effect.rollback_ready())
            .filter_map(|effect| {
                let player = LivePlayer::resolve(effect.identity.slot)?;
                let task = PlayerTask {
                    player: effect.identity,
                    round: effect.round,
                };
                if effect.birth_aborted() && !self.birth_life_current(task) {
                    return None;
                }
                Some(EngineAction::Rollback(task, player))
            })
            .collect()
    }

    pub(super) fn pending_loadout_settlement_actions(&self, tick: i32) -> Vec<EngineAction> {
        self.effects
            .values()
            .filter_map(|effect| {
                let pending = effect.pending_loadout_confirmation()?;
                if !effect.has_pending_loadout() || !equipment::confirmation_due(pending.issued_tick, tick) {
                    return None;
                }
                let slot = effect.identity.slot;
                let player = LivePlayer::resolve(slot)?;
                let task = PlayerTask {
                    player: effect.identity,
                    round: effect.round,
                };
                (self.players.validates(task, self.controller.generation(), player.pawn_handle as u32)
                    && self.controllers.get(&slot) == Some(&player.controller_handle)
                    && pending.team == s2sdk::GetClientTeam(slot) as i32)
                    .then_some(EngineAction::SettleLoadout(task, player, pending.handle))
            })
            .collect()
    }

    pub fn take_settle_loadout_effect(&mut self, action: &EngineAction) -> Option<Effect> {
        let EngineAction::SettleLoadout(task, player, handle) = action else {
            return None;
        };
        if !self.action_valid(action)
            || !self.effects.get(&task.player.slot).is_some_and(|effect| {
                effect
                    .pending_loadout_confirmation()
                    .is_some_and(|pending| pending.handle == *handle && equipment::confirmation_due(pending.issued_tick, s2sdk::GetGameTickCount()))
            })
        {
            return None;
        }
        let team = self.effects.get(&task.player.slot)?.pending_loadout_confirmation()?.team;
        let effect = self.effects.remove(&player.slot)?;
        self.settling_loadouts.push((*task, *handle, team));
        self.equipment_in_flight += 1;
        Some(effect)
    }

    pub fn take_rollback_effect(&mut self, action: &EngineAction) -> Option<Effect> {
        let EngineAction::Rollback(task, _) = action else { return None };
        if !self.action_valid(action) {
            return None;
        }
        let slot = task.player.slot;
        let effect = if self
            .effects
            .get(&slot)
            .is_some_and(|effect| effect.identity == task.player && effect.rollback_ready())
        {
            self.effects.remove(&slot)?
        } else if self.birth_life_current(*task) {
            let index = self.retired_effects.iter().position(|effect| {
                effect.birth_aborted() && effect.identity == task.player && effect.round == task.round && effect.rollback_ready()
            })?;
            self.retired_effects.swap_remove(index)
        } else {
            return None;
        };
        self.equipment_in_flight += 1;
        Some(effect)
    }

    pub(crate) fn birth_life_current(&self, task: PlayerTask) -> bool {
        let slot = task.player.slot;
        LivePlayer::resolve(slot).is_some_and(|player| {
            self.players.validates(task, self.controller.generation(), player.pawn_handle as u32)
                && self.controllers.get(&slot) == Some(&player.controller_handle)
        })
    }

    /// The inner result can only fail this player transaction. The outer fault is
    /// reserved for the separate native owners called alongside it and panic containment.
    pub fn finish_equipment_effect(
        &mut self,
        map_epoch: u64,
        action: &EngineAction,
        mut effect: Effect,
        result: Result<PlayerResult<()>, Fault>,
    ) -> Option<EngineAction> {
        self.equipment_in_flight -= 1;
        if map_epoch != self.world_item_epoch() {
            if let Err(error) = result
                && error.scope == Scope::Global
            {
                self.handle_fault(error);
            }
            return None;
        }
        let task = PlayerTask {
            player: effect.identity,
            round: effect.round,
        };
        let current = self.action_valid(action) && (!effect.birth_aborted() || self.birth_life_current(task));
        if let EngineAction::SettleLoadout(task, _, handle) = action {
            self.settling_loadouts
                .retain(|(queued, queued_handle, _)| queued != task || queued_handle != handle);
        }
        let slot = effect.identity.slot;
        let owns_slot = current && !self.effects.contains_key(&slot);
        let birth = matches!(action, EngineAction::Loadout(..) | EngineAction::SettleLoadout(..));
        let accepted = owns_slot && matches!(&result, Ok(Ok(())));
        let mut presentation = None;
        if accepted && birth && !effect.has_pending_loadout() {
            effect.commit_birth();
            if let EngineAction::Loadout(task, player, _) | EngineAction::SettleLoadout(task, player, _) = action {
                if let Some(origin) = effect.ground_knife_origin.take() {
                    self.queue_ground_knives(*task, *player, origin);
                }
                if self
                    .controller
                    .current_mode()
                    .is_some_and(|mode| mode.third_person.is_some() || mode.chicken_pose)
                {
                    presentation = Some(EngineAction::Presentation(*task, *player));
                }
            }
            if let EngineAction::Loadout(_, _, equipment) = action
                && let Some(mode) = self.controller.current_mode()
            {
                crate::logging::emit!(
                    Debug,
                    "equipment",
                    "applied mode={} slot={slot} health={} armor={} gravity={} equipment={equipment:?}",
                    mode.id,
                    effect.attributes.health,
                    effect.attributes.armor,
                    mode.gravity
                );
            }
        }
        // A failed birth was never published as a live effect. Retain only its
        // restoration work, with the original task guarding any slot writes.
        if birth && !accepted && result.as_ref().err().is_none_or(|fault| !fault.requires_recovery()) {
            let owns_life = !self.effects.contains_key(&slot) && self.birth_life_current(task);
            if owns_life {
                self.equipment_lifecycle.abort_birth(task);
            }
            effect.abort_birth(&mut self.equipment_lifecycle, owns_life);
            self.retired_effects.push(effect);
        } else {
            if !matches!(&result, Ok(Ok(()))) && matches!(action, EngineAction::Upgrade(..) | EngineAction::Rollback(..)) {
                effect.cancel_loadout(&mut self.equipment_lifecycle, owns_slot);
            }
            if owns_slot && !effect.birth_aborted() {
                let completed_birth = accepted && birth && !effect.has_pending_loadout();
                self.effects.insert(slot, effect);
                if completed_birth {
                    self.sync_movement_mutators(slot);
                }
            } else {
                self.retired_effects.push(effect);
            }
        }
        match result {
            Ok(Ok(())) => {}
            Ok(Err(error)) => self.handle_fault(error.into_fault(task.player)),
            Err(error) => self.handle_fault(error.context(format!("slot={slot} pawn={}", task.player.pawn_handle))),
        }
        presentation
    }

    pub(super) fn restore_retired_equipment(&mut self, index: usize, round_transition: bool) -> Result<(), Fault> {
        let effect = &self.retired_effects[index];
        let same_life = self.players.identity(effect.identity.slot) == Some(effect.identity);
        let current = effect.birth_aborted()
            && self.birth_life_current(PlayerTask {
                player: effect.identity,
                round: effect.round,
            });
        let same_connection = self
            .players
            .connection_identity(effect.identity.slot)
            .is_some_and(|identity| identity.same_connection(effect.identity));
        restore_or_retain(&mut self.retired_effects, index, |effect| {
            if effect.pawn_properties_retired() {
                let keep_vitals = !round_transition && same_life && effect.owns_live_pawn();
                effect.restore_pawn_properties(keep_vitals)?;
            } else if effect.birth_aborted() {
                effect.advance_loadout_rollback(&self.equipment_lifecycle);
                effect.restore_aborted_birth(&mut self.equipment_lifecycle, current, same_connection)?;
            } else {
                effect.restore_retired_state(&mut self.equipment_lifecycle)?;
            }
            Ok(effect.recovery_complete())
        })
    }

    pub(super) fn retry_retired_effects(&mut self) {
        for index in (0..self.retired_effects.len()).rev() {
            if let Err(error) = self.restore_retired_equipment(index, false) {
                let requires_recovery = error.requires_recovery();
                self.handle_fault(error);
                if requires_recovery {
                    break;
                }
            }
        }
    }
}
