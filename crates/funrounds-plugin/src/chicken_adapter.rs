// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::HashMap;

use funrounds_core::{
    ChickenConfig, ChickenEatError, ChickenEatOutcome, ChickenEatingState, PlayerIdentity, PlayerTask, PlayerTracker, RoundGeneration,
};
use rand::Rng;

#[derive(Clone, Debug)]
struct EatingLife {
    task: PlayerTask,
    base_health: i32,
    stomach: ChickenEatingState,
}

#[derive(Clone, Copy, Debug)]
struct Grudge {
    connection: PlayerIdentity,
    count: u32,
}

/// Owns life-bound digestion and connection-bound chicken grudges.
///
/// Callers must validate `task` against the live engine pawn before passing it here. Spawn
/// events replace stale lives idempotently, and a confirmed BOT takeover moves only the same
/// full pawn's state to its new task identity.
#[derive(Default)]
pub(crate) struct ChickenAdapter {
    lives: HashMap<i32, EatingLife>,
    grudges: HashMap<i32, Grudge>,
}

impl ChickenAdapter {
    /// Start a life, preserving state if the exact same identity is observed again.
    /// Returns true when a new life replaced the previous entry for this slot.
    pub(crate) fn observe_life(&mut self, task: PlayerTask, base_health: i32) -> bool {
        if self.lives.get(&task.player.slot).is_some_and(|life| life.task == task) {
            return false;
        }
        if base_health <= 0 {
            return false;
        }
        self.lives.insert(
            task.player.slot,
            EatingLife {
                task,
                base_health,
                stomach: ChickenEatingState::new(task),
            },
        );
        true
    }

    /// Move an existing stomach to a confirmed controller identity for the same pawn.
    /// The caller is responsible for validating the adopted identity against PlayerTracker and
    /// the live engine pawn before this method is called.
    pub(crate) fn takeover(&mut self, previous: PlayerTask, adopted: PlayerTask) -> bool {
        let Some(life) = self.lives.get(&previous.player.slot) else {
            return false;
        };
        if life.task != previous {
            return false;
        }
        let base_health = life.base_health;
        let mut stomach = life.stomach.clone();
        if !stomach.rebind_takeover(adopted) {
            return false;
        }

        if previous.player.slot != adopted.player.slot {
            self.lives.remove(&previous.player.slot);
        }
        self.lives.insert(
            adopted.player.slot,
            EatingLife {
                task: adopted,
                base_health,
                stomach,
            },
        );
        true
    }

    /// Adopt a current controller identity when the same full pawn was previously tracked by
    /// another controller. Used only after the player tracker confirms the engine takeover.
    pub(crate) fn takeover_pawn(&mut self, adopted: PlayerTask) -> bool {
        let previous = self
            .lives
            .values()
            .find(|life| {
                life.task.round == adopted.round
                    && life.task.player.slot != adopted.player.slot
                    && life.task.player.pawn_handle == adopted.player.pawn_handle
            })
            .map(|life| life.task);
        previous.is_some_and(|previous| self.takeover(previous, adopted))
    }

    /// Apply one accepted chicken interaction. `task` must be the current validated life.
    pub(crate) fn consume(
        &mut self,
        task: PlayerTask,
        health: (i32, i32),
        now: f64,
        config: ChickenConfig,
        prior_grudge: u32,
        rng: &mut impl Rng,
    ) -> Result<ChickenEatOutcome, ChickenAdapterError> {
        let life = self.current_life_mut(task)?;
        if !config.eating.enabled {
            life.stomach.reset();
        }
        life.stomach
            .consume_with_grudge(task, health, now, config, prior_grudge, rng)
            .map_err(ChickenAdapterError::Eating)
    }

    /// Grudges belong to a connection, not to the current stomach or pawn life.
    pub(crate) fn grudge(&self, player: PlayerIdentity, players: &PlayerTracker) -> u32 {
        self.grudges
            .get(&player.slot)
            .filter(|entry| players.validates_connection(player) && players.validates_connection(entry.connection))
            .map_or(0, |entry| entry.count)
    }

    pub(crate) fn record_chicken_harm(&mut self, player: PlayerIdentity, players: &PlayerTracker) {
        if !players.validates_connection(player) {
            return;
        }
        let prior = self.grudge(player, players);
        self.grudges.insert(
            player.slot,
            Grudge {
                connection: player,
                count: prior.saturating_add(1),
            },
        );
    }

    /// Settle one confirmed chicken-caused death for this connection.
    pub(crate) fn forgive_revenge(&mut self, player: PlayerIdentity, players: &PlayerTracker) {
        if !players.validates_connection(player) {
            return;
        }
        if let Some(entry) = self.grudges.get_mut(&player.slot)
            && players.validates_connection(entry.connection)
        {
            entry.count = entry.count.saturating_sub(1);
        }
    }

