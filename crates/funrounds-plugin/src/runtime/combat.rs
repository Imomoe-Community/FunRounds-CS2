// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{
    Effect, EngineAction, Fault, FiredWeapon, LivePlayer, Mechanism, Phase, PlayerTask, Runtime, SelfDamage, Str, active_combat_phase, s2sdk,
    weapon_identity_is_current,
};
use crate::game;
use crate::{process_delayed_damage, process_reflection};
use funrounds_core::Headshots;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct State {
    pub(super) lives: HashMap<i32, (PlayerTask, funrounds_core::CombatLife)>,
    pub(super) reflections: Vec<crate::damage::Reflection>,
    pub(super) delayed_damage: Vec<crate::damage::DelayedDamage>,
    pub(super) random_heals: Vec<RandomHealReceipt>,
    pub(super) native_self_damage_shots: HashMap<i32, NativeSelfDamageShot>,
    pub(super) parry: super::knife_bullet_parry::State,
}

impl State {
    pub(super) fn takeover(&mut self, owners: &[i32], task: PlayerTask, players: &funrounds_core::PlayerTracker) {
        let sources = owners
            .iter()
            .copied()
            .filter(|slot| {
                self.lives.get(slot).is_some_and(|(previous, _)| {
                    previous.round == task.round
                        && previous.player.pawn_handle == task.player.pawn_handle
                        && players.identity(*slot) == Some(previous.player)
                })
            })
            .collect::<Vec<_>>();
        let source = sources
            .iter()
            .copied()
            .find(|slot| *slot == task.player.slot)
            .or_else(|| sources.first().copied());
        let life = source.and_then(|slot| self.lives.remove(&slot)).map(|(_, life)| life);
        for slot in sources {
            if Some(slot) != source {
                self.lives.remove(&slot);
            }
        }
        if source != Some(task.player.slot) {
            self.lives.remove(&task.player.slot);
        }
        if let Some(life) = life {
            self.lives.insert(task.player.slot, (task, life));
        }
    }

    pub(super) fn remove_life(&mut self, slot: i32) {
        self.lives.remove(&slot);
        self.parry.retire(&[slot]);
        // A dead attacker still owns damage already dealt to another player.
        self.delayed_damage.retain(|hit| hit.target.player.slot != slot);
    }

    pub(super) fn cancel_spawn_work(&mut self, slot: i32) {
        self.parry.retire(&[slot]);
        self.native_self_damage_shots.remove(&slot);
        self.delayed_damage
            .retain(|hit| hit.target.player.slot != slot && hit.source.player.slot != slot);
    }

    pub(super) fn cancel_actions_for(&mut self, slots: &[i32]) {
        self.parry.retire(slots);
        self.native_self_damage_shots.retain(|slot, _| !slots.contains(slot));
        self.reflections
            .retain(|hit| !slots.contains(&hit.target.player.slot) && !slots.contains(&hit.source.player.slot));
        self.delayed_damage
            .retain(|hit| !slots.contains(&hit.target.player.slot) && !slots.contains(&hit.source.player.slot));
        self.random_heals
            .retain(|receipt| !slots.contains(&receipt.target.player.slot) && !slots.contains(&receipt.source.player.slot));
    }

    pub(super) fn forget_player(&mut self, slot: i32) {
        self.lives.remove(&slot);
        self.cancel_actions_for(&[slot]);
    }

    pub(super) fn clear(&mut self) {
        self.lives.clear();
        self.reflections.clear();
        self.delayed_damage.clear();
        self.random_heals.clear();
        self.native_self_damage_shots.clear();
        self.parry = Default::default();
    }

    pub(super) fn expire_combat_receipts(&mut self, tick: i32, players: &funrounds_core::PlayerTracker) {
        self.native_self_damage_shots.retain(|slot, shot| {
            shot.tick == tick && players.identity(*slot) == Some(shot.task.player) && LivePlayer::resolve(*slot) == Some(shot.player)
        });
        let frame = crate::damage::current_damage_frame_token().filter(|token| *token != 0);
        self.random_heals.retain(|receipt| Some(receipt.frame_token) == frame);
    }

    fn take_native_player_hit(&mut self, task: PlayerTask, victim: LivePlayer, tick: i32) -> bool {
        let matches = self
            .native_self_damage_shots
            .get(&victim.slot)
            .is_some_and(|shot| shot.task == task && shot.player == victim && shot.tick == tick);
        if !matches {
            return false;
        }
        self.native_self_damage_shots
            .remove(&victim.slot)
            .is_some_and(|shot| shot.player_hit && weapon_identity_is_current(victim, &shot.weapon))
    }

    fn mark_native_shot_hit(&mut self, task: PlayerTask, player: LivePlayer, tick: i32, damage: &crate::damage::Damage) {
        let Some(shot) = self.native_self_damage_shots.get_mut(&player.slot) else {
            return;
        };
        if weapon_identity_is_current(player, &shot.weapon) {
            shot.mark_player_hit(task, player, tick, damage);
        }
    }

    pub(super) fn collect_reflections(&mut self, tick: i32, actions: &mut Vec<EngineAction>) {
        actions.extend(
            self.reflections
                .extract_if(.., |hit| tick > hit.tick)
                .map(|hit| EngineAction::Combat(Action::Reflection(hit))),
        );
    }

