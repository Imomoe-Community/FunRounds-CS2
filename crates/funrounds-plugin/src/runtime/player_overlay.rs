// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{EngineAction, Runtime};
use crate::{fault::Fault, game::LivePlayer};
use funrounds_core::{PlayerTask, v2};
use rand::Rng;

use std::collections::BTreeMap;

pub(super) type OverlayKey = (v2::OverlayPriority, u64);

/// Per-life sampled base layers plus transient layers. Re-resolving after a grant
/// change does not redraw distributions already sampled for the life.
#[derive(Clone, Debug, Default)]
pub(crate) struct LifeLayers {
    base: Vec<(v2::OverlayPriority, u64, v2::CapabilityPack)>,
    dynamic: BTreeMap<OverlayKey, v2::CapabilityPack>,
    pub(super) rule_sources: Vec<v2::RuleSource>,
}

impl LifeLayers {
    #[cfg(test)]
    pub(crate) fn empty_state() -> v2::ResolvedPlayerState {
        use rand::SeedableRng;
        let mut rng = rand::rngs::StdRng::seed_from_u64(0);
        v2::OverlayStack::default().resolve(&mut rng)
    }

    pub(crate) fn sample(mode: &v2::Mode, is_t: bool, rng: &mut impl Rng) -> Self {
        let mut base = vec![
            (v2::OverlayPriority::DefaultsBase, 0, mode.defaults_base.sample_fixed(rng)),
            (v2::OverlayPriority::ModeBase, 0, mode.base.sample_fixed(rng)),
        ];
        let team = if is_t { &mode.teams.t } else { &mode.teams.ct };
        if let Some(team) = team {
            base.push((v2::OverlayPriority::Team, if is_t { 2 } else { 3 }, team.sample_fixed(rng)));
        }
        Self { base, ..Self::default() }
    }

    pub(crate) fn set(&mut self, priority: v2::OverlayPriority, order: u64, pack: Option<v2::CapabilityPack>) {
        if let Some(pack) = pack {
            self.dynamic.insert((priority, order), pack);
        } else {
            self.dynamic.remove(&(priority, order));
        }
    }

    pub(super) fn pack(&self, key: OverlayKey) -> Option<&v2::CapabilityPack> {
        self.dynamic.get(&key)
    }

    pub(crate) fn resolve(&mut self, world: &[v2::CapabilityPack], rng: &mut impl Rng) -> v2::ResolvedPlayerState {
        let mut stack = v2::OverlayStack::default();
        for (priority, order, pack) in &self.base {
            stack.push_ordered(*priority, *order, pack);
        }
        for (order, pack) in world.iter().enumerate() {
            stack.push_ordered(v2::OverlayPriority::WorldMutator, order as u64, pack);
        }
        for (&(priority, order), pack) in &self.dynamic {
            stack.push_ordered(priority, order, pack);
        }
        let (state, rule_sources) = stack.resolve_with_rule_sources(rng);
        self.rule_sources = rule_sources;
        state
    }
}

fn prepare_grant_body_scale(
    effect: &mut crate::effects::Effect,
    mines: &mut super::potato_mine::State,
    task: PlayerTask,
    change_mine: bool,
) -> Result<(), Fault> {
    if effect.mine_scale_settled() {
        return Ok(());
    }
    if !change_mine && !effect.mine_retiring() {
        return Err(Fault::cancelled("potato mine still owns the pawn's scale"));
    }
    mines.cancel_blast(task);
    effect.settle_mine_scale_for_overlay()
}

impl Runtime {
    pub(super) fn set_player_pack(
        &mut self,
        task: PlayerTask,
        priority: v2::OverlayPriority,
        order: u64,
        pack: Option<v2::CapabilityPack>,
        now: f32,
    ) -> Result<(), Fault> {
        let Some(pack) = pack else {
            return if self.remove_player_packs(task, &[(priority, order)], now)? {
                Ok(())
            } else {
                Err(Fault::cancelled("overlay removal is waiting for the pawn owner"))
            };
        };
        if self.rules.has_takeover_revocation(task) {
            return Err(Fault::cancelled("overlay grant is waiting for takeover cleanup"));
        }
        let Some((expected, layers, _)) = self.birth_layers.get(&task.player.slot) else {
            return Ok(());
        };
        if *expected != task {
            return Ok(());
        }
        let mut layers = layers.clone();
        layers.set(priority, order, Some(pack.sample_fixed(&mut self.rng)));
        self.set_player_layers(task, layers, now)
    }

    /// A missing slot is not retirement: an effect can still own a pawn rebinding to another controller.
    pub(super) fn remove_player_packs(&mut self, task: PlayerTask, keys: &[OverlayKey], now: f32) -> Result<bool, Fault> {
        if self.rules.has_takeover_revocation(task) {
            return Ok(false);
        }
        self.remove_player_packs_now(task, keys, now)
    }

