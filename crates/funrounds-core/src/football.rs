// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FootballGoal {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl FootballGoal {
    fn validate(&self) -> Result<(), &'static str> {
        if (0..3).any(|axis| !self.min[axis].is_finite() || !self.max[axis].is_finite() || self.min[axis] >= self.max[axis]) {
            return Err("goal bounds must be finite and min must be less than max on every axis");
        }
        Ok(())
    }

    pub fn contains(&self, point: [f32; 3]) -> bool {
        (0..3).all(|axis| (self.min[axis]..=self.max[axis]).contains(&point[axis]))
    }

    pub fn overlaps(&self, other: &Self) -> bool {
        (0..3).all(|axis| self.min[axis] <= other.max[axis] && self.max[axis] >= other.min[axis])
    }

    // The ball may cross an entire goal between two simulation frames.
    fn entry_fraction(&self, start: [f32; 3], end: [f32; 3]) -> Option<f32> {
        if self.contains(start) {
            return None;
        }
        let (mut enter, mut leave): (f32, f32) = (0.0, 1.0);
        for axis in 0..3 {
            let delta = end[axis] - start[axis];
            if delta == 0.0 {
                if start[axis] < self.min[axis] || start[axis] > self.max[axis] {
                    return None;
                }
            } else {
                let a = (self.min[axis] - start[axis]) / delta;
                let b = (self.max[axis] - start[axis]) / delta;
                enter = enter.max(a.min(b));
                leave = leave.min(a.max(b));
                if enter > leave {
                    return None;
                }
            }
        }
        Some(enter)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FootballField {
    pub kickoff: [f32; 3],
    pub ct_goal: FootballGoal,
    pub t_goal: FootballGoal,
}

impl FootballField {
    pub fn goals(&self) -> FootballGoals {
        FootballGoals {
            ct: self.ct_goal,
            t: self.t_goal,
        }
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if !self.kickoff.iter().all(|value| value.is_finite()) {
            return Err("kickoff must contain finite coordinates");
        }
        let goals = self.goals();
        goals.validate()?;
        if goals.contains(self.kickoff) {
            return Err("kickoff must be outside both goals");
        }
        Ok(())
    }

    /// The first goal crossed determines the winning playing team (2 = T, 3 = CT).
    pub fn goal_winner(&self, start: [f32; 3], end: [f32; 3]) -> Option<i32> {
        self.goals().winner(start, end)
    }
}

#[derive(Clone, Copy)]
pub struct FootballGoals {
    pub ct: FootballGoal,
    pub t: FootballGoal,
}

impl FootballGoals {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.ct.validate()?;
        self.t.validate()?;
        if self.ct.overlaps(&self.t) {
            return Err("the two goals must not overlap");
        }
        Ok(())
    }

    pub fn contains(&self, point: [f32; 3]) -> bool {
        self.ct.contains(point) || self.t.contains(point)
    }

    pub fn winner(&self, start: [f32; 3], end: [f32; 3]) -> Option<i32> {
        if !start.iter().chain(end.iter()).all(|value| value.is_finite()) {
            return None;
        }
        match (self.ct.entry_fraction(start, end), self.t.entry_fraction(start, end)) {
            (Some(ct), Some(t)) => Some(if ct < t { 2 } else { 3 }),
            (Some(_), None) => Some(2),
            (None, Some(_)) => Some(3),
            (None, None) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FootballSite {
    A,
    B,
    RandomT,
}

impl FootballSite {
    pub fn index(self) -> usize {
        match self {
            Self::A => 0,
            Self::B => 1,
            Self::RandomT => 2,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FootballSettings {
    pub reset_drop_height: f32,
    pub goal_grace_seconds: f64,
    pub maps: BTreeMap<String, FootballField>,
    pub auto: Option<FootballSite>,
}

impl FootballSettings {
    pub fn field_for_map(&self, map: &str) -> Option<&FootballField> {
        self.maps.iter().find_map(|(name, field)| name.eq_ignore_ascii_case(map).then_some(field))
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if !self.reset_drop_height.is_finite() || self.reset_drop_height <= 0.0 {
            return Err("reset_drop_height must be finite and positive".into());
        }
        if !self.goal_grace_seconds.is_finite() || self.goal_grace_seconds < 0.0 {
            return Err("goal_grace_seconds must be finite and nonnegative".into());
        }
        if self.maps.is_empty() && self.auto.is_none() {
            return Err("set an automatic kickoff strategy or provide at least one map layout".into());
        }
        for (name, field) in &self.maps {
            if name.trim().is_empty() || name.contains(['\r', '\n', '\0']) {
                return Err("map name must be nonempty single-line text".into());
            }
            if self.maps.keys().filter(|other| other.eq_ignore_ascii_case(name)).count() != 1 {
                return Err(format!("duplicate map layout ignoring case: {name}"));
            }
            field.validate().map_err(|error| format!("maps.{name}: {error}"))?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub(crate) struct FootballInput {
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    reset_drop_height: Option<f32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    goal_grace_seconds: Option<f64>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    maps: Option<BTreeMap<String, FootballField>>,
    #[serde(default, deserialize_with = "crate::config::present")]
    auto: Option<Option<FootballSite>>,
}

impl FootballInput {
    pub(crate) fn resolve(self, base: Option<FootballSettings>) -> Result<FootballSettings, String> {
        let settings = FootballSettings {
            reset_drop_height: self
                .reset_drop_height
                .or_else(|| base.as_ref().map(|base| base.reset_drop_height))
                .unwrap_or(1024.0),
            goal_grace_seconds: self
                .goal_grace_seconds
                .or_else(|| base.as_ref().map(|base| base.goal_grace_seconds))
                .unwrap_or(20.0),
            auto: self.auto.unwrap_or_else(|| base.as_ref().and_then(|base| base.auto)),
            maps: self.maps.or_else(|| base.map(|base| base.maps)).unwrap_or_default(),
        };
        settings.validate()?;
        Ok(settings)
    }
}

/// Groups close spawn positions on the same level. Map-added clones must not decide the goal.
pub fn football_goal_from_spawns(mut points: Vec<[f32; 3]>) -> Result<FootballGoal, &'static str> {
    const MAX_NEIGHBOR_DISTANCE: f32 = 192.0;
    const MAX_LEVEL_DELTA: f32 = 48.0;
    const MAX_GOAL_SPAN: f32 = 768.0;
    points.retain(|point| point.iter().all(|v| v.is_finite()));
    points.sort_by(|a, b| a[2].total_cmp(&b[2]).then(a[0].total_cmp(&b[0])).then(a[1].total_cmp(&b[1])));
    points.dedup();
    let mut best = None;
    let mut best_count = 0;
    let mut tied = false;
    while let Some(seed) = points.pop() {
        let mut group = vec![seed];
        let mut min = seed;
        let mut max = seed;
        let mut cursor = 0;
        while let Some(&point) = group.get(cursor) {
            points.retain(|other| {
                let same_level = max[2].max(other[2]) - min[2].min(other[2]) <= MAX_LEVEL_DELTA;
                let nearby = (point[0] - other[0]).hypot(point[1] - other[1]) <= MAX_NEIGHBOR_DISTANCE;
                let bounded = (0..2).all(|axis| max[axis].max(other[axis]) - min[axis].min(other[axis]) <= MAX_GOAL_SPAN);
                if same_level && nearby && bounded {
                    group.push(*other);
                    for axis in 0..3 {
                        min[axis] = min[axis].min(other[axis]);
                        max[axis] = max[axis].max(other[axis]);
                    }
                    false
                } else {
                    true
                }
            });
            cursor += 1;
        }
        match group.len().cmp(&best_count) {
            std::cmp::Ordering::Greater => {
                best_count = group.len();
                tied = false;
                best = Some(FootballGoal {
                    min: [min[0] - 48.0, min[1] - 48.0, min[2] - 32.0],
                    max: [max[0] + 48.0, max[1] + 48.0, max[2] + 72.0],
                });
            }
            std::cmp::Ordering::Equal => tied = true,
            std::cmp::Ordering::Less => {}
        }
    }
    if tied {
        return Err("multiple equally populated spawn groups");
    }
    best.ok_or("no enabled spawn points")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_clones_do_not_outvote_a_larger_group_on_another_floor() {
        let mut points = vec![[10.0, 0.0, 0.0]; 20];
        points.extend([[10.0, 0.0, 320.0], [100.0, 0.0, 320.0], [200.0, 0.0, 328.0]]);
        let goal = football_goal_from_spawns(points).unwrap();
        assert!(goal.contains([100.0, 0.0, 330.0]));
        assert!(!goal.contains([100.0, 0.0, 10.0]));
        assert!(football_goal_from_spawns(vec![[0.0; 3], [0.0, 0.0, 320.0]]).is_err());
    }

    #[test]
    fn a_chain_of_adjacent_spawns_cannot_stretch_the_goal_across_the_map() {
        let points = (0..9).map(|i| [i as f32 * 160.0, 0.0, 0.0]).collect();
        let goal = football_goal_from_spawns(points).unwrap();
        assert!(goal.max[0] - goal.min[0] <= 768.0 + 96.0);
        assert!(!(goal.contains([0.0; 3]) && goal.contains([1280.0, 0.0, 0.0])));
    }

    #[test]
    fn detects_the_first_crossing_even_if_the_ball_skips_a_whole_goal() {
        let field = FootballField {
            kickoff: [0.0, 0.0, 0.0],
            ct_goal: FootballGoal {
                min: [10.0, -2.0, -2.0],
                max: [20.0, 2.0, 2.0],
            },
            t_goal: FootballGoal {
                min: [-20.0, -2.0, -2.0],
                max: [-10.0, 2.0, 2.0],
            },
        };
        assert_eq!(field.goal_winner([0.0, 0.0, 0.0], [30.0, 0.0, 0.0]), Some(2));
        assert_eq!(field.goal_winner([0.0, 0.0, 0.0], [-30.0, 0.0, 0.0]), Some(3));
        assert_eq!(field.goal_winner([0.0, 3.0, 0.0], [30.0, 3.0, 0.0]), None);
        assert_eq!(field.goal_winner([-30.0, 0.0, 0.0], [30.0, 0.0, 0.0]), Some(3));
        assert_eq!(field.goal_winner([-15.0, 0.0, 0.0], [-14.0, 0.0, 0.0]), None);
        assert_eq!(field.goal_winner([-15.0, 0.0, 0.0], [0.0, 0.0, 0.0]), None);
        assert_eq!(field.goal_winner([0.0, 0.0, 0.0], [-15.0, 0.0, 0.0]), Some(3));
    }
}