    pub(super) fn collect_delayed_damage(&mut self, now: f32, actions: &mut Vec<EngineAction>) {
        actions.extend(
            self.delayed_damage
                .extract_if(.., |hit| hit.is_due(now))
                .map(|hit| EngineAction::Combat(Action::DelayedDamage(hit))),
        );
    }
}

#[derive(Clone, Copy)]
pub(crate) struct RandomHealReceipt {
    pub target: PlayerTask,
    pub source: PlayerTask,
    pub target_live: LivePlayer,
    pub source_live: LivePlayer,
    pub frame_token: u64,
    pub amount: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct NativeSelfDamageShot {
    pub(super) task: PlayerTask,
    pub(super) player: LivePlayer,
    pub(super) tick: i32,
    pub(super) weapon: FiredWeapon,
    pub(super) player_hit: bool,
}

impl NativeSelfDamageShot {
    fn matches_hit(&self, task: PlayerTask, player: LivePlayer, tick: i32, damage: &crate::damage::Damage) -> bool {
        self.task == task
            && self.player == player
            && self.tick == tick
            && self.weapon.handle == damage.weapon
            && damage.weapon_class.as_deref() == Some(self.weapon.classname.as_str())
    }

    fn mark_player_hit(&mut self, task: PlayerTask, player: LivePlayer, tick: i32, damage: &crate::damage::Damage) -> bool {
        if !self.matches_hit(task, player, tick, damage) {
            return false;
        }
        self.player_hit = true;
        true
    }
}

fn native_self_damage_signature(damage: &crate::damage::Damage, player: LivePlayer) -> bool {
    !damage.skip_plugin_rules
        && damage.victim == player.pawn_handle
        && damage.attacker == player.pawn_handle
        && damage.inflictor == player.pawn_handle
        && damage.weapon == -1
        && damage.weapon_kind == 0
        && damage.damage_type == 0
        && damage.amount.is_finite()
        && damage.amount > 0.0
}

pub(super) fn sync_shield_armor(player: LivePlayer, armor: i32) {
    if s2sdk::GetClientArmor(player.slot) != armor {
        s2sdk::SetClientArmor(player.slot, armor);
    }
}

fn mode65_self_damage(damage: &crate::damage::Damage, pawn: i32, health: i32) -> bool {
    let damage_type = damage.damage_type;
    let native_self = damage.inflictor == pawn;
    // mp_weapon_self_inflict_amount uses pawn-attributed DMG_GENERIC, not DMG_BULLET.
    native_self && (damage_type == 0 || damage_type == 0x0200_0000 && health <= 1 && damage.amount == 1.0)
        || damage.weapon_kind == 1 && damage_type & crate::damage::DMG_BULLET != 0
}

fn self_damage_allowed(mode: &funrounds_core::Mode, damage: &crate::damage::Damage, pawn: i32, health: i32) -> bool {
    if damage.damage_type & 32 != 0 {
        return false;
    }
    match mode.self_damage {
        Some(SelfDamage::MissPenalty) => mode65_self_damage(damage, pawn, health),
        Some(SelfDamage::Native { amount }) => amount > 0.0,
        None => false,
    }
}

fn rain_self_damage(mode: &funrounds_core::Mode, damage: &crate::damage::Damage, pawn: i32) -> bool {
    damage.damage_type & crate::damage::DMG_BURN != 0
        && mode.grenade_rain.is_some_and(|settings| settings.forces_own_inferno_damage())
        && super::grenade_rain::bypass_self_damage(damage.inflictor, pawn)
}

fn numeric_self_damage_enters_health(allowed_self: bool, blocked: bool, incoming: f32) -> bool {
    allowed_self && !blocked && incoming.is_finite() && incoming > 0.0
}

fn delayed_damage_protection_valid(protection_enabled: bool, target: PlayerTask, current: Option<(PlayerTask, bool)>) -> bool {
    !protection_enabled || current.is_some_and(|(task, protected)| task == target && !protected)
}

fn lifesteal_eligible(attacker: i32, victim: i32, attacker_alive: bool) -> bool {
    attacker >= 0 && victim >= 0 && attacker != victim && attacker_alive
}

impl Runtime {
    pub(super) fn capture_native_self_damage_shot(&mut self, player: LivePlayer, weapon: &str) {
        if active_combat_phase(self.controller.phase())
            && self
                .controller
                .current_mode()
                .is_some_and(|mode| matches!(mode.self_damage, Some(SelfDamage::Native { amount }) if amount > 0.0))
            && let Some(task) = self.combat_task(player)
            && let Some(weapon) = super::fired_weapon(player, weapon)
        {
            self.combat.native_self_damage_shots.insert(
                player.slot,
                NativeSelfDamageShot {
                    task,
                    player,
                    tick: s2sdk::GetGameTickCount(),
                    weapon,
                    player_hit: false,
                },
            );
        } else {
            self.combat.native_self_damage_shots.remove(&player.slot);
        }
    }

    pub fn headshots(&self) -> Headshots {
        if self.controller.phase() == Phase::Idle {
            return Headshots::Normal;
        }
        self.controller.current_mode().map_or(Headshots::Normal, |mode| mode.headshots)
    }