    fn remove_player_packs_now(&mut self, task: PlayerTask, keys: &[OverlayKey], now: f32) -> Result<bool, Fault> {
        if self.equipment_lifecycle.pawn_item_retirement_pending(task.player.pawn_handle)
            || self
                .retired_effects
                .iter()
                .any(|effect| effect.round == task.round && effect.identity.pawn_handle == task.player.pawn_handle)
        {
            return Ok(false);
        }
        let effect = self
            .effects
            .get(&task.player.slot)
            .filter(|effect| effect.identity == task.player && effect.round == task.round);
        if effect.is_none() && self.equipment_in_flight > 0 && self.birth_layers.get(&task.player.slot).is_some_and(|(owner, _, _)| *owner == task) {
            return Ok(false);
        }
        let settled = |runtime: &Self| {
            runtime.equipment_lifecycle.overlay_request(task).is_none()
                && !runtime.public_properties.model_scale_restore_pending(task.player.pawn_handle)
        };
        if self.owned_live_task_player(task).is_none() {
            return Ok(settled(self)
                && effect
                    .is_none_or(|effect| !effect.overlay_recovery_pending() && !keys.iter().any(|key| effect.layers.dynamic.contains_key(key))));
        }
        let Some((_, layers, _)) = self.birth_layers.get(&task.player.slot).filter(|(owner, _, _)| *owner == task) else {
            return Ok(effect.is_none() && settled(self));
        };
        if !keys.iter().any(|key| layers.dynamic.contains_key(key)) {
            self.retry_player_overlay(task)?;
            return Ok(settled(self));
        }
        let mut layers = layers.clone();
        layers.dynamic.retain(|key, _| !keys.contains(key));
        self.set_player_layers(task, layers, now)?;
        Ok(settled(self))
    }

    pub(super) fn retry_player_overlay(&mut self, task: PlayerTask) -> Result<(), Fault> {
        if self.owned_live_task_player(task).is_none() {
            return Ok(());
        }
        let Some(effect) = self
            .effects
            .get_mut(&task.player.slot)
            .filter(|effect| effect.identity == task.player && effect.round == task.round)
        else {
            return Ok(());
        };
        let body = if effect.overlay_body_restore_pending {
            prepare_grant_body_scale(effect, &mut self.potato_mines, task, false)
                .and_then(|()| self.public_properties.set_grant_body_scale(task, effect.state.modifiers.body_scale))
                .map(|()| {
                    effect.overlay_body_restore_pending = false;
                })
        } else {
            Ok(())
        };
        let recomposition = effect.retry_overlay_recomposition().map_err(|error| error.into_fault(task.player));
        body.and(recomposition)
    }

    pub(super) fn revoke_takeover_overlays(&mut self, task: PlayerTask, now: f32, resume_loadout: bool) -> Result<(), Fault> {
        let slot = task.player.slot;
        if let Some(effect) = self
            .effects
            .get(&slot)
            .filter(|effect| effect.identity == task.player && effect.round == task.round)
        {
            self.birth_layers.insert(slot, (task, effect.layers.clone(), effect.state.clone()));
            let keys = effect.layers.dynamic.keys().copied().collect();
            self.rules.takeover_revocations.insert(slot, (task, keys));
            if resume_loadout {
                // A queued donor operation was cancelled with its old task. The adopted pawn
                // still carries its physical inventory and any unfinished native confirmation.
                if let Some(effect) = self.effects.get_mut(&slot)
                    && effect.overlay_loadout_id().is_some()
                {
                    effect.cancel_loadout(&mut self.equipment_lifecycle, true);
                }
                if let Some(player) = LivePlayer::resolve(slot) {
                    let equipment = self.effects[&slot].drawn_loadout_weapons.clone();
                    self.queue_overlay_loadout(task, player, equipment, true);
                }
            }
            self.settle_takeover_overlays(task, now)?;
        } else {
            self.birth_layers.remove(&slot);
        }
        Ok(())
    }

    pub(super) fn retry_takeover_overlays(&mut self, now: f32) {
        let tasks = self.rules.takeover_revocations.values().map(|(task, _)| *task).collect::<Vec<_>>();
        for task in tasks {
            if let Err(fault) = self.settle_takeover_overlays(task, now) {
                self.record_fault(fault);
            }
        }
    }

    fn settle_takeover_overlays(&mut self, task: PlayerTask, now: f32) -> Result<(), Fault> {
        let keys = self.rules.takeover_revocations[&task.player.slot].1.clone();
        if !self.remove_player_packs_now(task, &keys, now)? {
            return Ok(());
        }
        self.rules.takeover_revocations.remove(&task.player.slot);
        self.finish_takeover_grants(task, &keys, now);
        self.renew_boss_battle_skill_for_takeover(task);
        Ok(())
    }

