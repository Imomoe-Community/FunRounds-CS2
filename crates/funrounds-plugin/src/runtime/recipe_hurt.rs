// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{EventCapabilities, Runtime, knife_strike::enemies, recipes::Participant};
use crate::{damage, game::DamagePlayers, s2sdk};
use funrounds_core::{HurtSource, LethalSource, PlayerTask};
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
    crate::capability::imports!(probe; __s2sdk_SetClientHealth, __s2sdk_GetEventInt);
    probe.require(events.damage && events.player_hurt, "player damage/player_hurt hooks");
    probe.require(damage::damage_frame_token_available(), "import:GetCurrentDamageFrameToken");
    probe.record("recipe_on_lethal", reasons)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HitId {
    Shot(u64),
    Frame(u64),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Receipt {
    pub(super) actor: Participant,
    pub(super) enemy: Option<Participant>,
    pub(super) id: HitId,
    pub(super) hurt: bool,
    pub(super) hit: bool,
    pub(super) lethal: bool,
}

#[derive(Clone, Copy)]
struct Contact {
    receipt: Receipt,
    before: i32,
}

#[derive(Default)]
pub(super) struct State {
    tick: Option<i32>,
    contacts: HashMap<u64, Contact>,
    settled: Vec<(i32, Receipt)>,
    // Delayed receipts keep their original shot ID even if replay spans frames.
    seen_hurt_shots: SeenShots,
    seen_hit_shots: SeenShots,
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

    fn settle(&mut self, tick: i32, mut receipt: Receipt) {
        if let HitId::Shot(shot) = receipt.id {
            receipt.hurt = receipt.hurt && first_shot(&mut self.seen_hurt_shots, receipt.actor, shot);
            receipt.hit = receipt.hit && receipt.enemy.is_some_and(|enemy| first_shot(&mut self.seen_hit_shots, enemy, shot));
        }
        if receipt.hurt || receipt.hit {
            self.settled.push((tick, receipt));
        }
    }

    pub(super) fn ready(&mut self, tick: i32) -> Vec<Receipt> {
        self.source_tick(tick);
        self.settled
            .extract_if(.., |(seen, _)| *seen < tick)
            .map(|(_, receipt)| receipt)
            .collect()
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(super) fn forget(&mut self, slot: i32) {
        self.contacts.retain(|_, contact| contact.receipt.actor.player.slot != slot);
        self.settled.retain_mut(|(_, receipt)| {
            receipt.hurt &= receipt.actor.player.slot != slot;
            receipt.hit &= receipt.enemy.is_some_and(|enemy| enemy.player.slot != slot);
            receipt.hurt || receipt.hit
        });
        self.seen_hurt_shots.remove(&slot);
        self.seen_hit_shots.remove(&slot);
    }
}

fn lost_health(before: i32, event_health: i32, live_health: i32) -> bool {
    // CS2 rounds dmg_health separately from the actual health transition.
    event_health == live_health && live_health > 0 && live_health < before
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
        let mode = self.recipe_mode()?;
        let capabilities = self.controller.capabilities();
        let (hurt, hit_trigger) = (
            mode.triggers.on_hurt.as_ref().filter(|_| capabilities.recipe_on_hurt).map(|v| v.source),
            mode.triggers.on_hit.as_ref().filter(|_| capabilities.recipe_on_hurt).map(|v| v.source),
        );
        let lethal = mode.triggers.on_lethal.as_ref().filter(|_| capabilities.recipe_on_lethal);
        if (hurt.is_none() && hit_trigger.is_none() && lethal.is_none())
            || hit.skip_plugin_rules
            || damage::inside_internal_damage()
            || super::shooting::inside_blast()
            || !hit.amount.is_finite()
            || hit.amount <= 0.0
        {
            return None;
        }
        let victim = players.victim?;
        let attacker = players.attacker.filter(|&attacker| enemies(victim, attacker));
        let lethal = lethal.is_some_and(|v| lethal_source(hit.damage_type, attacker.is_some()).is_some_and(|source| v.sources.contains(&source)));
        let frame = damage::current_damage_frame_token().filter(|frame| *frame != 0)?;
        let firearm = hit.is_native_firearm();
        let direct = attacker.is_some()
            && firearm
            && hurt.into_iter().chain(hit_trigger).any(|source| source == HurtSource::DirectFirearm)
            && direct_firearm_contact_available()
            && crate::imomoe_native_base::GetCurrentDirectFirearmSourceBearing().is_finite();
        // A real grenade or fire may still hurt after its owner dies. Retain
        // its source life; the selector admits enemy steps only if that life is live.
        let enemy = attacker.and_then(|player| {
            let task = self
                .players
                .damage_source_task(player.slot, self.controller.generation(), player.pawn_handle as u32)?;
            (self.controllers.get(&player.slot) == Some(&player.controller_handle)).then_some(Participant { player, task })
        });
        let id = if firearm && (hurt.is_some() || hit_trigger.is_some()) {
            enemy.and_then(|enemy| self.recipe_shot(enemy.player, hit.weapon)).map(HitId::Shot)
        } else {
            Some(HitId::Frame(frame))
        };
        let permits = |source| enemy.is_some() && id.is_some() && (source == HurtSource::EnemyDamage || direct);
        let (hurt, on_hit) = (hurt.is_some_and(permits), hit_trigger.is_some_and(permits));
        if !hurt && !on_hit && !lethal {
            return None;
        }
        Some(Receipt {
            actor: Participant::capture(self, victim)?,
            enemy,
            id: id.unwrap_or(HitId::Frame(frame)),
            hurt,
            hit: on_hit,
            lethal,
        })
    }

    pub(crate) fn observe_recipe_hurt(&mut self, receipt: Option<Receipt>) {
        let Some(receipt) = receipt else { return };
        let Some(frame) = damage::current_damage_frame_token().filter(|frame| *frame != 0) else {
            return;
        };
        self.recipe_hurt.source_tick(s2sdk::GetGameTickCount());
        self.recipe_hurt.contacts.entry(frame).or_insert(Contact {
            receipt,
            before: s2sdk::GetClientHealth(receipt.actor.player.slot),
        });
    }

    pub(super) fn settle_recipe_hurt(&mut self, raw: usize, victim: i32, attacker: i32) {
        if self
            .recipe_mode()
            .is_none_or(|mode| mode.triggers.on_hurt.is_none() && mode.triggers.on_hit.is_none() && mode.triggers.on_lethal.is_none())
        {
            return;
        }
        let Some(frame) = damage::current_damage_frame_token().filter(|frame| *frame != 0) else {
            return;
        };
        let tick = s2sdk::GetGameTickCount();
        self.recipe_hurt.source_tick(tick);
        let matches = |receipt: Receipt| receipt.actor.player.slot == victim && receipt.enemy.is_none_or(|enemy| enemy.player.slot == attacker);
        let contact = if damage::inside_internal_damage() {
            damage::take_delayed_recipe_receipt(frame, victim, attacker).map(|(receipt, before)| Contact { receipt, before })
        } else if self.recipe_hurt.contacts.get(&frame).is_some_and(|contact| matches(contact.receipt)) {
            self.recipe_hurt.contacts.remove(&frame)
        } else {
            None
        };
        let Some(Contact { receipt, before }) = contact else { return };
        let after = s2sdk::GetEventInt(raw, &Str::from_str("health"));
        let hp = s2sdk::GetClientHealth(victim);
        if receipt.actor.current(self) && lost_health(before, after, hp) {
            self.recipe_hurt.settle(tick, receipt);
        } else if receipt.lethal && before > 0 && after <= 0 && hp <= 0 && self.effects_ready {
            let actor = receipt.actor;
            if self.combat_task(actor.player) == Some(actor.task)
                && actor.player.pawn_controller().is_some()
                && s2sdk::GetEntSchema2(
                    s2sdk::EntHandleToEntPointer(actor.player.pawn_handle),
                    &Str::from_str("CBaseEntity"),
                    &Str::from_str("m_lifeState"),
                    0,
                ) == 0
            {
                self.rescue_with_recipe(receipt, frame);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::LivePlayer;

    fn player(slot: i32, players: &mut funrounds_core::PlayerTracker) -> Participant {
        let round = funrounds_core::RoundController::new(None, Default::default()).unwrap().generation();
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
    fn gun_batch_waits_for_all_pellets_and_keeps_distinct_shots_in_the_same_tick() {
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
            lethal: false,
        };
        state.settle(8, receipt);
        state.settle(8, receipt);
        state.settle(
            8,
            Receipt {
                id: HitId::Shot(43),
                ..receipt
            },
        );
        assert!(state.ready(8).is_empty());
        let ready = state.ready(9);
        assert_eq!(ready.iter().map(|hit| hit.id).collect::<Vec<_>>(), [HitId::Shot(42), HitId::Shot(43)]);
        state.settle(9, receipt);
        assert!(state.ready(10).is_empty(), "late replay belongs to the already-settled discharge");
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
            lethal: false,
        };
        let both = Receipt { hit: true, ..only_hurt };
        state.settle(8, only_hurt);
        state.settle(8, both);
        state.settle(8, both);
        state.settle(8, Receipt { actor: other_victim, ..both });
        let ready = state.ready(9);
        assert_eq!(
            ready.iter().map(|r| (r.actor.player.slot, r.hurt, r.hit)).collect::<Vec<_>>(),
            [(0, true, false), (0, false, true), (2, true, false)]
        );
    }

    #[test]
    fn requires_the_original_life_to_lose_health_and_survive() {
        assert!(lost_health(200, 156, 156));
        assert!(lost_health(156, 111, 111)); // The same AK hit reports dmg_health=44 for a 45 HP drop.
        assert!(!lost_health(90, 90, 90));
        assert!(!lost_health(90, 60, 61));
        assert!(!lost_health(90, 91, 91));
        assert!(!lost_health(90, 0, 0));
    }

    #[test]
    fn lethal_sources_prefer_the_native_fall_or_burn_category() {
        assert_eq!(lethal_source(damage::DMG_FALL, true), Some(LethalSource::Fall));
        assert_eq!(lethal_source(damage::DMG_BURN, true), Some(LethalSource::Burn));
        assert_eq!(lethal_source(damage::DMG_BLAST, true), Some(LethalSource::EnemyDamage));
        assert_eq!(lethal_source(damage::DMG_BLAST, false), None);
    }
}