    pub(crate) fn helmet_blocks_headshot(&mut self, damage: &crate::damage::Damage, players: &game::DamagePlayers) -> bool {
        if !active_combat_phase(self.controller.phase()) {
            return false;
        }
        let Some(mode) = self.controller.current_mode().filter(|mode| mode.helmet_headshot_block_percent > 0) else {
            return false;
        };
        let Some(victim) = players.victim.filter(|_| damage.has_head_contact()) else {
            return false;
        };
        match victim.helmet() {
            Ok(true) => {
                let blocked = mode.roll_helmet_headshot_block(&mut self.rng);
                if blocked && self.diagnostics() {
                    crate::logging::emit!(
                        Debug,
                        "combat",
                        "helmet blocked headshot slot={} pawn={} attacker={} inflictor={} hit_group={} traced_head={}",
                        victim.slot,
                        victim.pawn_handle,
                        damage.attacker,
                        damage.inflictor,
                        damage.hit_group,
                        damage.traced_head,
                    );
                }
                blocked
            }
            Ok(false) => false,
            Err(error) => {
                self.handle_fault(Fault::operation_for_slot(
                    "helmet_headshot_block",
                    victim.slot,
                    format!("pawn={}: {error}", victim.pawn_handle),
                ));
                false
            }
        }
    }

    pub(crate) fn classifies_native_he(&self) -> bool {
        self.classic_round()
            && self
                .controller
                .current_mode()
                .is_some_and(|mode| mode.hegrenade_impulse.is_some() || !mode.damage.weapons.is_empty())
    }

    pub fn classic_damage_scale(&self, damage: &crate::damage::Damage, players: &game::DamagePlayers, native_he: bool) -> Option<f32> {
        if !self.classic_round() {
            return Some(1.0);
        }
        let damage_type = damage.damage_type;
        let game::DamagePlayers { victim, attacker } = *players;
        let self_damage = victim.is_some() && victim == attacker;
        let mode = self.controller.current_mode()?;
        let he_multiplier = native_he.then(|| mode.damage.weapons.configured("hegrenade")).flatten();
        let self_damage_allowed = he_multiplier.is_some()
            || victim.is_some_and(|player| self_damage && rain_self_damage(mode, damage, player.pawn_handle))
            || matches!(mode.self_damage, Some(SelfDamage::Native { amount }) if amount > 0.0)
            || matches!(mode.self_damage, Some(SelfDamage::MissPenalty))
                && victim.is_some_and(|player| mode65_self_damage(damage, player.pawn_handle, s2sdk::GetClientHealth(player.slot)));
        let attacker_health = if !mode.health_damage {
            None
        } else {
            attacker
                .filter(|player| {
                    LivePlayer::resolve(player.slot) == Some(*player)
                        && self.controllers.get(&player.slot) == Some(&player.controller_handle)
                        && self.effects.get(&player.slot).is_some_and(|effect| {
                            Some(effect.identity) == self.players.identity(player.slot)
                                && effect.identity.pawn_handle == player.pawn_handle as u32
                                && !effect.has_pending_loadout()
                        })
                })
                .map(|player| (s2sdk::GetClientHealth(player.slot), self.effects[&player.slot].attributes.health))
        };
        let suicide_scale = if players.victim.is_some_and(|victim| self.suicides.active(victim)) {
            5.0
        } else {
            1.0
        };
        let global = if victim.is_some() && attacker.is_some() && !self_damage && damage_type & crate::damage::DMG_FALL == 0 {
            attacker
                .and_then(|player| self.player_overlay(player).damage_multiplier)
                .unwrap_or(mode.damage.multiplier)
        } else {
            1.0
        };
        let weapon_scale = if native_he {
            he_multiplier.unwrap_or(1.0)
        } else if mode.damage.weapons.is_empty() || attacker.is_none() || self_damage || damage_type & crate::damage::DMG_FALL != 0 {
            1.0
        } else {
            let weapon = (damage.weapon != -1 && s2sdk::IsValidEntHandle(damage.weapon))
                .then(|| {
                    let class = s2sdk::GetEntityClassname(damage.weapon);
                    if !class.as_str().starts_with("weapon_") {
                        return class.to_string();
                    }
                    let definition = unsafe { crate::effects::__s2sdk_GetWeaponItemDefinition }.expect("required native ABI checked at startup");
                    crate::effects::equipment::give_name_for_original(class.as_str(), unsafe { definition(damage.weapon) })
                        .unwrap_or_else(|| class.to_string())
                })
                .or_else(|| damage.weapon_class.clone());
            funrounds_core::weapon_damage_scale(
                mode,
                weapon.as_deref().map(crate::damage::weapon_scale_id).filter(|id| *id != "hegrenade"),
                true,
            )
        };
        let health_scale = mode.health_curve.damage_scale(
            attacker_health,
            self_damage,
            damage_type & crate::damage::DMG_FALL != 0,
            self_damage_allowed,
        )?;
        Some(global * weapon_scale * health_scale * suicide_scale)
    }

    pub fn combat_protected(&self, players: &game::DamagePlayers) -> bool {
        players.victim.and_then(|player| self.combat_task(player)).is_some_and(|task| {
            self.combat
                .lives
                .get(&task.player.slot)
                .is_some_and(|(expected, life)| *expected == task && life.protected(s2sdk::GetGameTime()))
        })
    }

    pub(crate) fn absorbs_parry_return(&mut self, players: &game::DamagePlayers, amount: f32) -> bool {
        let Some(victim) = players.victim else { return false };
        let Some(task) = self.combat_task(victim) else { return false };
        let Some((_, life)) = self.combat.lives.get_mut(&victim.slot).filter(|(expected, _)| *expected == task) else {
            return false;
        };
        let blocked = life.absorb(amount);
        if let Some(armor) = life.shield().filter(|&armor| blocked || armor == 0) {
            sync_shield_armor(victim, armor);
        }
        blocked
    }