    fn set_player_layers(&mut self, task: PlayerTask, mut layers: LifeLayers, now: f32) -> Result<(), Fault> {
        let player = self
            .owned_live_task_player(task)
            .ok_or_else(|| Fault::cancelled("overlay participant changed"))?;
        self.retry_player_overlay(task)?;
        let world = self
            .mutators
            .as_ref()
            .filter(|state| state.round == task.round)
            .map_or(&[][..], |state| state.player_layers());
        let (_, prior_layers, prior_state) = &self.birth_layers[&player.slot];
        let state = layers.resolve(world, &mut self.rng);
        let retire_knives = prior_state.mechanisms.throwing_knives.is_some() && state.mechanisms.throwing_knives.is_none();
        let retire_explosives = prior_state.mechanisms.explosive_bullets.is_some() && state.mechanisms.explosive_bullets.is_none();
        let change_chrono = prior_state.mechanisms.chrono != state.mechanisms.chrono;
        let change_mine = prior_state.mechanisms.potato_mine != state.mechanisms.potato_mine;
        let mut overlay_loadout = None;

        // CombatLife is stateful (for example, shield charge and recharge time).
        // Do not reconfigure it, publish layers, or queue side effects until native writes succeed.
        if let Some(effect) = self
            .effects
            .get_mut(&player.slot)
            .filter(|effect| effect.identity == task.player && effect.round == task.round)
        {
            let prior_body = effect.state.modifiers.body_scale;
            let scale_changed = prior_body != state.modifiers.body_scale || self.public_properties.grant_body_scale_pending(task);
            if scale_changed {
                // A replacement may not record the retiring mine's scale as its own baseline.
                prepare_grant_body_scale(effect, &mut self.potato_mines, task, change_mine)?;
            }
            let weapons_changed = effect.state.loadout.weapons != state.loadout.weapons;
            let clear_changed = effect.state.loadout.clear != state.loadout.clear;
            let knives_changed = effect.state.loadout.knives != state.loadout.knives;
            let result = (if scale_changed {
                self.public_properties.set_grant_body_scale(task, state.modifiers.body_scale)
            } else {
                Ok(())
            })
            .and_then(|()| {
                effect
                    .recompose_state(state.clone(), layers.clone(), now)
                    .map_err(|error| error.into_fault(task.player))
            });
            if let Err(error) = result {
                effect.overlay_body_restore_pending = scale_changed;
                return match self.retry_player_overlay(task) {
                    Ok(()) => Err(error),
                    Err(restore) => Err(error.context(format!("overlay restoration pending: {restore}"))),
                };
            }
            if weapons_changed || clear_changed || knives_changed {
                overlay_loadout = Some((weapons_changed, clear_changed));
            }
        }
        if let Some((_, life)) = self.combat.lives.get_mut(&player.slot).filter(|(life_task, _)| *life_task == task) {
            life.reconfigure_v2(&state, now);
        }
        self.rules.reconcile_interval_sources(
            task,
            (&prior_layers.rule_sources, &prior_state.rules),
            (&layers.rule_sources, &state.rules),
        );
        if let Some((true, _)) = overlay_loadout {
            let equipment = self.sample_player_weapons(task, &state.loadout.weapons);
            self.effects
                .get_mut(&player.slot)
                .expect("effect was just recomposed")
                .drawn_loadout_weapons = equipment;
        }
        self.birth_layers.insert(player.slot, (task, layers, state));
        if change_chrono {
            self.chrono.cancel_shot(task);
        }
        if change_mine {
            self.potato_mines.cancel_blast(task);
        }
        if retire_knives {
            self.projectiles.retire_ordinary_knives(task.player);
        }
        if retire_explosives {
            self.revoke_explosive_bullets(task);
        }
        if let Some((weapons_changed, clear_changed)) = overlay_loadout {
            let equipment = self.effects[&player.slot].drawn_loadout_weapons.clone();
            self.queue_overlay_loadout(task, player, equipment, weapons_changed || clear_changed);
        }
        Ok(())
    }

    fn queue_overlay_loadout(&mut self, task: PlayerTask, player: LivePlayer, equipment: Vec<String>, reconcile_weapons: bool) {
        let request = self.equipment_lifecycle.queue_overlay(task, equipment, reconcile_weapons);
        self.engine_actions
            .retain(|queued| !matches!(queued, EngineAction::OverlayLoadout(queued_task, _, _) if *queued_task == task));
        self.engine_actions.push(EngineAction::OverlayLoadout(task, player, request));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;

    #[test]
    fn removing_a_higher_order_pack_restores_the_lower_priority_value() {
        let mut layers = LifeLayers::default();
        let mut first = v2::CapabilityPack::default();
        first.visual.fov = v2::OptionalOverride::Value(90);
        let mut later = v2::CapabilityPack::default();
        later.visual.fov = v2::OptionalOverride::Value(115);
        layers.set(v2::OverlayPriority::SkillPick, 1, Some(first));
        layers.set(v2::OverlayPriority::TimedBuff, 2, Some(later));

        let mut rng = rand::rngs::StdRng::seed_from_u64(1);
        let state = layers.resolve(&[], &mut rng);
        assert_eq!(state.visual.fov, Some(115));

        layers.set(v2::OverlayPriority::TimedBuff, 2, None);
        let mut rng = rand::rngs::StdRng::seed_from_u64(1);
        let state = layers.resolve(&[], &mut rng);
        assert_eq!(state.visual.fov, Some(90));
    }
}