    /// Advance digestion for a current life. Disabling eating clears its stomach immediately.
    pub(crate) fn digest_due(&mut self, task: PlayerTask, now: f64, config: ChickenConfig) -> Result<u32, ChickenAdapterError> {
        let life = self.current_life_mut(task)?;
        if !config.eating.enabled {
            life.stomach.reset();
            return Ok(0);
        }
        life.stomach
            .digest_due(task, now, config.eating.digestion_seconds)
            .map_err(ChickenAdapterError::Eating)
    }

    /// Clear a life only when the caller's identity still owns that slot.
    pub(crate) fn clear_life(&mut self, task: PlayerTask) -> bool {
        if self.lives.get(&task.player.slot).is_some_and(|life| life.task == task) {
            self.lives.remove(&task.player.slot);
            true
        } else {
            false
        }
    }

    pub(crate) fn clear_slot(&mut self, slot: i32) {
        self.lives.remove(&slot);
    }

    /// Reset digestion without discarding the spawn-health baseline shared with healthshots.
    pub(crate) fn clear_eating(&mut self) {
        for life in self.lives.values_mut() {
            life.stomach.reset();
        }
    }

    /// Keep only state from the active round; all older round tasks become invalid together.
    pub(crate) fn retain_round(&mut self, round: RoundGeneration) {
        self.lives.retain(|_, life| life.task.round == round);
    }

    pub(crate) fn undigested(&self, task: PlayerTask) -> Result<u32, ChickenAdapterError> {
        let life = self.current_life(task)?;
        Ok(life.stomach.undigested())
    }

    pub(crate) fn base_health(&self, task: PlayerTask) -> Result<i32, ChickenAdapterError> {
        Ok(self.current_life(task)?.base_health)
    }

    fn current_life(&self, task: PlayerTask) -> Result<&EatingLife, ChickenAdapterError> {
        match self.lives.get(&task.player.slot) {
            Some(life) if life.task == task => Ok(life),
            Some(_) => Err(ChickenAdapterError::StaleLife),
            None => Err(ChickenAdapterError::MissingLife),
        }
    }