    pub fn record_native_player_hit(&mut self, damage: &crate::damage::Damage, players: &game::DamagePlayers) {
        // The native classifier covers bullets, buckshot and Zeus shock damage.
        if matches!(damage.weapon_kind, 1 | 3)
            && !damage.skip_plugin_rules
            && damage.amount.is_finite()
            && damage.amount > 0.0
            && let (Some(victim), Some(attacker)) = (players.victim, players.attacker)
            && victim != attacker
            && self.combat_task(victim).is_some()
        {
            self.mark_native_shot_hit(attacker, damage);
        }
    }

    pub fn suppress_hit_native_self_damage(&mut self, damage: &crate::damage::Damage, players: &game::DamagePlayers) -> bool {
        let (Some(victim), Some(attacker)) = (players.victim, players.attacker) else {
            return false;
        };
        if victim != attacker
            || !native_self_damage_signature(damage, victim)
            || !active_combat_phase(self.controller.phase())
            || !self
                .controller
                .current_mode()
                .is_some_and(|mode| matches!(mode.self_damage, Some(SelfDamage::Native { amount }) if amount > 0.0))
        {
            return false;
        }
        let Some(task) = self.combat_task(victim) else { return false };
        if LivePlayer::resolve(victim.slot) != Some(victim) {
            return false;
        }
        let tick = s2sdk::GetGameTickCount();
        self.combat.take_native_player_hit(task, victim, tick)
    }

    pub(super) fn mark_native_shot_hit(&mut self, player: LivePlayer, damage: &crate::damage::Damage) {
        let Some(task) = self.combat_task(player) else { return };
        self.combat.mark_native_shot_hit(task, player, s2sdk::GetGameTickCount(), damage);
    }

    pub fn combat_damage(
        &mut self,
        damage: &crate::damage::Damage,
        players: &game::DamagePlayers,
        common_scale: f32,
        allow_reflection: bool,
        native_he: bool,
    ) -> bool {
        let Some(victim) = players.victim else { return false };
        let Some(task) = self.combat_task(victim) else { return false };
        let Some((expected, life)) = self.combat.lives.get_mut(&victim.slot).filter(|(expected, _)| *expected == task) else {
            return false;
        };
        let Some(mode) = self.controller.current_mode() else { return false };
        if players.attacker.is_some_and(|attacker| s2sdk::GetClientTeam(attacker.slot) as i32 == 1) {
            return true;
        }
        let eligible = players.attacker.is_some_and(|attacker| attacker != victim) && damage.damage_type & 32 == 0;
        let allowed_self =
            players.attacker == Some(victim) && self_damage_allowed(mode, damage, victim.pawn_handle, s2sdk::GetClientHealth(victim.slot));
        let he_self = native_he && players.attacker == Some(victim) && mode.damage.weapons.configured("hegrenade").is_some();
        let rain_self = players.attacker == Some(victim) && rain_self_damage(mode, damage, victim.pawn_handle);
        let knife = damage.weapon_kind == 2
            || damage.weapon_class.as_deref().is_some_and(crate::projectiles::knife_fire_event)
            || damage.weapon != -1
                && s2sdk::IsValidEntHandle(damage.weapon)
                && matches!(s2sdk::GetEntityClassname(damage.weapon).as_str(), "weapon_knife" | "weapon_knife_t");
        let incoming = damage.amount * common_scale;
        if !incoming.is_finite() {
            return true;
        }
        let shield_before = life.shield();
        let (blocked, reflected) = funrounds_core::combat_hit(mode, life, eligible, allowed_self || he_self || rain_self, knife, incoming);
        let suppress_lifesteal = mode.lifesteal;
        let source = *expected;
        let armor = life.shield().filter(|&armor| Some(armor) != shield_before || (armor == 0 && !blocked));
        // Record the HP path, not the post-hit shield: the breaking hit is fully absorbed.
        if numeric_self_damage_enters_health(allowed_self && !he_self, blocked, incoming) {
            self.respawning.queue_finish(task);
        }
        if let Some(armor) = armor {
            sync_shield_armor(victim, armor);
        }
        if let Some(amount) = reflected.filter(|_| allow_reflection)
            && let Some(attacker) = players.attacker
            && let Some(target) = self.combat_task(attacker)
        {
            self.combat.reflections.push(crate::damage::Reflection {
                target,
                source,
                target_live: attacker,
                source_live: victim,
                inflictor: damage.inflictor,
                weapon: damage.weapon,
                weapon_class: damage.weapon_class.clone(),
                amount,
                damage_type: damage.damage_type,
                tick: s2sdk::GetGameTickCount(),
                suppress_lifesteal,
            });
        }
        blocked
    }

    pub fn prepare_delayed_damage_with_heal(
        &self,
        damage: &crate::damage::Damage,
        players: &game::DamagePlayers,
        amount: f32,
        headshot: bool,
        random_heal: i32,
    ) -> Option<crate::damage::DelayedDamage> {
        let mode = self.controller.current_mode()?;
        if !active_combat_phase(self.controller.phase()) || !mode.delayed_damage {
            return None;
        }
        let (target, source) = (players.victim?, players.attacker?);
        if s2sdk::GetClientTeam(source.slot) as i32 == 1
            || !crate::damage::delayed_damage_eligible(target.slot, source.slot, damage.damage_type, amount)
        {
            return None;
        }
        let target_task = self.combat_task(target)?;
        if self.controllers.get(&source.slot) != Some(&source.controller_handle) {
            return None;
        }
        let source_task = self
            .players
            .damage_source_task(source.slot, self.controller.generation(), source.pawn_handle as u32)?;
        let now = s2sdk::GetGameTime();
        if !now.is_finite() {
            return None;
        }
        let mut hit = crate::damage::DelayedDamage::new(
            target_task,
            source_task,
            target,
            source,
            damage,
            crate::damage::DamageOutcome { amount, headshot },
            now,
        );
        hit.set_random_heal(random_heal);
        Some(hit)
    }

