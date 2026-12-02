// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::PlayerTask;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct DeathExplosion {
    pub t: u8,
    pub ct: u8,
}

impl DeathExplosion {
    pub fn enabled(self) -> bool {
        self.t != 0 || self.ct != 0
    }
}

const FULL_DAMAGE_RADIUS: f32 = 400.0;
const FALLOFF_BASE: f32 = 1000.0;
const PI: f32 = std::f32::consts::PI;

pub fn suicide_blast_damage(victim_health: i32, distance: f32) -> f32 {
    if !distance.is_finite() || distance < 0.0 || victim_health <= 0 {
        return 0.0;
    }
    if distance <= FULL_DAMAGE_RADIUS {
        return victim_health as f32 * 10.0;
    }
    (FALLOFF_BASE - (distance - FULL_DAMAGE_RADIUS) * PI).max(0.0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SuicideSequence {
    task: PlayerTask,
    due_at: f32,
    due_tick: i32,
    triggered: bool,
    exploded: bool,
}

impl SuicideSequence {
    pub fn begin(task: PlayerTask, due_at: f32, due_tick: i32) -> Option<Self> {
        due_at.is_finite().then_some(Self {
            task,
            due_at,
            due_tick,
            triggered: false,
            exploded: false,
        })
    }

    pub fn task(self) -> PlayerTask {
        self.task
    }

    pub fn retarget(&mut self, task: PlayerTask) -> bool {
        if self.task.round != task.round || self.task.player.pawn_handle != task.player.pawn_handle {
            return false;
        }
        self.task = task;
        true
    }

    pub fn triggered(self) -> bool {
        self.triggered
    }

    pub fn exploded(self) -> bool {
        self.exploded
    }

    pub fn chain_next_tick(&mut self, tick: i32) -> bool {
        if self.exploded || self.triggered || tick < 0 {
            return false;
        }
        let Some(next_tick) = tick.checked_add(1) else {
            return false;
        };
        self.triggered = true;
        self.due_tick = next_tick;
        self.due_at = f32::NEG_INFINITY;
        true
    }

    pub fn take_due(&mut self, tick: i32, now: f32) -> bool {
        if self.exploded || tick < self.due_tick || !now.is_finite() || now < self.due_at {
            return false;
        }
        self.exploded = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Capabilities, PlayerTracker, RoundController};

    fn task() -> PlayerTask {
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let mut players = PlayerTracker::default();
        players.connect(0);
        PlayerTask {
            player: players.spawn(0, 1, 0x4001).unwrap(),
            round,
        }
    }

    #[test]
    fn blast_damage_matches_the_full_radius_and_pi_falloff_boundaries() {
        assert_eq!(suicide_blast_damage(100, 400.0), 1000.0);
        assert!((suicide_blast_damage(100, 400.001) - (1000.0 - 0.001 * PI)).abs() < 0.001);
        assert_eq!(suicide_blast_damage(100, 400.0 + 1000.0 / PI), 0.0);
        assert!(suicide_blast_damage(100, 400.0 + 999.0 / PI) > 0.0);
        assert_eq!(suicide_blast_damage(0, 0.0), 0.0);
        assert_eq!(suicide_blast_damage(100, f32::NAN), 0.0);
    }

    #[test]
    fn chain_is_next_tick_and_each_player_task_explodes_once() {
        let mut sequence = SuicideSequence::begin(task(), 100.0, 10).unwrap();
        assert!(!sequence.take_due(10, 99.0));
        assert!(sequence.chain_next_tick(10));
        assert!(sequence.triggered());
        assert!(!sequence.take_due(10, 100.0));
        assert!(sequence.take_due(11, 100.0));
        assert!(sequence.exploded());
        assert!(!sequence.chain_next_tick(11));
        assert!(!sequence.take_due(12, 200.0));
    }

    #[test]
    fn terrorist_countdown_is_time_gated() {
        let mut sequence = SuicideSequence::begin(task(), 15.0, 10).unwrap();
        assert!(!sequence.take_due(10, 14.99));
        assert!(sequence.take_due(10, 15.0));
        assert!(!sequence.take_due(11, 20.0));
    }
}
