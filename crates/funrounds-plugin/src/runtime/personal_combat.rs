// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use crate::damage::{self, Damage};
use crate::game::DamagePlayers;

pub struct ChainHit {
    source: PlayerTask,
    target: PlayerTask,
    amount: f32,
}

impl ChainHit {
    pub(super) fn for_rule(source: PlayerTask, target: PlayerTask, amount: f32) -> Self {
        Self { source, target, amount }
    }

    pub(super) fn involves(&self, slots: &[i32]) -> bool {
        slots.contains(&self.source.player.slot) || slots.contains(&self.target.player.slot)
    }
}

impl Runtime {
    pub(crate) fn personal_invulnerable(&self, players: &DamagePlayers) -> bool {
        players.victim.is_some_and(|player| {
            self.player_state(player).is_some_and(|state| state.mechanisms.first_hit_invulnerable)
                && self
                    .combat_task(player)
                    .is_some_and(|task| !self.personal_grants.first_damage.contains(&task.player.connection_generation()))
        })
    }

    pub(crate) fn personal_damage_rules(&self, damage: &Damage, players: &DamagePlayers) -> (Option<f32>, f32) {
        let fall = damage.damage_type & damage::DMG_FALL != 0;
        let attacker = players
            .attacker
            .filter(|_| !fall && players.victim.is_some() && players.victim != players.attacker);
        let outgoing = attacker.and_then(|player| self.player_state(player));
        let incoming = players.victim.and_then(|player| self.player_state(player));
        let crouch = incoming
            .zip(players.victim)
            .is_some_and(|(state, player)| state.modifiers.crouch_damage_taken_multiplier != 1.0 && s2sdk::GetClientFlags(player.slot) & 2 != 0);
        let source = if let Some((player, state)) = attacker.zip(outgoing)
            && let Some(ramp) = state.mechanisms.low_hp_ramp
        {
            ramp.factors(i64::from(s2sdk::GetClientHealth(player.slot)), i64::from(state.modifiers.health))
                .1
        } else {
            1.0
        };
        let fixed = outgoing.and_then(|state| state.modifiers.fixed_outgoing_damage);
        let fall_scale = if fall {
            let baseline = self.parameters.baseline_number("sv_falldamage_scale").unwrap_or(1.0);
            incoming.and_then(|state| state.modifiers.fall_damage_scale).unwrap_or(baseline)
        } else {
            1.0
        };
        let incoming = incoming.map_or(1.0, |state| {
            let m = &state.modifiers;
            m.damage_taken_multiplier * if crouch { m.crouch_damage_taken_multiplier } else { 1.0 }
        }) * fall_scale;
        (fixed, incoming * if fixed.is_some() { 1.0 } else { source })
    }

    pub(super) fn observe_personal_hit(&mut self, attacker: i32, victim: i32) {
        if attacker < 0 || victim < 0 || attacker == victim || !self.classic_round() || damage::internal_damage_hurt(victim, attacker).unwrap_or(true)
        {
            return;
        }
        if let Some(source) = LivePlayer::resolve_present(attacker).and_then(|player| self.combat_task(player)) {
            self.personal_grants.first_damage.insert(source.player.connection_generation());
        }
    }

    pub(super) fn chain_hit_current(&self, hit: &ChainHit) -> bool {
        if !self.classic_round() || !active_combat_phase(self.controller.phase()) {
            return false;
        }
        self.owned_live_task_player(hit.source)
            .zip(self.owned_live_task_player(hit.target))
            .is_some_and(|(source, target)| super::knife_strike::enemies(source, target))
    }
}

pub(crate) fn execute(hit: ChainHit) -> Result<(), Box<dyn std::error::Error>> {
    let attacker = hit.source.player.pawn_handle as i32;
    let victim = hit.target.player.pawn_handle as i32;
    let context = damage::InternalDamageContext {
        victim,
        attacker,
        inflictor: attacker,
        weapon: -1,
        victim_slot: hit.target.player.slot,
        attacker_slot: hit.source.player.slot,
        headshot: false,
        check_protection: true,
        suppress_lifesteal: true,
        random_heal: None,
        death_weapon: None,
    };
    let amount = hit.amount;
    let context_slot = hit.target.player.slot;
    crate::execute_valid_action(EngineAction::ChainDamage(hit), || {
        let zero = plugify::Vec3::default();
        damage::with_internal_damage_context(context, || {
            damage::apply_native_damage(
                damage::NativeDamageCall {
                    victim,
                    attacker,
                    inflictor: attacker,
                    weapon: -1,
                    force: &zero,
                    position: &zero,
                    amount,
                    damage_type: 0,
                    skip_plugin_rules: true,
                },
                Mechanism::DelayedDamage,
                "personal chain damage refused",
            )
        })
        .map(|_| ())
        .map_err(|error| Fault::operation_for_slot("chain_damage", context_slot, error.to_string()))
    })
}