    pub fn defer_damage(&mut self, hit: crate::damage::DelayedDamage) {
        self.combat.delayed_damage.push(hit);
    }

    /// The damage hook blocks the hit even if the victim cannot receive healing.
    pub(crate) fn heal_negative_damage(&self, damage: &crate::damage::Damage, players: &game::DamagePlayers, effective: f32) {
        let (Some(victim), Some(attacker)) = (players.victim, players.attacker) else {
            return;
        };
        if victim == attacker || damage.damage_type & crate::damage::DMG_FALL != 0 || LivePlayer::resolve(victim.slot) != Some(victim) {
            return;
        }
        let Some(task) = self.combat_task(victim) else { return };
        let Some((_, life)) = self.combat.lives.get(&victim.slot).filter(|(expected, _)| *expected == task) else {
            return;
        };
        let Some(mode) = self.controller.current_mode() else { return };
        let current = s2sdk::GetClientHealth(victim.slot);
        if let Some(target) = funrounds_core::healing_target(
            life.attributes().health,
            current,
            (-effective).floor() as i32,
            mode.healing_cap_base_multiple,
        ) {
            s2sdk::SetClientHealth(victim.slot, target);
        }
    }

    pub fn random_damage_roll(
        &mut self,
        damage: &crate::damage::Damage,
        players: &game::DamagePlayers,
        amount: f32,
    ) -> Option<funrounds_core::RandomDamage> {
        let mode = self.controller.current_mode()?;
        let settings = mode.damage.random.as_ref().or_else(|| {
            if self.boss_random_damage() {
                mode.boss_evolution.as_ref()?.random_damage.as_ref()
            } else {
                None
            }
        })?;
        if !active_combat_phase(self.controller.phase()) || damage.damage_type & crate::damage::DMG_FALL != 0 {
            return None;
        }
        let (victim, attacker) = (players.victim?, players.attacker?);
        if victim == attacker
            || self.combat_task(victim).is_none()
            || self.combat_task(attacker).is_none()
            || crate::damage::current_damage_frame_token().filter(|token| *token != 0).is_none()
        {
            return None;
        }
        settings.sample(amount, s2sdk::GetClientHealth(victim.slot), &mut self.rng)
    }

    pub fn queue_random_heal(&mut self, players: &game::DamagePlayers, amount: i32) -> Result<(), Fault> {
        if amount <= 0 {
            return Ok(());
        }
        let (Some(target_live), Some(source_live)) = (players.victim, players.attacker) else {
            return Ok(());
        };
        let (Some(target), Some(source)) = (self.combat_task(target_live), self.combat_task(source_live)) else {
            return Ok(());
        };
        let Some(frame_token) = crate::damage::current_damage_frame_token().filter(|token| *token != 0) else {
            return Err(Fault::mechanism(
                Mechanism::RandomDamage,
                "player damage frame token unavailable before random heal settlement",
            ));
        };
        self.combat.random_heals.push(RandomHealReceipt {
            target,
            source,
            target_live,
            source_live,
            frame_token,
            amount,
        });
        Ok(())
    }

    pub(super) fn settle_random_heal(&mut self, victim: i32, attacker: i32, event: usize) -> Option<i32> {
        if s2sdk::GetEventInt(event, &Str::from_str("dmg_health")) <= 0 {
            return None;
        }
        let receipt = if let Some(receipt) = crate::damage::internal_random_heal_hurt(victim, attacker) {
            Some(receipt)
        } else {
            let token = crate::damage::current_damage_frame_token().filter(|token| *token != 0)?;
            let index =
                self.combat.random_heals.iter().position(|receipt| {
                    receipt.target.player.slot == victim && receipt.source.player.slot == attacker && receipt.frame_token == token
                })?;
            Some(self.combat.random_heals.remove(index))
        };
        let receipt = receipt?;
        if !(self.controller.current_mode().is_some_and(|mode| mode.damage.random.is_some()) || self.boss_random_damage())
            || !self
                .players
                .validates_damage_source(receipt.target, self.controller.generation(), receipt.target_live.pawn_handle as u32)
            || !self
                .players
                .validates(receipt.source, self.controller.generation(), receipt.source_live.pawn_handle as u32)
            || LivePlayer::resolve_present(receipt.target_live.slot) != Some(receipt.target_live)
            || LivePlayer::resolve(receipt.source_live.slot) != Some(receipt.source_live)
            || crate::damage::current_damage_frame_token() != Some(receipt.frame_token)
        {
            return None;
        }
        if let Err(error) = Effect::random_damage_heal(receipt.source_live, receipt.amount) {
            self.handle_fault(error.into_fault(receipt.source.player));
            return None;
        }
        Some(attacker)
    }

