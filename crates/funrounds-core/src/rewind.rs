// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::PlayerTask;
use serde::Deserialize;
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct TemporalRewind {
    /// How far back to look within the player's current life.
    #[cfg_attr(feature = "schema", schemars(range(max = 10.0), transform = crate::config::positive))]
    pub seconds_ago: f64,
    /// Leave a world chicken at the starting point after a successful move.
    #[serde(default)]
    pub leave_chicken: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TemporalFrame {
    pub tick: i32,
    pub time: f64,
    pub origin: [f32; 3],
    pub eye_angles: [f32; 3],
    pub velocity: [f32; 3],
    pub health: i32,
}

impl TemporalFrame {
    /// Restore only lost health, never revive or remove later healing.
    pub fn heal_target(self, current_hp: i32) -> Option<i32> {
        (current_hp > 0 && self.health > current_hp).then_some(self.health)
    }

    fn valid(self) -> bool {
        self.time.is_finite() && self.health > 0 && self.origin.into_iter().chain(self.eye_angles).chain(self.velocity).all(f32::is_finite)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TemporalHistoryError {
    InvalidBounds,
    WrongLife,
    InvalidFrame,
    ClockReversed,
}

/// A time- and capacity-bounded history owned by exactly one round and life.
pub struct TemporalHistory {
    owner: PlayerTask,
    window: f64,
    capacity: usize,
    frames: VecDeque<TemporalFrame>,
}

impl TemporalHistory {
    pub fn new(owner: PlayerTask, window: f64, capacity: usize) -> Result<Self, TemporalHistoryError> {
        if !window.is_finite() || window <= 0.0 || capacity == 0 {
            return Err(TemporalHistoryError::InvalidBounds);
        }
        Ok(Self {
            owner,
            window,
            capacity,
            frames: VecDeque::new(),
        })
    }

    pub fn owner(&self) -> PlayerTask {
        self.owner
    }

    pub fn window(&self) -> f64 {
        self.window
    }

    pub fn record(&mut self, owner: PlayerTask, frame: TemporalFrame) -> Result<(), TemporalHistoryError> {
        if owner != self.owner {
            return Err(TemporalHistoryError::WrongLife);
        }
        if !frame.valid() {
            return Err(TemporalHistoryError::InvalidFrame);
        }
        if let Some(last) = self.frames.back() {
            if frame.tick < last.tick || frame.time < last.time {
                return Err(TemporalHistoryError::ClockReversed);
            }
            if frame.tick == last.tick {
                self.frames.pop_back();
            }
        }
        let cutoff = frame.time - self.window;
        while self.frames.front().is_some_and(|old| old.time < cutoff) {
            self.frames.pop_front();
        }
        self.frames.push_back(frame);
        while self.frames.len() > self.capacity {
            self.frames.pop_front();
        }
        Ok(())
    }

    /// Select the latest sample at least `seconds_ago` old. Missing history
    /// is not replaced by a newer frame or a default position.
    pub fn at_or_before(&self, owner: PlayerTask, now: f64, seconds_ago: f64) -> Option<TemporalFrame> {
        if owner != self.owner
            || !now.is_finite()
            || !seconds_ago.is_finite()
            || !(0.0..=self.window).contains(&seconds_ago)
            || self.frames.back().is_none_or(|last| now < last.time)
        {
            return None;
        }
        let target = now - seconds_ago;
        self.frames
            .iter()
            .rev()
            .find(|frame| frame.time <= target && frame.time >= now - self.window)
            .copied()
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PlayerTracker, RoundController};

    fn player() -> (PlayerTracker, PlayerTask) {
        let round = RoundController::new(None, Default::default()).unwrap().generation();
        let mut tracker = PlayerTracker::default();
        assert!(tracker.connect(0));
        let player = tracker.spawn(0, 1, 0x1001).unwrap();
        (tracker, PlayerTask { round, player })
    }

    fn frame(tick: i32, time: f64, x: f32) -> TemporalFrame {
        TemporalFrame {
            tick,
            time,
            origin: [x, 0.0, 0.0],
            eye_angles: [-20.0, 90.0, 0.0],
            velocity: [10.0, 0.0, 0.0],
            health: 100,
        }
    }

    #[test]
    fn rewind_only_restores_missing_health() {
        let historical = frame(1, 1.0, 0.0);
        assert_eq!(historical.heal_target(0), None);
        assert_eq!(historical.heal_target(1), Some(historical.health));
        assert_eq!(historical.heal_target(historical.health + 1), None);
    }

    #[test]
    fn chooses_old_enough_samples_and_bounds_memory_and_time() {
        let (_, task) = player();
        let mut history = TemporalHistory::new(task, 2.0, 3).unwrap();
        for n in 0..4 {
            history.record(task, frame(n, f64::from(n), n as f32)).unwrap();
        }
        assert_eq!(history.len(), 3);
        assert_eq!(history.at_or_before(task, 3.0, 1.5).unwrap().origin[0], 1.0);
        assert!(history.at_or_before(task, 3.0, 3.0).is_none());
        assert!(history.at_or_before(task, 4.5, 2.0).is_none());
        history.record(task, frame(4, 4.0, 4.0)).unwrap();
        assert_eq!(history.len(), 3);
        assert_eq!(history.at_or_before(task, 4.0, 2.0).unwrap().origin[0], 2.0);
    }

    #[test]
    fn same_tick_replaces_and_bad_inputs_cannot_change_history() {
        let (_, task) = player();
        assert!(matches!(
            TemporalHistory::new(task, f64::NAN, 3),
            Err(TemporalHistoryError::InvalidBounds)
        ));
        assert!(matches!(TemporalHistory::new(task, 2.0, 0), Err(TemporalHistoryError::InvalidBounds)));
        let mut history = TemporalHistory::new(task, 2.0, 3).unwrap();
        history.record(task, frame(3, 3.0, 1.0)).unwrap();
        history.record(task, frame(3, 3.0, 2.0)).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history.at_or_before(task, 3.0, 0.0).unwrap().origin[0], 2.0);
        assert_eq!(history.record(task, frame(2, 4.0, 9.0)), Err(TemporalHistoryError::ClockReversed));
        assert_eq!(history.record(task, frame(4, 2.0, 9.0)), Err(TemporalHistoryError::ClockReversed));
        assert_eq!(history.record(task, frame(4, 4.0, f32::NAN)), Err(TemporalHistoryError::InvalidFrame));
        assert_eq!(history.len(), 1);
    }

    #[test]
    fn same_pawn_respawn_cannot_use_previous_life_history() {
        let (mut players, task) = player();
        let mut history = TemporalHistory::new(task, 10.0, 4).unwrap();
        history.record(task, frame(5, 5.0, 0.0)).unwrap();
        assert!(players.death(task.player.slot));
        let new_player = players.spawn(task.player.slot, 2, task.player.pawn_handle).unwrap();
        let new_task = PlayerTask { player: new_player, ..task };
        assert_eq!(history.record(new_task, frame(6, 6.0, 1.0)), Err(TemporalHistoryError::WrongLife));
        assert!(history.at_or_before(new_task, 6.0, 1.0).is_none());
        assert_eq!(history.at_or_before(task, 6.0, 1.0).unwrap().origin, [0.0; 3]);
    }

    #[test]
    fn takeover_cannot_use_previous_owners_history() {
        let (mut players, task) = player();
        let mut history = TemporalHistory::new(task, 10.0, 4).unwrap();
        history.record(task, frame(5, 5.0, 0.0)).unwrap();
        assert!(players.connect(1));
        let controller = players.connection_identity(1).unwrap();
        let adopted = players.takeover(controller, task.player.pawn_handle).unwrap();
        let new_task = PlayerTask { player: adopted, ..task };
        assert_eq!(history.record(new_task, frame(6, 6.0, 1.0)), Err(TemporalHistoryError::WrongLife));
        assert!(history.at_or_before(new_task, 6.0, 1.0).is_none());
    }
}
