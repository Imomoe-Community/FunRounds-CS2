// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::RoundGeneration;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayerIdentity {
    pub slot: i32,
    connection: u64,
    life: u64,
    last_spawn: Option<u64>,
    pending_pawn: bool,
    team_rebound: bool,
    pub pawn_handle: u32,
}

impl PlayerIdentity {
    pub fn connection_generation(self) -> u64 {
        self.connection
    }

    /// Does this bound pawn belong to the first spawn after the captured death?
    pub fn is_spawn_after(self, dead: Self) -> bool {
        self.same_connection(dead)
            && dead.pawn_handle == u32::MAX
            && !dead.pending_pawn
            && self.pawn_handle != u32::MAX
            && dead.life.checked_add(1) == Some(self.life)
            && self.last_spawn.is_some()
    }

    pub fn same_connection(self, other: Self) -> bool {
        self.slot == other.slot && self.connection == other.connection
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayerTask {
    pub round: RoundGeneration,
    pub player: PlayerIdentity,
}

#[derive(Default)]
pub struct PlayerTracker {
    players: HashMap<i32, PlayerIdentity>,
    next_connection: u64,
}

#[derive(Debug, Default)]
pub struct TeamkillCounter {
    count: u32,
    seen_victims: Vec<PlayerIdentity>,
}

impl TeamkillCounter {
    /// Counts a distinct victim life once and resets the count when `limit` is reached.
    /// Seen identities remain recorded until the caller replaces or drops this counter.
    pub fn record(&mut self, victim: PlayerIdentity, limit: u32) -> bool {
        if limit == 0 || self.seen_victims.contains(&victim) {
            return false;
        }
        self.seen_victims.push(victim);
        self.count = self.count.saturating_add(1);
        if self.count >= limit {
            self.count = 0;
            true
        } else {
            false
        }
    }
}

impl PlayerTracker {
    pub fn connect(&mut self, slot: i32) -> bool {
        if slot < 0 || self.players.contains_key(&slot) {
            return false;
        }
        self.next_connection = self.next_connection.checked_add(1).expect("connection generation exhausted");
        self.players.insert(
            slot,
            PlayerIdentity {
                slot,
                connection: self.next_connection,
                life: 0,
                last_spawn: None,
                pending_pawn: false,
                team_rebound: false,
                pawn_handle: u32::MAX,
            },
        );
        true
    }

    // A team change or death can retire a life before another spawn in the same tick.
    pub fn spawn(&mut self, slot: i32, spawn_key: u64, pawn_handle: u32) -> Option<PlayerIdentity> {
        let player = self.players.get_mut(&slot)?;
        let life_is_active = player.pending_pawn || player.pawn_handle != u32::MAX;
        let replacement = player.team_rebound && pawn_handle != u32::MAX && pawn_handle != player.pawn_handle;
        if player
            .last_spawn
            .is_some_and(|previous| spawn_key < previous || (spawn_key == previous && life_is_active && !replacement))
        {
            return None;
        }
        player.life = player.life.checked_add(1).expect("life generation exhausted");
        player.last_spawn = Some(spawn_key);
        player.pawn_handle = pawn_handle;
        player.pending_pawn = pawn_handle == u32::MAX;
        player.team_rebound = false;
        (pawn_handle != u32::MAX).then_some(*player)
    }

    pub fn pending_identity(&self, slot: i32) -> Option<PlayerIdentity> {
        self.players.get(&slot).copied().filter(|player| player.pending_pawn)
    }

    pub fn bind_spawn(&mut self, expected: PlayerIdentity, pawn_handle: u32) -> Option<PlayerIdentity> {
        let player = self.players.get_mut(&expected.slot)?;
        if *player != expected || !player.pending_pawn || pawn_handle == u32::MAX {
            return None;
        }
        player.pawn_handle = pawn_handle;
        player.pending_pawn = false;
        Some(*player)
    }

    /// Bind an existing connection to the pawn it has just taken over.
    /// The expected identity is captured when the takeover event arrives so a later
    /// spawn, disconnect, or slot reuse cannot bind a different life to that event.
    pub fn takeover_identity(&self, expected: PlayerIdentity, pawn_handle: u32) -> Option<PlayerIdentity> {
        if pawn_handle == u32::MAX {
            return None;
        }
        let current = self.players.get(&expected.slot).copied()?;
        if current != expected {
            return None;
        }
        if current.pawn_handle == pawn_handle && !current.pending_pawn {
            return Some(current);
        }
        Some(PlayerIdentity {
            life: current.life.checked_add(1).expect("life generation exhausted"),
            pawn_handle,
            pending_pawn: false,
            team_rebound: false,
            ..current
        })
    }

    pub fn takeover(&mut self, expected: PlayerIdentity, pawn_handle: u32) -> Option<PlayerIdentity> {
        let adopted = self.takeover_identity(expected, pawn_handle)?;
        for (slot, player) in &mut self.players {
            if *slot != expected.slot && player.pawn_handle == pawn_handle {
                player.life = player.life.checked_add(1).expect("life generation exhausted");
                player.pawn_handle = u32::MAX;
                player.pending_pawn = false;
            }
        }
        self.players.insert(expected.slot, adopted);
        Some(adopted)
    }

    pub fn death(&mut self, slot: i32) -> bool {
        let Some(player) = self.players.get_mut(&slot) else {
            return false;
        };
        if player.pawn_handle == u32::MAX && !player.pending_pawn {
            return false;
        }
        player.life = player.life.checked_add(1).expect("life generation exhausted");
        player.pawn_handle = u32::MAX;
        player.pending_pawn = false;
        true
    }

    /// A live team switch retires the old life without manufacturing a spawn.
    pub fn change_team(&mut self, slot: i32, retains_live_pawn: bool) {
        if !retains_live_pawn {
            self.death(slot);
        } else if let Some(player) = self.players.get_mut(&slot) {
            player.life = player.life.checked_add(1).expect("life generation exhausted");
            player.team_rebound = true;
        }
    }

    pub fn disconnect(&mut self, slot: i32) -> bool {
        self.players.remove(&slot).is_some()
    }

    pub fn identity(&self, slot: i32) -> Option<PlayerIdentity> {
        self.players.get(&slot).copied().filter(|player| player.pawn_handle != u32::MAX)
    }

    pub fn pawn_owners(&self, pawn_handle: u32) -> Vec<i32> {
        if pawn_handle == u32::MAX {
            return Vec::new();
        }
        self.players
            .values()
            .filter_map(|player| (player.pawn_handle == pawn_handle && !player.pending_pawn).then_some(player.slot))
            .collect()
    }

    pub fn connection_identity(&self, slot: i32) -> Option<PlayerIdentity> {
        self.players.get(&slot).copied()
    }

    pub fn validates_connection(&self, expected: PlayerIdentity) -> bool {
        self.players
            .get(&expected.slot)
            .is_some_and(|current| current.connection == expected.connection)
    }

    pub fn respawn_task(&self, slot: i32, round: RoundGeneration) -> Option<PlayerTask> {
        let player = self.players.get(&slot).copied()?;
        (!player.pending_pawn && player.pawn_handle == u32::MAX).then_some(PlayerTask { round, player })
    }

    pub fn validates_respawn(&self, task: PlayerTask, round: RoundGeneration) -> bool {
        task.round == round
            && task.player.pawn_handle == u32::MAX
            && self
                .players
                .get(&task.player.slot)
                .is_some_and(|player| *player == task.player && !player.pending_pawn)
    }

    // The adapter must also resolve this handle and validate it against the live engine pawn.
    pub fn validates(&self, task: PlayerTask, round: RoundGeneration, live_pawn_handle: u32) -> bool {
        task.round == round && task.player.pawn_handle == live_pawn_handle && self.identity(task.player.slot) == Some(task.player)
    }

    // A reflected hit may retain a dead source, but never a respawned/reconnected source.
    pub fn validates_damage_source(&self, task: PlayerTask, round: RoundGeneration, live_pawn_handle: u32) -> bool {
        task.round == round
            && task.player.pawn_handle != u32::MAX
            && task.player.pawn_handle == live_pawn_handle
            && self.players.get(&task.player.slot).is_some_and(|current| {
                *current == task.player
                    || current.connection == task.player.connection
                        && current.last_spawn == task.player.last_spawn
                        && task.player.life.checked_add(1) == Some(current.life)
                        && current.pawn_handle == u32::MAX
                        && !current.pending_pawn
            })
    }

    pub fn damage_source_task(&self, slot: i32, round: RoundGeneration, live_pawn_handle: u32) -> Option<PlayerTask> {
        if live_pawn_handle == u32::MAX {
            return None;
        }
        let current = *self.players.get(&slot)?;
        let player = if current.pawn_handle == live_pawn_handle && !current.pending_pawn {
            current
        } else if current.pawn_handle == u32::MAX && !current.pending_pawn && current.last_spawn.is_some() {
            PlayerIdentity {
                life: current.life.checked_sub(1)?,
                pawn_handle: live_pawn_handle,
                pending_pawn: false,
                ..current
            }
        } else {
            return None;
        };
        let task = PlayerTask { round, player };
        self.validates_damage_source(task, round, live_pawn_handle).then_some(task)
    }

    pub fn clear(&mut self) {
        self.players.clear();
    }
}

#[cfg(all(test, feature = "legacy-v1-migrate"))]
mod tests {
    use super::*;

    #[test]
    fn teamkill_counter_deduplicates_lives_and_resets_after_each_threshold() {
        let mut players = PlayerTracker::default();
        for slot in 1..=4 {
            players.connect(slot);
        }
        let victims: Vec<_> = (1..=4).map(|slot| players.spawn(slot, 1, 0x1000 + slot as u32).unwrap()).collect();
        let mut counter = TeamkillCounter::default();

        assert!(!counter.record(victims[0], 2));
        assert!(!counter.record(victims[0], 2), "duplicate death events do not count twice");
        assert!(counter.record(victims[1], 2));
        assert!(!counter.record(victims[0], 2), "threshold reset does not forget already-counted victims");
        assert!(!counter.record(victims[2], 2));
        assert!(counter.record(victims[3], 2));
        assert!(!counter.record(victims[0], 1));
        assert!(!counter.record(victims[2], 0));
    }
    use crate::{
        Capabilities,
        v2::{Config, RoundController},
    };
    use rand::{SeedableRng, rngs::StdRng};

    #[test]
    fn reflected_damage_source_can_die_but_cannot_respawn_reconnect_or_change_round() {
        let mut players = PlayerTracker::default();
        let mut rounds = RoundController::new(None, Capabilities::default()).unwrap();
        let round = rounds.generation();
        players.connect(0);
        let task = PlayerTask {
            round,
            player: players.spawn(0, 1, 0x4001).unwrap(),
        };
        assert!(players.validates_damage_source(task, round, 0x4001));
        players.death(0);
        assert!(!players.validates(task, round, 0x4001));
        assert!(players.validates_damage_source(task, round, 0x4001));
        assert!(!players.validates_damage_source(task, round, 0x8001));
        let dead_task = players.damage_source_task(0, round, 0x4001).unwrap();
        assert_eq!(dead_task, task);
        rounds.reset();
        assert!(!players.validates_damage_source(task, rounds.generation(), 0x4001));
        players.spawn(0, 2, 0x4001);
        assert!(!players.validates_damage_source(task, round, 0x4001));
        let respawned_task = players.damage_source_task(0, round, 0x4001).unwrap();
        assert_ne!(respawned_task, task);
        players.death(0);
        assert!(!players.validates_damage_source(task, round, 0x4001));
        players.disconnect(0);
        players.connect(0);
        assert!(players.damage_source_task(0, round, 0x4001).is_none());
        players.spawn(0, 1, 0x4001);
        assert!(!players.validates_damage_source(task, round, 0x4001));
    }

    #[test]
    fn delayed_source_task_requires_a_spawned_current_or_dead_life() {
        let mut players = PlayerTracker::default();
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        players.connect(0);
        assert!(players.damage_source_task(0, round, 0x4001).is_none());
        let alive = players.spawn(0, 1, 0x4001).unwrap();
        assert_eq!(players.damage_source_task(0, round, 0x4001), Some(PlayerTask { round, player: alive }));
        assert!(players.damage_source_task(0, round, 0x8001).is_none());
        players.death(0);
        assert_eq!(players.damage_source_task(0, round, 0x4001), Some(PlayerTask { round, player: alive }));
        players.spawn(0, 2, u32::MAX);
        assert!(players.damage_source_task(0, round, 0x4001).is_none());
    }

    #[test]
    fn connection_tasks_survive_lives_but_not_disconnect_or_slot_reuse() {
        let mut players = PlayerTracker::default();
        players.connect(0);
        let welcome = players.connection_identity(0).unwrap();
        players.spawn(0, 1, 100);
        assert!(players.validates_connection(welcome));
        players.death(0);
        assert!(players.validates_connection(welcome));
        players.spawn(0, 2, 101);
        assert!(players.validates_connection(welcome));
        players.disconnect(0);
        assert!(!players.validates_connection(welcome));
        players.connect(0);
        players.spawn(0, 3, 100);
        assert!(!players.validates_connection(welcome));
    }

    #[test]
    fn reconnect_respawn_death_and_entity_reuse_reject_old_tasks() {
        let mut players = PlayerTracker::default();
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        assert!(players.connect(0));
        assert!(!players.connect(0));
        assert!(players.identity(0).is_none());
        assert!(players.spawn(0, 0, u32::MAX).is_none());
        let first = PlayerTask {
            round,
            player: players.spawn(0, 1, 0x4001).unwrap(),
        };
        assert!(players.validates(first, round, 0x4001));
        assert!(!players.validates(first, round, 0x8001));
        let second = PlayerTask {
            round,
            player: players.spawn(0, 2, 0x4001).unwrap(),
        };
        assert!(!players.validates(first, round, 0x4001));
        assert!(players.validates(second, round, 0x4001));
        assert!(players.spawn(0, 2, 0x4001).is_none());
        assert!(players.spawn(0, 1, 0x4001).is_none());
        assert!(players.validates(second, round, 0x4001));
        assert!(players.death(0));
        assert!(!players.death(0));
        assert!(!players.validates(second, round, 0x4001));
        assert!(players.disconnect(0));
        assert!(!players.disconnect(0));
        players.connect(0);
        let third = PlayerTask {
            round,
            player: players.spawn(0, 1, 0x4001).unwrap(),
        };
        assert_ne!(third.player, first.player);
        assert!(!players.validates(first, round, 0x4001));
        players.clear();
        players.connect(0);
        assert_ne!(players.spawn(0, 1, 0x4001).unwrap(), third.player);
    }

    #[test]
    fn round_end_disable_and_map_change_invalidate_player_tasks() {
        let config = Config::parse(include_str!("../../../tests/fixtures/configs/minimal.jsonc")).unwrap();
        let capabilities = Capabilities {
            bomb_tracking: true,
            equipment: true,
            clear_weapons: true,
            give_weapons: true,
            give_knife: true,
            health: true,
            armor: true,
            gravity: true,
            speed: true,
            helmet: true,
            ..Capabilities::default()
        };
        let mut controller = RoundController::new(Some(config), capabilities).unwrap();
        let mut rng = StdRng::seed_from_u64(0);
        let mut players = PlayerTracker::default();
        players.connect(0);
        let player = players.spawn(0, 1, 0x4001).unwrap();
        for key in 0..3 {
            controller.start_round(controller.round_key(key), false, &mut rng);
            let task = PlayerTask {
                round: controller.generation(),
                player,
            };
            assert!(players.validates(task, controller.generation(), player.pawn_handle));
            match key {
                0 => {
                    controller.end_round(controller.round_key(key));
                }
                1 => {
                    controller.set_enabled(false);
                }
                _ => controller.reset(),
            }
            assert!(!players.validates(task, controller.generation(), player.pawn_handle));
            controller.set_enabled(true);
        }
        assert!(!players.connect(-1));
        assert!(players.spawn(99, 1, 0x4001).is_none());
    }

    #[test]
    fn invalid_pawn_at_a_new_spawn_still_invalidates_the_old_life() {
        let mut players = PlayerTracker::default();
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        players.connect(0);
        let old = PlayerTask {
            round,
            player: players.spawn(0, 1, 0x4001).unwrap(),
        };
        assert!(players.spawn(0, 2, u32::MAX).is_none());
        assert!(players.identity(0).is_none());
        assert!(!players.validates(old, round, 0x4001));
        assert!(players.spawn(0, 1, 0x4001).is_none());
    }

    #[test]
    fn binding_a_pending_pawn_preserves_the_spawn_and_rejects_stale_lives() {
        let mut players = PlayerTracker::default();
        players.connect(0);
        players.spawn(0, 1, u32::MAX);
        let pending = players.pending_identity(0).unwrap();
        assert!(players.bind_spawn(pending, u32::MAX).is_none());
        let bound = players.bind_spawn(pending, 0x4001).unwrap();
        assert_eq!(bound.life, pending.life);
        assert_eq!(bound.last_spawn, pending.last_spawn);
        assert!(players.pending_identity(0).is_none());
        assert!(players.bind_spawn(pending, 0x4001).is_none());
        players.spawn(0, 2, u32::MAX);
        let old_life = players.pending_identity(0).unwrap();
        players.spawn(0, 3, u32::MAX);
        assert!(players.bind_spawn(old_life, 0x4001).is_none());
        let old_connection = players.pending_identity(0).unwrap();
        players.disconnect(0);
        players.connect(0);
        players.spawn(0, 3, u32::MAX);
        assert!(players.bind_spawn(old_connection, 0x4001).is_none());
        let dead = players.pending_identity(0).unwrap();
        assert!(players.death(0));
        assert!(players.bind_spawn(dead, 0x4001).is_none());
        assert!(players.pending_identity(0).is_none());
    }

    #[test]
    fn a_retired_life_does_not_block_a_new_spawn_in_the_same_tick() {
        let mut players = PlayerTracker::default();
        players.connect(0);
        players.spawn(0, 10, u32::MAX);
        let warmup = players.pending_identity(0).unwrap();
        assert!(players.spawn(0, 10, 0x4001).is_none());
        assert_eq!(players.pending_identity(0), Some(warmup));

        assert!(players.death(0));
        assert!(players.spawn(0, 9, 0x4001).is_none());
        let live = players.spawn(0, 10, 0x8001).unwrap();
        assert_ne!(warmup.life, live.life);
        assert!(players.bind_spawn(warmup, 0x4001).is_none());
        assert!(players.spawn(0, 10, 0x4001).is_none());
        assert_eq!(players.identity(0), Some(live));
    }

    #[test]
    fn a_live_team_switch_only_accepts_a_distinct_same_tick_spawn() {
        let mut players = PlayerTracker::default();
        players.connect(0);
        let first = players.spawn(0, 10, 0x4001).unwrap();
        players.change_team(0, true);
        let switched = players.identity(0).unwrap();
        assert_ne!(switched, first);
        assert_eq!(switched.pawn_handle, first.pawn_handle);
        assert!(players.spawn(0, 10, first.pawn_handle).is_none());
        assert!(players.spawn(0, 10, u32::MAX).is_none());
        assert!(players.spawn(0, 9, 0x8001).is_none());
        let replacement = players.spawn(0, 10, 0x8001).unwrap();
        assert_eq!(replacement.pawn_handle, 0x8001);
        assert_ne!(replacement, switched);
        assert!(players.spawn(0, 10, 0x8001).is_none());
        assert!(players.spawn(0, 10, 0x4001).is_none());

        players.change_team(0, true);
        let rebound = players.identity(0).unwrap();
        players.death(0);
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        assert_eq!(
            players.damage_source_task(0, round, rebound.pawn_handle),
            Some(PlayerTask { round, player: rebound })
        );
    }

    #[test]
    fn bot_takeover_binds_the_current_pawn_without_reviving_stale_tasks() {
        let mut players = PlayerTracker::default();
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        players.connect(2);
        players.connect(5);
        players.connect(7);
        let bot = players.spawn(5, 10, 0x5001).unwrap();
        let other_bot = players.spawn(7, 11, 0x5001).unwrap();
        let old_human = players.spawn(2, 20, 0x2001).unwrap();
        let bot_task = PlayerTask { round, player: bot };
        let other_bot_task = PlayerTask { round, player: other_bot };
        let old_human_task = PlayerTask { round, player: old_human };
        let takeover_event = players.connection_identity(2).unwrap();

        let mut owners = players.pawn_owners(bot.pawn_handle);
        owners.sort_unstable();
        assert_eq!(owners, vec![5, 7]);
        let adopted = players.takeover(takeover_event, bot.pawn_handle).unwrap();
        let adopted_task = PlayerTask { round, player: adopted };
        assert_ne!(adopted, old_human);
        assert_eq!(adopted.pawn_handle, bot.pawn_handle);
        assert!(players.validates(adopted_task, round, bot.pawn_handle));
        assert!(!players.validates(old_human_task, round, old_human.pawn_handle));
        assert!(!players.validates(bot_task, round, bot.pawn_handle));
        assert!(!players.validates(other_bot_task, round, other_bot.pawn_handle));
        assert_eq!(players.pawn_owners(bot.pawn_handle), vec![2]);

        assert!(players.takeover(takeover_event, 0x6001).is_none());
        assert!(players.takeover(adopted, 0x6001).is_some());
        assert!(!players.validates(adopted_task, round, bot.pawn_handle));
        assert!(players.takeover(takeover_event, 0x5001).is_none());
    }

    #[test]
    fn delayed_respawn_tasks_expire_after_respawn_disconnect_or_round_change() {
        let mut players = PlayerTracker::default();
        let mut rounds = RoundController::new(None, Capabilities::default()).unwrap();
        let round = rounds.generation();
        assert!(players.connect(0));
        let connected = players.respawn_task(0, round).unwrap();
        assert_eq!(connected.player.last_spawn, None);
        assert!(players.validates_respawn(connected, round));
        assert!(players.spawn(0, 1, 0x4001).is_some());
        assert!(players.death(0));
        let task = players.respawn_task(0, round).unwrap();
        assert!(players.validates_respawn(task, round));
        assert!(!players.validates(task, round, u32::MAX));

        players.spawn(0, 2, 0x4001);
        assert!(!players.validates_respawn(task, round));
        assert!(players.death(0));
        let disconnected = players.respawn_task(0, round).unwrap();
        assert!(players.disconnect(0));
        assert!(!players.validates_respawn(disconnected, round));

        players.connect(0);
        players.spawn(0, 1, 0x4001);
        players.death(0);
        let old_round_task = players.respawn_task(0, round).unwrap();
        rounds.reset();
        assert_ne!(rounds.generation(), round);
        assert!(!players.validates_respawn(old_round_task, rounds.generation()));
    }

    #[test]
    fn pending_initial_spawn_cannot_be_mistaken_for_a_dead_players_respawn() {
        let mut players = PlayerTracker::default();
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        players.connect(0);
        assert!(players.spawn(0, 1, u32::MAX).is_none());
        assert!(players.respawn_task(0, round).is_none());
        let pending = PlayerTask {
            round,
            player: players.pending_identity(0).unwrap(),
        };
        assert!(!players.validates_respawn(pending, round));
    }

    #[test]
    fn joined_but_never_spawned_dead_player_can_be_respawned() {
        let mut players = PlayerTracker::default();
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        players.connect(0);

        let task = players.respawn_task(0, round).unwrap();
        assert_eq!(task.player.last_spawn, None);
        assert_eq!(task.player.pawn_handle, u32::MAX);
        assert!(players.validates_respawn(task, round));

        let pending = players.spawn(0, 1, u32::MAX);
        assert!(pending.is_none());
        assert!(players.respawn_task(0, round).is_none());
        assert!(!players.validates_respawn(task, round));
    }
}