    pub(super) fn refresh_combat(&mut self) {
        if !self.controller.current_mode().is_some_and(|mode| mode.energy_shield) {
            return;
        }
        let now = s2sdk::GetGameTime();
        for (task, life) in self.combat.lives.values_mut() {
            if !life.shield().is_some_and(|shield| shield > 0) {
                continue;
            }
            let Some(player) = LivePlayer::resolve(task.player.slot) else { continue };
            if !self.players.validates(*task, self.controller.generation(), player.pawn_handle as u32)
                || self.controllers.get(&player.slot) != Some(&player.controller_handle)
                || !self
                    .effects
                    .get(&player.slot)
                    .is_some_and(|effect| effect.identity == task.player && !effect.has_pending_loadout())
            {
                continue;
            }
            let health = s2sdk::GetClientHealth(player.slot);
            if let Some(armor) = life.recharge(now, health, |target| s2sdk::SetClientHealth(player.slot, target)) {
                sync_shield_armor(player, armor);
            }
        }
    }

    pub(super) fn lifesteal(&mut self, event: usize, attacker: i32, victim: i32) -> Option<i32> {
        if self.controller.phase() == Phase::Idle || !self.controller.current_mode().is_some_and(|mode| mode.lifesteal) {
            return None;
        }
        let player = LivePlayer::resolve(attacker);
        if !lifesteal_eligible(attacker, victim, player.is_some()) {
            return None;
        }
        let player = player.expect("eligible attacker is alive");
        if !self.effects.get(&attacker).is_some_and(|effect| {
            Some(effect.identity) == self.players.identity(attacker)
                && effect.identity.pawn_handle == player.pawn_handle as u32
                && !effect.has_pending_loadout()
        }) || self.controllers.get(&attacker) != Some(&player.controller_handle)
        {
            return None;
        }
        let health = s2sdk::GetEventInt(event, &Str::from_str("dmg_health"));
        let armor = s2sdk::GetEventInt(event, &Str::from_str("dmg_armor"));
        let energy_shield = self.controller.current_mode().is_some_and(|mode| mode.energy_shield);
        let effect = self.effects.get_mut(&attacker)?;
        if let Err(error) = effect.lifesteal(player, health, armor, energy_shield) {
            let fault = error.into_fault(effect.identity);
            self.handle_fault(fault);
            return None;
        }
        if self.diagnostics() {
            crate::logging::emit!(
                Debug,
                "combat",
                "lifesteal slot={attacker} dmg_health={health} dmg_armor={armor} health={} armor={} helmet={:?}",
                s2sdk::GetClientHealth(attacker),
                s2sdk::GetClientArmor(attacker),
                player.helmet()
            );
        }
        Some(attacker)
    }

    pub(super) fn delayed_damage_current(&self, hit: &crate::damage::DelayedDamage) -> bool {
        self.classic_round()
            && active_combat_phase(self.controller.phase())
            && self.controller.current_mode().is_some_and(|mode| {
                mode.delayed_damage
                    && delayed_damage_protection_valid(
                        mode.spawn_protection || mode.kill_protection,
                        hit.target,
                        self.combat
                            .lives
                            .get(&hit.target.player.slot)
                            .map(|(task, life)| (*task, life.protected(s2sdk::GetGameTime()))),
                    )
            })
            && hit.validates_players(
                self.controller.generation(),
                &self.players,
                LivePlayer::resolve(hit.target.player.slot),
                LivePlayer::resolve_present(hit.source.player.slot),
            )
            && hit.native_handles(s2sdk::IsValidEntHandle).is_some()
    }

