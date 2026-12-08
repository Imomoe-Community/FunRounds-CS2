// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{
    EventCapabilities, Runtime,
    knife_strike::enemies,
    recipes::Participant,
    rules::{DeathReceipt, RuleDamageReceipt, RuleReceipts},
    shooting::FireReceipt,
};
use crate::{damage, game::DamagePlayers, s2sdk};
use funrounds_core::v2::RuleEvent;
use funrounds_core::{LethalSource, PlayerTask, v2::RuleTrigger};
use plugify::Str;
use std::collections::{HashMap, HashSet};

pub(super) fn capability(events: &EventCapabilities, reasons: &mut Vec<String>) -> bool {
    let mut probe = super::shooting::fire_source_probe(events);
    probe.include(crate::game::bot_takeover_probe());
    probe.require(events.damage && events.player_hurt, "player damage/player_hurt hooks");
    probe.require(damage::damage_frame_token_available(), "import:GetCurrentDamageFrameToken");
    probe.record("recipe_on_hurt", reasons)
}

pub(super) fn direct_firearm_contact_available() -> bool {
    unsafe { crate::imomoe_native_base::__imomoe_native_base_GetCurrentDirectFirearmSourceBearing }.is_some()
}

pub(super) fn lethal_capability(events: &EventCapabilities, reasons: &mut Vec<String>) -> bool {
    let mut probe = crate::game::bot_takeover_probe();
    crate::capability::imports!(probe; __s2sdk_SetClientHealth);
    probe.require(events.damage, "player damage pre-hook");
    probe.record("recipe_on_lethal", reasons)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HitId {
    Shot(u64),
    Frame(u64),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Receipt {
    /// Victim, whose OnHurt and OnLethal rules are evaluated.
    pub(super) actor: Participant,
    /// Attacker, whose OnHit rules are evaluated.
    pub(super) enemy: Option<Participant>,
    pub(super) id: HitId,
    pub(super) hurt: bool,
    pub(super) hit: bool,
    pub(super) direct_firearm: bool,
    pub(super) lethal_source: Option<LethalSource>,
    fire: Option<FireReceipt>,
}

#[derive(Clone, Copy)]
pub(crate) struct Contact {
    receipt: Receipt,
    before: i32,
    before_armor: i32,
}

impl Contact {
    pub(crate) fn capture(receipt: Receipt) -> Self {
        let slot = receipt.actor.player.slot;
        Self {
            receipt,
            before: s2sdk::GetClientHealth(slot),
            before_armor: s2sdk::GetClientArmor(slot),
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    tick: Option<i32>,
    contacts: HashMap<u64, Contact>,
    // Delayed receipts keep their original shot ID even if replay spans frames.
    seen_hurt_shots: SeenShots,
    seen_hit_shots: SeenShots,
    pending_impacts: Vec<(i32, SettledDamage)>,
    reported_uncertain_lethal: bool,
}

struct SettledDamage {
    receipt: Receipt,
    death: Option<DeathReceipt>,
    health_loss: i32,
    victim_health: i32,
    attacker_health: Option<i32>,
    lethal: bool,
}

type SeenShots = HashMap<i32, (PlayerTask, HashSet<u64>)>;

fn first_shot(seen: &mut SeenShots, participant: Participant, shot: u64) -> bool {
    let life = seen.entry(participant.player.slot).or_insert_with(|| (participant.task, HashSet::new()));
    if life.0 != participant.task {
        *life = (participant.task, HashSet::new());
    }
    life.1.insert(shot)
}

impl State {
    fn source_tick(&mut self, tick: i32) {
        if self.tick != Some(tick) {
            self.contacts.clear();
            self.tick = Some(tick);
        }
    }

    fn deduplicate(&mut self, mut receipt: Receipt) -> Receipt {
        if let HitId::Shot(shot) = receipt.id {
            receipt.hurt = receipt.hurt && first_shot(&mut self.seen_hurt_shots, receipt.actor, shot);
            receipt.hit = receipt.hit && receipt.enemy.is_some_and(|enemy| first_shot(&mut self.seen_hit_shots, enemy, shot));
        }
        receipt
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(super) fn forget(&mut self, slot: i32) {
        self.contacts.retain(|_, contact| contact.receipt.actor.player.slot != slot);
        self.seen_hurt_shots.remove(&slot);
        self.seen_hit_shots.remove(&slot);
    }
}

fn lost_health(before: i32, event_health: i32, live_health: i32) -> bool {
    // CS2 rounds dmg_health separately from the actual health transition.
    event_health == live_health && live_health < before
}

fn lethal_source(damage_type: u32, enemy_damage: bool) -> Option<LethalSource> {
    if damage_type & damage::DMG_FALL != 0 {
        Some(LethalSource::Fall)
    } else if damage_type & damage::DMG_BURN != 0 {
        Some(LethalSource::Burn)
    } else {
        enemy_damage.then_some(LethalSource::EnemyDamage)
    }
}

impl Runtime {
    pub(crate) fn recipe_hurt_receipt(&self, hit: &damage::Damage, players: &DamagePlayers) -> Option<Receipt> {
        let victim = players.victim?;
        let attacker = players.attacker.filter(|attacker| attacker.slot != victim.slot);
        let victim_state = self.life_state(victim.slot)?;
        let (has_hurt, has_lethal, needs_direct_hurt) = victim_state.rules.iter().fold((false, false, false), |mut found, rule| {
            match rule.when {
                RuleTrigger::OnHurt { source } => {
                    found.0 = true;
                    found.2 |= source == funrounds_core::v2::HurtSourceV2::DirectFirearm;
                }
                RuleTrigger::OnLethal { .. } => found.1 = true,
                _ => {}
            }
            found
        });
        let enemy = attacker.and_then(|player| {
            let task = self
                .players
                .damage_source_task(player.slot, self.controller.generation(), player.pawn_handle as u32)?;
            (self.controllers.get(&player.slot) == Some(&player.controller_handle)).then_some(Participant { player, task })
        });
        let (has_hit, needs_direct_hit) = enemy
            .and_then(|attacker| self.life_state(attacker.player.slot))
            .map(|state| {
                state.rules.iter().fold((false, false), |mut found, rule| {
                    if let RuleTrigger::OnHit { source, .. } = rule.when {
                        found.0 = true;
                        found.1 |= source == funrounds_core::v2::HitSource::DirectFirearm;
                    }
                    found
                })
            })
            .unwrap_or_default();
        if (!has_hurt && !has_hit && !has_lethal)
            || hit.skip_plugin_rules
            || damage::inside_internal_damage()
            || super::shooting::inside_blast()
            || !hit.amount.is_finite()
            || hit.amount <= 0.0
        {
            return None;
        }
        let enemy_damage = attacker.is_some_and(|attacker| enemies(victim, attacker));
        let lethal_source = has_lethal.then(|| lethal_source(hit.damage_type, enemy_damage)).flatten();
        let frame = damage::current_damage_frame_token().filter(|frame| *frame != 0);
        if frame.is_none() && lethal_source.is_none() {
            return None;
        }
        let firearm = hit.is_native_firearm();
        let direct = (needs_direct_hurt || needs_direct_hit)
            && attacker.is_some()
            && firearm
            && direct_firearm_contact_available()
            && crate::imomoe_native_base::GetCurrentDirectFirearmSourceBearing().is_finite();
        // A real grenade or fire may still hurt after its owner dies. Retain
        // its source life; the selector admits enemy steps only if that life is live.
        let id = if firearm && (has_hurt || has_hit) {
            enemy.and_then(|enemy| self.recipe_shot(enemy.player, hit.weapon)).map(HitId::Shot)
        } else {
            frame.map(HitId::Frame)
        };
        let permits = enemy.is_some() && id.is_some();
        let (hurt, on_hit) = (has_hurt && permits, has_hit && permits);
        if !hurt && !on_hit && lethal_source.is_none() {
            return None;
        }
        Some(Receipt {
            actor: Participant::capture(self, victim)?,
            enemy,
            id: id.unwrap_or(HitId::Frame(frame.unwrap_or_default())),
            hurt,
            hit: on_hit,
            direct_firearm: direct,
            lethal_source,
            fire: None,
        })
    }

    pub(crate) fn observe_recipe_hurt(&mut self, receipt: Option<Receipt>) {
        let Some(receipt) = receipt.filter(|receipt| receipt.hurt || receipt.hit) else {
            return;
        };
        let Some(frame) = damage::current_damage_frame_token().filter(|frame| *frame != 0) else {
            return;
        };
        self.recipe_hurt.source_tick(s2sdk::GetGameTickCount());
        self.recipe_hurt.contacts.entry(frame).or_insert_with(|| Contact::capture(receipt));
    }

    pub(super) fn settle_recipe_hurt(&mut self, raw: usize, victim: i32, attacker: i32) {
        let Some(frame) = damage::current_damage_frame_token().filter(|frame| *frame != 0) else {
            return;
        };
        let tick = s2sdk::GetGameTickCount();
        self.recipe_hurt.source_tick(tick);
        let matches = |receipt: Receipt| receipt.actor.player.slot == victim && receipt.enemy.is_none_or(|enemy| enemy.player.slot == attacker);
        let contact = if damage::inside_internal_damage() {
            damage::take_delayed_recipe_receipt(frame, victim, attacker)
        } else if self.recipe_hurt.contacts.get(&frame).is_some_and(|contact| matches(contact.receipt)) {
            self.recipe_hurt.contacts.remove(&frame)
        } else {
            None
        };
        let Some(Contact {
            receipt,
            before,
            before_armor,
        }) = contact
        else {
            return;
        };
        let after = s2sdk::GetEventInt(raw, &Str::from_str("health"));
        let hp = s2sdk::GetClientHealth(victim);
        if self.combat_task(receipt.actor.player) != Some(receipt.actor.task) {
            return;
        }
        let lethal = before > 0 && after <= 0 && hp <= 0;
        let health_loss = lethal || lost_health(before, after, hp);
        let armor_loss = s2sdk::GetClientArmor(victim) < before_armor;
        if !health_loss && !armor_loss {
            return;
        }
        let settled = SettledDamage {
            receipt: self.recipe_hurt.deduplicate(receipt),
            death: if lethal {
                DeathReceipt::capture(self, receipt.actor.player)
            } else {
                None
            },
            health_loss: before.saturating_sub(hp.max(0)).max(0),
            victim_health: hp,
            attacker_health: receipt
                .enemy
                .filter(|enemy| enemy.current(self))
                .map(|enemy| s2sdk::GetClientHealth(enemy.player.slot)),
            lethal,
        };
        if matches!(settled.receipt.id, HitId::Shot(_)) && self.demands("recipe_bullet_impact") && !damage::inside_internal_damage() {
            self.recipe_hurt.pending_impacts.push((tick, settled));
        } else {
            self.queue_settled_damage(settled);
        }
    }

    pub(super) fn finish_bullet_damage_rules(&mut self, tick: i32, fires: &[FireReceipt]) {
        fn attach(receipt: &mut Receipt, fires: &[FireReceipt]) {
            if let HitId::Shot(shot) = receipt.id {
                receipt.fire = fires
                    .iter()
                    .find(|fire| fire.serial == shot && receipt.enemy.is_some_and(|enemy| enemy.task == fire.actor.task))
                    .copied()
                    .or(receipt.fire);
            }
        }
        for hit in &mut self.combat.delayed_damage {
            if let Some(receipt) = &mut hit.recipe_receipt {
                attach(receipt, fires);
            }
        }
        let ready = self
            .recipe_hurt
            .pending_impacts
            .extract_if(.., |(seen, _)| *seen < tick)
            .collect::<Vec<_>>();
        for (_, mut settled) in ready {
            attach(&mut settled.receipt, fires);
            self.queue_settled_damage(settled);
        }
    }

    fn queue_settled_damage(&mut self, settled: SettledDamage) {
        let SettledDamage {
            receipt,
            death,
            health_loss,
            victim_health,
            attacker_health,
            lethal,
        } = settled;
        let receipts = RuleReceipts {
            fired: None,
            fire: receipt.fire,
            damage: Some(RuleDamageReceipt { health_loss }),
            death,
            self_health: Some(victim_health),
        };
        if receipt.hurt && !lethal && receipt.actor.current(self) {
            self.queue_rule_event(
                receipt.actor.player,
                receipt.enemy.map(|enemy| enemy.player),
                RuleEvent::Hurt {
                    direct_firearm: receipt.direct_firearm,
                },
                receipts,
            );
        }
        if receipt.hit
            && let Some(attacker) = receipt.enemy.filter(|attacker| attacker.current(self))
        {
            self.queue_rule_event(
                attacker.player,
                Some(receipt.actor.player),
                RuleEvent::Hit {
                    direct_firearm: receipt.direct_firearm,
                    lethal,
                    health_loss: health_loss > 0,
                },
                RuleReceipts {
                    self_health: attacker_health,
                    ..receipts
                },
            );
        }
    }

    /// Execute the keep-alive write inside TakeDamagePre, then suppress the lethal native hit.
    pub(crate) fn intercept_rule_lethal(&mut self, receipt: Option<Receipt>, hit: &damage::Damage, amount: f32) -> bool {
        let Some(receipt) = receipt.filter(|receipt| receipt.actor.current(self)) else {
            return false;
        };
        let Some(source) = receipt.lethal_source else { return false };
        let actor = receipt.actor.player;
        let health = s2sdk::GetClientHealth(actor.slot);
        let (effective, exact) = lethal_health_damage(hit, source, actor, amount);
        if !exact
            && health > 0
            && effective < health as f32
            && amount >= health as f32
            && !std::mem::replace(&mut self.recipe_hurt.reported_uncertain_lethal, true)
        {
            crate::logging::emit!(
                Warn,
                "rules",
                "on_lethal: native armor absorption is unknown for this damage source; ambiguous hits remain native"
            );
        }
        health > 0
            && effective >= health as f32
            && self.queue_rule_event(
                actor,
                receipt.enemy.map(|enemy| enemy.player),
                RuleEvent::Lethal { source },
                RuleReceipts {
                    self_health: Some(health),
                    ..Default::default()
                },
            )
    }
}

fn lethal_health_damage(hit: &damage::Damage, source: LethalSource, actor: crate::game::LivePlayer, amount: f32) -> (f32, bool) {
    if source != LethalSource::EnemyDamage || matches!(hit.hit_group, 6 | 7) {
        return (amount, true);
    }
    let armor = s2sdk::GetClientArmor(actor.slot);
    if armor <= 0 || (hit.hit_group == 1 && actor.helmet() == Ok(false)) {
        return (amount, true);
    }
    // The pre-hook reports damage before native armor. Its maximum absorption
    // is two damage points per armor point; read the weapon ratio when known.
    let minimum = (amount - 2.0 * armor as f32).max(0.0);
    if hit.weapon != -1
        && matches!(hit.weapon_kind, 1 | 2)
        && let Some(vdata) = unsafe { s2sdk::__s2sdk_GetWeaponVData }
        && let Some(field) = unsafe { s2sdk::__s2sdk_GetEntSchemaFloat2 }
    {
        let pointer = unsafe { vdata(hit.weapon) };
        if pointer != 0 {
            let ratio = unsafe { field(pointer, &Str::from_str("CCSWeaponBaseVData"), &Str::from_str("m_flArmorRatio"), 0) } as f32;
            if ratio.is_finite() && ratio > 0.0 {
                return ((amount * (ratio * 0.5).min(1.0)).max(minimum), true);
            }
        }
    }
    (minimum, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::LivePlayer;

    fn player(slot: i32, players: &mut funrounds_core::PlayerTracker) -> Participant {
        let round = funrounds_core::v2::RoundController::new(None, Default::default()).unwrap().generation();
        players.connect(slot);
        let player = players.spawn(slot, 1, 0x1001 + slot as u32).unwrap();
        Participant {
            task: PlayerTask { round, player },
            player: LivePlayer {
                slot,
                pawn_handle: player.pawn_handle as i32,
                controller_handle: 0x2001 + slot,
            },
        }
    }

    #[test]
    fn hurt_dedup_keeps_distinct_shots_in_the_same_tick() {
        let mut state = State::default();
        let mut players = funrounds_core::PlayerTracker::default();
        let actor = player(0, &mut players);
        let enemy = player(1, &mut players);
        let receipt = Receipt {
            actor,
            enemy: Some(enemy),
            id: HitId::Shot(42),
            hurt: true,
            hit: false,
            direct_firearm: true,
            lethal_source: None,
            fire: None,
        };
        state.source_tick(8);
        assert!(state.deduplicate(receipt).hurt);
        assert!(!state.deduplicate(receipt).hurt);
        assert!(
            state
                .deduplicate(Receipt {
                    id: HitId::Shot(43),
                    ..receipt
                })
                .hurt
        );
        state.source_tick(9);
        assert!(!state.deduplicate(receipt).hurt, "late replay belongs to the already-settled discharge");
    }

    #[test]
    fn shared_shot_dedup_has_one_hit_per_attacker_and_one_hurt_per_victim() {
        let mut state = State::default();
        let mut players = funrounds_core::PlayerTracker::default();
        let actor = player(0, &mut players);
        let enemy = player(1, &mut players);
        let other_victim = player(2, &mut players);
        let only_hurt = Receipt {
            actor,
            enemy: Some(enemy),
            id: HitId::Shot(42),
            hurt: true,
            hit: false,
            direct_firearm: false,
            lethal_source: None,
            fire: None,
        };
        let both = Receipt { hit: true, ..only_hurt };
        let receipts = [only_hurt, both, both, Receipt { actor: other_victim, ..both }];
        let actual = receipts.map(|receipt| {
            let receipt = state.deduplicate(receipt);
            (receipt.actor.player.slot, receipt.hurt, receipt.hit)
        });
        assert_eq!(actual, [(0, true, false), (0, false, true), (0, false, false), (2, true, false)]);
    }

    #[test]
    fn requires_the_original_life_to_lose_health() {
        assert!(lost_health(200, 156, 156));
        assert!(lost_health(156, 111, 111)); // The same AK hit reports dmg_health=44 for a 45 HP drop.
        assert!(!lost_health(90, 90, 90));
        assert!(!lost_health(90, 60, 61));
        assert!(!lost_health(90, 91, 91));
        assert!(lost_health(90, 0, 0));
    }

    #[test]
    fn lethal_sources_prefer_the_native_fall_or_burn_category() {
        assert_eq!(lethal_source(damage::DMG_FALL, true), Some(LethalSource::Fall));
        assert_eq!(lethal_source(damage::DMG_BURN, true), Some(LethalSource::Burn));
        assert_eq!(lethal_source(damage::DMG_BLAST, true), Some(LethalSource::EnemyDamage));
        assert_eq!(lethal_source(damage::DMG_BLAST, false), None);
    }
}