    fn current_life_mut(&mut self, task: PlayerTask) -> Result<&mut EatingLife, ChickenAdapterError> {
        match self.lives.get_mut(&task.player.slot) {
            Some(life) if life.task == task => Ok(life),
            Some(_) => Err(ChickenAdapterError::StaleLife),
            None => Err(ChickenAdapterError::MissingLife),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChickenAdapterError {
    MissingLife,
    StaleLife,
    Eating(ChickenEatError),
}

#[cfg(test)]
mod tests {
    use super::{ChickenAdapter, ChickenAdapterError};
    use funrounds_core::v2::RoundController;
    use funrounds_core::{Capabilities, ChickenConfig, ChickenEatOutcome, PlayerTask, PlayerTracker};
    use rand::{SeedableRng, rngs::StdRng};

    fn setup() -> (RoundController, PlayerTracker) {
        (RoundController::new(None, Capabilities::default()).unwrap(), PlayerTracker::default())
    }

    fn task(players: &mut PlayerTracker, slot: i32, spawn_key: u64, pawn: u32, round: funrounds_core::RoundGeneration) -> PlayerTask {
        players.connect(slot);
        PlayerTask {
            round,
            player: players.spawn(slot, spawn_key, pawn).unwrap(),
        }
    }

    #[test]
    fn spawn_replaces_stale_life_and_stale_cleanup_cannot_clear_reused_slot() {
        let (rounds, mut players) = setup();
        let round = rounds.generation();
        let first = task(&mut players, 2, 10, 0x2001, round);
        let mut adapter = ChickenAdapter::default();
        assert!(adapter.observe_life(first, 100));
        assert!(!adapter.observe_life(first, 75));
        assert_eq!(adapter.base_health(first), Ok(100));

        let second = PlayerTask {
            round,
            player: players.spawn(2, 11, 0x2002).unwrap(),
        };
        assert!(adapter.observe_life(second, 125));
        assert_eq!(adapter.base_health(second), Ok(125));
        assert_eq!(adapter.undigested(second), Ok(0));
        assert_eq!(adapter.undigested(first), Err(ChickenAdapterError::StaleLife));
        assert!(!adapter.clear_life(first));
        assert_eq!(adapter.undigested(second), Ok(0));
        assert!(adapter.clear_life(second));
        assert_eq!(adapter.undigested(second), Err(ChickenAdapterError::MissingLife));
    }

    #[test]
    fn confirmed_same_pawn_takeover_moves_digestion_without_adopting_stale_tasks() {
        let (rounds, mut players) = setup();
        let round = rounds.generation();
        let bot = task(&mut players, 5, 10, 0x5001, round);
        players.connect(2);
        let controller = players.connection_identity(2).unwrap();
        let adopted_identity = players.takeover(controller, bot.player.pawn_handle).unwrap();
        let adopted = PlayerTask {
            round,
            player: adopted_identity,
        };

        let mut adapter = ChickenAdapter::default();
        assert!(adapter.observe_life(bot, 200));
        let mut config = ChickenConfig::default();
        config.eating.heal.percent = funrounds_core::ChickenPercentRange { min: 0.0, max: 0.0 };
        let mut rng = StdRng::seed_from_u64(12);
        assert_eq!(
            adapter.consume(bot, (100, 100), 0.0, config, 0, &mut rng),
            Ok(ChickenEatOutcome::Heal { health: 100, healed: 0 })
        );

        let unrelated = task(&mut players, 7, 20, 0x7001, round);
        assert!(adapter.observe_life(unrelated, 100));
        assert!(!adapter.takeover(bot, unrelated));
        assert_eq!(adapter.undigested(bot), Ok(1));
        assert_eq!(adapter.undigested(unrelated), Ok(0));

        assert!(adapter.takeover_pawn(adopted));
        assert_eq!(adapter.undigested(adopted), Ok(1));
        assert_eq!(adapter.base_health(adopted), Ok(200));
        assert_eq!(adapter.undigested(bot), Err(ChickenAdapterError::MissingLife));
        assert_eq!(adapter.digest_due(bot, 20.0, config), Err(ChickenAdapterError::MissingLife));
        assert_eq!(adapter.digest_due(adopted, 19.99, config), Ok(0));
        assert_eq!(adapter.digest_due(adopted, 20.0, config), Ok(1));
        assert_eq!(adapter.undigested(adopted), Ok(0));
    }

    #[test]
    fn disable_clears_stomach_and_round_retention_drops_previous_generation() {
        let (mut rounds, mut players) = setup();
        let old_round = rounds.generation();
        let current = task(&mut players, 2, 10, 0x2001, old_round);
        let mut adapter = ChickenAdapter::default();
        assert!(adapter.observe_life(current, 100));
        let mut config = ChickenConfig::default();
        config.eating.heal.percent = funrounds_core::ChickenPercentRange { min: 0.0, max: 0.0 };
        let mut rng = StdRng::seed_from_u64(23);
        assert_eq!(
            adapter.consume(current, (100, 100), 0.0, config, 0, &mut rng),
            Ok(ChickenEatOutcome::Heal { health: 100, healed: 0 })
        );
        assert_eq!(adapter.undigested(current), Ok(1));

        config.eating.enabled = false;
        assert_eq!(adapter.digest_due(current, 1.0, config), Ok(0));
        assert_eq!(adapter.undigested(current), Ok(0));

        rounds.reset();
        let new_round = rounds.generation();
        assert_ne!(new_round, old_round);
        adapter.retain_round(new_round);
        assert_eq!(adapter.undigested(current), Err(ChickenAdapterError::MissingLife));
    }

    #[test]
    fn clearing_eating_keeps_the_life_base_used_by_healthshots() {
        let (rounds, mut players) = setup();
        let current = task(&mut players, 2, 10, 0x2001, rounds.generation());
        let mut adapter = ChickenAdapter::default();
        assert!(adapter.observe_life(current, 125));

        adapter.clear_eating();

        assert_eq!(adapter.base_health(current), Ok(125));
        assert_eq!(adapter.undigested(current), Ok(0));
    }

    #[test]
    fn grudge_outlives_digestion_and_death_but_not_a_new_connection() {
        let (mut rounds, mut players) = setup();
        let first = task(&mut players, 2, 10, 0x2001, rounds.generation());
        let mut adapter = ChickenAdapter::default();
        assert!(adapter.observe_life(first, 100));
        let config = ChickenConfig::default();
        let mut rng = StdRng::seed_from_u64(7);
        assert!(matches!(
            adapter.consume(first, (100, 100), 0.0, config, 0, &mut rng),
            Ok(ChickenEatOutcome::Heal { .. })
        ));
        adapter.record_chicken_harm(first.player, &players);
        adapter.record_chicken_harm(first.player, &players);
        assert_eq!(adapter.grudge(first.player, &players), 2);
        assert_eq!(adapter.digest_due(first, 20.0, config), Ok(1));
        assert_eq!(adapter.undigested(first), Ok(0));
        assert_eq!(adapter.grudge(first.player, &players), 2);

        assert!(players.death(2));
        adapter.clear_life(first);
        rounds.reset();
        let next = PlayerTask {
            round: rounds.generation(),
            player: players.spawn(2, 11, 0x2002).unwrap(),
        };
        assert!(adapter.observe_life(next, 100));
        assert_eq!(adapter.undigested(next), Ok(0));
        assert_eq!(adapter.grudge(next.player, &players), 2);
        adapter.forgive_revenge(next.player, &players);
        assert_eq!(adapter.grudge(next.player, &players), 1);

        assert!(players.disconnect(2));
        let replacement = task(&mut players, 2, 12, 0x2003, rounds.generation());
        assert_eq!(adapter.grudge(replacement.player, &players), 0);
        adapter.forgive_revenge(first.player, &players);
        adapter.record_chicken_harm(first.player, &players);
        assert_eq!(adapter.grudge(replacement.player, &players), 0);
        adapter.record_chicken_harm(replacement.player, &players);
        assert_eq!(adapter.grudge(replacement.player, &players), 1);
    }
}