    pub(super) fn reflection_current(&self, hit: &crate::damage::Reflection) -> bool {
        self.classic_round()
            && self.controller.current_mode().is_some_and(|mode| mode.reflect_damage.is_some())
            && LivePlayer::resolve(hit.target.player.slot) == Some(hit.target_live)
            && LivePlayer::resolve_present(hit.source.player.slot) == Some(hit.source_live)
            && self
                .players
                .validates(hit.target, self.controller.generation(), hit.target_live.pawn_handle as u32)
            && self
                .players
                .validates_damage_source(hit.source, self.controller.generation(), hit.source_live.pawn_handle as u32)
            && self
                .combat
                .lives
                .get(&hit.target.player.slot)
                .is_some_and(|(task, life)| *task == hit.target && !life.protected(s2sdk::GetGameTime()))
            && hit.native_handles(s2sdk::IsValidEntHandle).is_some()
    }
}

pub enum Action {
    Reflection(crate::damage::Reflection),
    DelayedDamage(crate::damage::DelayedDamage),
}

impl Action {
    pub(super) fn involves(&self, slots: &[i32]) -> bool {
        match self {
            Self::Reflection(hit) => slots.contains(&hit.target.player.slot) || slots.contains(&hit.source.player.slot),
            Self::DelayedDamage(hit) => slots.contains(&hit.target.player.slot) || slots.contains(&hit.source.player.slot),
        }
    }
}

impl Runtime {
    pub(super) fn combat_action_current(&self, action: &Action) -> bool {
        match action {
            Action::DelayedDamage(hit) => self.delayed_damage_current(hit),
            Action::Reflection(hit) => self.reflection_current(hit),
        }
    }
}

pub(crate) fn execute(action: Action) {
    match action {
        Action::DelayedDamage(hit) => process_delayed_damage(hit),
        Action::Reflection(hit) => process_reflection(hit),
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, EngineAction, LivePlayer, PlayerTask, RandomHealReceipt, State};

    fn pending_hits() -> State {
        let round = funrounds_core::RoundController::new(None, funrounds_core::Capabilities::default())
            .unwrap()
            .generation();
        let mut players = funrounds_core::PlayerTracker::default();
        let tasks = [1, 2, 3].map(|slot| {
            players.connect(slot);
            PlayerTask {
                round,
                player: players.spawn(slot, 1, (200 + slot) as u32).unwrap(),
            }
        });
        let live = |task: PlayerTask| LivePlayer {
            slot: task.player.slot,
            controller_handle: 100 + task.player.slot,
            pawn_handle: task.player.pawn_handle as i32,
        };
        let mut state = State::default();
        for (source, target, tick, now) in [
            (tasks[0], tasks[1], 100, 1.0),
            (tasks[1], tasks[0], 101, 2.0),
            (tasks[1], tasks[2], 100, 1.0),
        ] {
            let source_live = live(source);
            let target_live = live(target);
            let damage = crate::damage::Damage {
                victim: target_live.pawn_handle,
                attacker: source_live.pawn_handle,
                inflictor: source_live.pawn_handle,
                weapon: -1,
                weapon_class: None,
                weapon_kind: 0,
                hit_group: 0,
                traced_head: false,
                amount: 10.0,
                damage_type: crate::damage::DMG_BULLET,
                skip_plugin_rules: false,
            };
            state.reflections.push(crate::damage::Reflection {
                target,
                source,
                target_live,
                source_live,
                inflictor: damage.inflictor,
                weapon: -1,
                weapon_class: None,
                amount: 10.0,
                damage_type: damage.damage_type,
                tick,
                suppress_lifesteal: false,
            });
            state.delayed_damage.push(crate::damage::DelayedDamage::new(
                target,
                source,
                target_live,
                source_live,
                &damage,
                crate::damage::DamageOutcome {
                    amount: 10.0,
                    headshot: false,
                },
                now,
            ));
            state.random_heals.push(RandomHealReceipt {
                target,
                source,
                target_live,
                source_live,
                frame_token: 1,
                amount: 2,
            });
        }
        state
    }

    #[test]
    fn death_keeps_outgoing_damage_but_spawn_or_departure_cancels_old_life_work() {
        let mut state = pending_hits();
        state.remove_life(1);
        assert_eq!(
            state
                .delayed_damage
                .iter()
                .map(|hit| (hit.source.player.slot, hit.target.player.slot))
                .collect::<Vec<_>>(),
            [(1, 2), (2, 3)]
        );
        assert_eq!(state.reflections.len(), 3);
        assert_eq!(state.random_heals.len(), 3);
        state.cancel_spawn_work(1);
        assert_eq!(state.delayed_damage.len(), 1);
        assert_eq!(state.delayed_damage[0].target.player.slot, 3);
        state.forget_player(1);
        assert_eq!(state.reflections.len(), 1);
        assert_eq!(state.random_heals.len(), 1);
        assert_eq!(state.reflections[0].target.player.slot, 3);
        assert_eq!(state.random_heals[0].target.player.slot, 3);
        state.cancel_actions_for(&[2, 3]);
        assert!(state.reflections.is_empty());
        assert!(state.delayed_damage.is_empty());
        assert!(state.random_heals.is_empty());
    }

    #[test]
    fn due_hits_keep_their_order_and_leave_future_hits_queued() {
        let mut state = pending_hits();
        let mut actions = Vec::new();
        state.collect_reflections(100, &mut actions);
        state.collect_delayed_damage(3.99, &mut actions);
        assert!(actions.is_empty());
        state.collect_reflections(101, &mut actions);
        state.collect_delayed_damage(4.0, &mut actions);
        let targets = actions
            .iter()
            .map(|action| match action {
                EngineAction::Combat(Action::Reflection(hit)) => ("reflection", hit.target.player.slot),
                EngineAction::Combat(Action::DelayedDamage(hit)) => ("delayed", hit.target.player.slot),
                _ => panic!("unexpected combat action"),
            })
            .collect::<Vec<_>>();
        assert_eq!(targets, [("reflection", 2), ("reflection", 3), ("delayed", 2), ("delayed", 3)]);
        assert_eq!(state.reflections.len(), 1);
        assert_eq!(state.delayed_damage.len(), 1);
        assert_eq!(state.reflections[0].target.player.slot, 1);
        assert_eq!(state.delayed_damage[0].target.player.slot, 1);
        state.clear();
        actions.clear();
        state.collect_reflections(102, &mut actions);
        state.collect_delayed_damage(5.0, &mut actions);
        assert!(actions.is_empty());
        assert!(state.random_heals.is_empty());
    }

    #[test]
    fn mode65_preserves_native_misses_and_finish_without_allowing_burn_or_blast() {
        let mut damage = crate::damage::Damage {
            victim: 42,
            attacker: 42,
            inflictor: 42,
            weapon_kind: 0,
            hit_group: -1,
            traced_head: false,
            amount: 36.0,
            damage_type: 0,
            weapon: -1,
            weapon_class: None,
            skip_plugin_rules: false,
        };
        assert!(super::mode65_self_damage(&damage, 42, 450));
        assert!(!super::mode65_self_damage(&damage, 43, 450));
        for damage_type in [8, 64, 256, 0x0200_0000] {
            damage.damage_type = damage_type;
            assert!(!super::mode65_self_damage(&damage, 42, 450));
        }
        damage.amount = 1.0;
        assert!(super::mode65_self_damage(&damage, 42, 1));
        assert!(!super::mode65_self_damage(&damage, 42, 2));
        damage.damage_type = 0;
        assert!(super::mode65_self_damage(&damage, 42, 1));
        damage.damage_type = 2;
        assert!(!super::mode65_self_damage(&damage, 42, 450));
        damage.weapon_kind = 1;
        assert!(super::mode65_self_damage(&damage, 42, 450));
    }

    #[test]
    fn mode65_self_damage_enters_shield_settlement_without_reflection() {
        let mut mode = funrounds_core::Config::parse(
            r#"{
    "modes": [
        {
            "id": "shield-settlement",
            "enabled": true,
            "name": "Shield settlement",
            "description": "Synthetic self-damage settlement case",
            "combat": {
                "self_damage": {
                    "kind": "miss_penalty"
                }
            }
        }
    ]
}"#,
        )
        .unwrap()
        .modes
        .remove(0);
        mode.energy_shield = true;
        mode.armor = funrounds_core::AttributeValue::Fixed(10);
        mode.reflect_damage = Some(0.95);
        let damage = crate::damage::Damage {
            victim: 42,
            attacker: 42,
            inflictor: 42,
            weapon_kind: 0,
            hit_group: -1,
            traced_head: false,
            amount: 8.6,
            damage_type: 0,
            weapon: -1,
            weapon_class: None,
            skip_plugin_rules: false,
        };

        let allowed = super::self_damage_allowed(&mode, &damage, 42, 450);
        let mut life = funrounds_core::CombatLife::new(&mode, 0.0, &mut <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(1));
        assert!(allowed);
        assert_eq!(
            funrounds_core::combat_hit(&mode, &mut life, false, allowed, false, damage.amount),
            (true, None)
        );
        assert_eq!(life.shield(), Some(4));
    }

    #[test]
    fn numeric_self_damage_finishes_only_when_positive_damage_reaches_hp() {
        assert!(super::numeric_self_damage_enters_health(true, false, 1.0));
        assert!(!super::numeric_self_damage_enters_health(true, true, 1.0));
        assert!(!super::numeric_self_damage_enters_health(true, false, 0.0));
        assert!(!super::numeric_self_damage_enters_health(false, false, 1.0));
        assert!(!super::numeric_self_damage_enters_health(true, false, f32::INFINITY));
    }

    #[test]
    fn delayed_damage_due_action_is_cancelled_for_target_protection() {
        let mut players = funrounds_core::PlayerTracker::default();
        let round = funrounds_core::RoundController::new(None, funrounds_core::Capabilities::default())
            .unwrap()
            .generation();
        players.connect(1);
        let target = funrounds_core::PlayerTask {
            round,
            player: players.spawn(1, 1, 43).unwrap(),
        };

        assert!(!super::delayed_damage_protection_valid(true, target, Some((target, true))));
        assert!(super::delayed_damage_protection_valid(true, target, Some((target, false))));
        assert!(!super::delayed_damage_protection_valid(true, target, None));
        assert!(super::delayed_damage_protection_valid(false, target, None));
    }

    #[test]
    fn lifesteal_excludes_self_world_and_dead_attackers() {
        assert!(super::lifesteal_eligible(1, 2, true));
        assert!(!super::lifesteal_eligible(1, 1, true));
        assert!(!super::lifesteal_eligible(-1, 2, true));
        assert!(!super::lifesteal_eligible(1, -1, true));
        assert!(!super::lifesteal_eligible(1, 2, false));
    }

    #[test]
    fn native_self_damage_shot_marks_only_the_exact_shared_item_hit() {
        let mut tracker = funrounds_core::PlayerTracker::default();
        tracker.connect(0);
        let identity = tracker.spawn(0, 1, 200).unwrap();
        let player = crate::game::LivePlayer {
            slot: 0,
            controller_handle: 100,
            pawn_handle: 200,
        };
        let task = funrounds_core::PlayerTask {
            player: identity,
            round: funrounds_core::RoundController::new(None, funrounds_core::Capabilities::default())
                .unwrap()
                .generation(),
        };
        let mut shot = super::NativeSelfDamageShot {
            task,
            player,
            tick: 22280,
            weapon: super::FiredWeapon {
                handle: 123,
                classname: "weapon_deagle".into(),
                item_definition: 64,
            },
            player_hit: false,
        };
        let hit = crate::damage::Damage {
            victim: 300,
            attacker: player.pawn_handle,
            inflictor: player.pawn_handle,
            weapon_kind: 1,
            hit_group: 3,
            traced_head: false,
            amount: 85.77,
            damage_type: crate::damage::DMG_BULLET,
            weapon: 123,
            weapon_class: Some("weapon_deagle".into()),
            skip_plugin_rules: false,
        };
        assert!(shot.mark_player_hit(task, player, 22280, &hit));
        assert!(shot.player_hit);
        assert!(!shot.mark_player_hit(task, player, 22281, &hit));

        let self_hit = crate::damage::Damage {
            victim: player.pawn_handle,
            attacker: player.pawn_handle,
            inflictor: player.pawn_handle,
            weapon_kind: 0,
            hit_group: -1,
            traced_head: false,
            amount: 430.0,
            damage_type: 0,
            weapon: -1,
            weapon_class: None,
            skip_plugin_rules: false,
        };
        assert!(super::native_self_damage_signature(&self_hit, player));
        assert!(!super::native_self_damage_signature(
            &crate::damage::Damage {
                skip_plugin_rules: true,
                ..self_hit
            },
            player
        ));
    }
}
