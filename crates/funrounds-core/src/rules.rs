// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use rand::{Rng, RngExt};

pub const LIFESTEAL_MAX_HEALTH: i32 = 214_748_363;
pub const DODGEBALL_DAMAGE_MULTIPLIER: f32 = 2.0;
pub const THROWING_KNIFE_BODY_DAMAGE: f32 = 80.0;
pub const THROWING_KNIFE_HEAD_DAMAGE: f32 = 250.0;
pub const THROWING_KNIFE_SPEED: f32 = 3500.0;
pub const THROWING_KNIFE_GRAVITY: f32 = 0.85;
pub const THROWING_KNIFE_ELASTICITY: f32 = 0.2;
pub const THROWING_KNIFE_LIFETIME: f32 = 2.5;
pub const THROWING_KNIFE_HEADSHOT_DISTANCE: f32 = 18.0;

pub fn dodgeball_damage(current_health: i32) -> f32 {
    current_health.max(0) as f32 * DODGEBALL_DAMAGE_MULTIPLIER
}

pub fn lifesteal_recovery(health: i32, armor: i32, health_damage: i32, armor_damage: i32) -> (i32, i32) {
    let (health, armor) = (health.max(0), armor.max(0));
    (
        crate::capped_growth(health, i64::from(health) + i64::from(health_damage.max(0)), crate::MAX_SETTLED_HEALTH),
        crate::capped_growth(armor, i64::from(armor) + i64::from(armor_damage.max(0)), crate::MAX_NATIVE_ARMOR),
    )
}

pub fn low_health_finish(health: i32) -> bool {
    health <= 1
}

/// Returns an additive velocity impulse in the direction from the blast to the target.
/// The result is a normalized direction multiplied by `impulse`, in Source units per second.
pub fn shockwave_impulse(origin: [f32; 3], center: [f32; 3], impulse: f32) -> Option<[f32; 3]> {
    if !impulse.is_finite() || impulse < 0.0 || origin.into_iter().chain(center).any(|value| !value.is_finite()) {
        return None;
    }

    let direction = std::array::from_fn::<_, 3, _>(|axis| f64::from(center[axis]) - f64::from(origin[axis]));
    let length = direction[0].hypot(direction[1]).hypot(direction[2]);
    if !length.is_finite() || length == 0.0 {
        return None;
    }

    let magnitude = f64::from(impulse);
    let result = direction.map(|component| (component / length * magnitude) as f32);
    result.into_iter().all(f32::is_finite).then_some(result)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MovementScale {
    pub speed: Option<f32>,
    pub gravity: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PeriodicDistribution {
    Tiers(Vec<f32>),
    Range { min: f32, max: f32 },
    Legacy,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PeriodicSetting {
    pub interval_seconds: f32,
    pub distribution: PeriodicDistribution,
}

impl PeriodicSetting {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !self.interval_seconds.is_finite() || self.interval_seconds <= 0.0 {
            return Err("periodic movement interval must be finite and positive");
        }
        match &self.distribution {
            PeriodicDistribution::Tiers(values) if values.is_empty() => Err("periodic movement tiers must not be empty"),
            PeriodicDistribution::Tiers(values) if values.iter().any(|value| !value.is_finite() || *value <= 0.0) => {
                Err("periodic movement tiers must be finite and positive")
            }
            PeriodicDistribution::Range { min, max } if !min.is_finite() || !max.is_finite() || *min <= 0.0 || *max < *min => {
                Err("periodic movement range must be finite, positive, and ordered")
            }
            _ => Ok(()),
        }
    }

    fn sample(&self, speed: bool, rng: &mut impl Rng) -> f32 {
        match &self.distribution {
            PeriodicDistribution::Tiers(values) => values[rng.random_range(0..values.len())],
            PeriodicDistribution::Range { min, max } if min == max => *min,
            PeriodicDistribution::Range { min, max } => rng.random_range(*min..=*max),
            PeriodicDistribution::Legacy if speed => match rng.random_range(0..=5) {
                0 => 0.3,
                1 => 0.7,
                _ => rng.random_range(1..=10) as f32,
            },
            PeriodicDistribution::Legacy => rng.random_range(0.001..=4.0),
        }
    }
}

pub struct PeriodicMovement {
    speed: Option<(PeriodicSetting, f32)>,
    gravity: Option<(PeriodicSetting, f32)>,
    current: MovementScale,
}

impl PeriodicMovement {
    pub fn start(now: f32, speed: Option<PeriodicSetting>, gravity: Option<PeriodicSetting>) -> Result<Self, String> {
        if !now.is_finite() || now < 0.0 {
            return Err("periodic movement needs a finite non-negative start time".into());
        }
        let next_due = |setting: &PeriodicSetting| -> Result<f32, String> {
            setting.validate().map_err(str::to_owned)?;
            let due = now + setting.interval_seconds;
            due.is_finite()
                .then_some(due)
                .ok_or_else(|| "periodic movement schedule is not finite".to_owned())
        };
        let speed = speed.map(|setting| next_due(&setting).map(|due| (setting, due))).transpose()?;
        let gravity = gravity.map(|setting| next_due(&setting).map(|due| (setting, due))).transpose()?;
        Ok(Self {
            speed,
            gravity,
            current: MovementScale { speed: None, gravity: None },
        })
    }

    pub fn update(&mut self, now: f32, rng: &mut impl Rng) -> Option<MovementScale> {
        if !now.is_finite() || now < 0.0 {
            return None;
        }
        let mut movement = MovementScale { speed: None, gravity: None };
        if let Some((setting, due)) = &mut self.speed
            && now >= *due
        {
            let value = setting.sample(true, rng);
            movement.speed = Some(value);
            self.current.speed = Some(value);
            *due = now + setting.interval_seconds;
        }
        if let Some((setting, due)) = &mut self.gravity
            && now >= *due
        {
            let value = setting.sample(false, rng);
            movement.gravity = Some(value);
            self.current.gravity = Some(value);
            *due = now + setting.interval_seconds;
        }
        (movement.speed.is_some() || movement.gravity.is_some()).then_some(movement)
    }

    pub fn current(&self) -> Option<MovementScale> {
        (self.current.speed.is_some() || self.current.gravity.is_some()).then_some(self.current)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TeamResult {
    pub winner: Option<i32>,
    pub scores: [u32; 2],
}

pub struct TeamDeathmatch {
    started_at: f32,
    duration: f32,
    scores: [u32; 2],
    settled: bool,
}

impl TeamDeathmatch {
    pub fn start(now: f32, duration: f32) -> Result<Self, String> {
        if !now.is_finite() || !duration.is_finite() || now < 0.0 || duration <= 0.0 || !(now + duration).is_finite() {
            return Err("team deathmatch needs a finite non-negative start and positive duration".into());
        }
        Ok(Self {
            started_at: now,
            duration,
            scores: [0; 2],
            settled: false,
        })
    }

    pub fn record_kill(&mut self, now: f32, attacker_team: i32, victim_team: i32, distinct: bool) -> bool {
        if self.settled
            || !now.is_finite()
            || now < self.started_at
            || !distinct
            || attacker_team == victim_team
            || now >= self.started_at + self.duration
        {
            return false;
        }
        let Some(attacker_index) = team_index(attacker_team) else {
            return false;
        };
        if team_index(victim_team).is_none() {
            return false;
        }
        self.scores[attacker_index] = self.scores[attacker_index].saturating_add(1);
        true
    }

    pub fn finish(&mut self, now: f32) -> Option<TeamResult> {
        if self.settled || !now.is_finite() || now < self.started_at + self.duration {
            return None;
        }
        self.settled = true;
        Some(TeamResult {
            winner: match self.scores[0].cmp(&self.scores[1]) {
                std::cmp::Ordering::Greater => Some(2),
                std::cmp::Ordering::Less => Some(3),
                std::cmp::Ordering::Equal => None,
            },
            scores: self.scores,
        })
    }

    pub fn scores(&self) -> [u32; 2] {
        self.scores
    }

    pub fn remaining(&self, now: f32) -> f32 {
        if !now.is_finite() {
            return 0.0;
        }
        self.duration - (now - self.started_at).clamp(0.0, self.duration)
    }
}

fn team_index(team: i32) -> Option<usize> {
    match team {
        2 => Some(0),
        3 => Some(1),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifesteal_caps_new_healing_without_reducing_existing_high_values() {
        assert_eq!(lifesteal_recovery(100, 20, 12, 7), (112, 27));
        let (hp, ap) = (crate::MAX_SETTLED_HEALTH, crate::MAX_NATIVE_ARMOR);
        assert_eq!(lifesteal_recovery(hp - 2, ap - 1, 10, 4), (hp, ap));
        assert_eq!(lifesteal_recovery(i32::MAX, i32::MAX, i32::MAX, i32::MAX), (i32::MAX, i32::MAX));
        assert_eq!(lifesteal_recovery(100, 20, -1, -1), (100, 20));
    }

    #[test]
    fn dodgeball_uses_twice_the_target_current_health() {
        assert_eq!(dodgeball_damage(25), 50.0);
        assert_eq!(dodgeball_damage(1), 2.0);
        assert_eq!(dodgeball_damage(0), 0.0);
    }

    #[test]
    fn throwing_knife_values_match_the_legacy_mode() {
        assert_eq!(THROWING_KNIFE_BODY_DAMAGE, 80.0);
        assert_eq!(THROWING_KNIFE_HEAD_DAMAGE, 250.0);
        assert_eq!(THROWING_KNIFE_SPEED, 3500.0);
        assert_eq!(THROWING_KNIFE_GRAVITY, 0.85);
        assert_eq!(THROWING_KNIFE_ELASTICITY, 0.2);
        assert_eq!(THROWING_KNIFE_LIFETIME, 2.5);
        assert_eq!(THROWING_KNIFE_HEADSHOT_DISTANCE, 18.0);
    }

    #[test]
    fn low_health_finish_matches_the_legacy_one_health_cleanup_threshold() {
        assert!(low_health_finish(1));
        assert!(low_health_finish(0));
        assert!(!low_health_finish(2));
    }

    #[test]
    fn shockwave_impulse_is_a_finite_normalized_additive_velocity() {
        assert_eq!(shockwave_impulse([0.0; 3], [0.0, 3.0, 4.0], 10.0), Some([0.0, 6.0, 8.0]));
        assert_eq!(shockwave_impulse([2.0, -1.0, 4.0], [2.0, -1.0, 5.0], 0.0), Some([0.0, 0.0, 0.0]));
        assert_eq!(shockwave_impulse([1.0; 3], [1.0; 3], 10.0), None);
        assert_eq!(shockwave_impulse([f32::NAN, 0.0, 0.0], [1.0; 3], 10.0), None);
        assert_eq!(shockwave_impulse([0.0; 3], [f32::INFINITY, 0.0, 0.0], 10.0), None);
        for invalid in [-1.0, f32::NAN, f32::INFINITY] {
            assert_eq!(shockwave_impulse([0.0; 3], [1.0, 0.0, 0.0], invalid), None);
        }
    }

    #[test]
    fn legacy_periodic_movement_keeps_the_shared_ten_second_draw() {
        use rand::{SeedableRng, rngs::StdRng};

        let legacy = || PeriodicSetting {
            interval_seconds: 10.0,
            distribution: PeriodicDistribution::Legacy,
        };
        let mut rng = StdRng::seed_from_u64(4);
        let mut movement = PeriodicMovement::start(5.0, Some(legacy()), Some(legacy())).unwrap();
        assert_eq!(movement.update(14.99, &mut rng), None);
        let first = movement.update(15.0, &mut rng).unwrap();
        let speed = first.speed.unwrap();
        let gravity = first.gravity.unwrap();
        assert!(speed == 0.3 || speed == 0.7 || (1.0..=10.0).contains(&speed));
        assert!((0.001..=4.0).contains(&gravity));
        assert_eq!(movement.update(24.99, &mut rng), None);
        assert!(movement.update(25.0, &mut rng).is_some());
        assert!(PeriodicMovement::start(f32::NAN, Some(legacy()), None).is_err());
        assert!(PeriodicMovement::start(f32::INFINITY, Some(legacy()), None).is_err());

        let mut low_speed = false;
        let mut very_low_speed = false;
        let mut integer_speed = false;
        for seed in 0..128 {
            let mut rng = StdRng::seed_from_u64(seed);
            let mut movement = PeriodicMovement::start(0.0, Some(legacy()), None).unwrap();
            let sample = movement.update(10.0, &mut rng).unwrap().speed.unwrap();
            low_speed |= sample == 0.3;
            very_low_speed |= sample == 0.7;
            integer_speed |= (1.0..=10.0).contains(&sample);
        }
        assert!(low_speed && very_low_speed && integer_speed);
    }

    #[test]
    fn periodic_speed_and_gravity_draw_on_independent_intervals() {
        use rand::{SeedableRng, rngs::StdRng};

        let speed = PeriodicSetting {
            interval_seconds: 2.0,
            distribution: PeriodicDistribution::Tiers(vec![0.5, 2.0]),
        };
        let gravity = PeriodicSetting {
            interval_seconds: 5.0,
            distribution: PeriodicDistribution::Range { min: 0.5, max: 1.5 },
        };
        let mut movement = PeriodicMovement::start(3.0, Some(speed), Some(gravity)).unwrap();
        let mut rng = StdRng::seed_from_u64(9);
        assert_eq!(movement.current(), None);
        assert_eq!(movement.update(4.99, &mut rng), None);
        let speed_only = movement.update(5.0, &mut rng).unwrap();
        assert!(matches!(speed_only.speed, Some(0.5 | 2.0)));
        assert_eq!(speed_only.gravity, None);
        let speed_snapshot = movement.current().unwrap();
        assert_eq!(speed_snapshot.speed, speed_only.speed);
        assert_eq!(speed_snapshot.gravity, None);
        assert_eq!(movement.update(6.99, &mut rng), None);
        assert_eq!(
            movement.current(),
            Some(speed_snapshot),
            "a life eligible between draws gets the latest speed"
        );
        let both = movement.update(8.0, &mut rng).unwrap();
        assert!(matches!(both.speed, Some(0.5 | 2.0)));
        assert!(both.gravity.is_some_and(|value| (0.5..=1.5).contains(&value)));
        assert_eq!(movement.current(), Some(both), "newly due channels merge with the prior snapshot");
        assert_eq!(movement.update(9.99, &mut rng), None);
        let speed_again = movement.update(10.0, &mut rng).unwrap();
        assert!(speed_again.speed.is_some());
        assert_eq!(speed_again.gravity, None);
        let speed_between = movement.update(12.5, &mut rng).unwrap();
        assert!(speed_between.speed.is_some());
        assert_eq!(speed_between.gravity, None);
        let gravity_again = movement.update(13.0, &mut rng).unwrap();
        assert_eq!(gravity_again.speed, None);
        assert!(gravity_again.gravity.is_some());
    }

    #[test]
    fn periodic_setting_rejects_invalid_intervals_and_distributions() {
        assert!(
            PeriodicSetting {
                interval_seconds: 0.0,
                distribution: PeriodicDistribution::Tiers(vec![1.0]),
            }
            .validate()
            .is_err()
        );
        assert!(
            PeriodicSetting {
                interval_seconds: 1.0,
                distribution: PeriodicDistribution::Tiers(Vec::new()),
            }
            .validate()
            .is_err()
        );
        assert!(
            PeriodicSetting {
                interval_seconds: 1.0,
                distribution: PeriodicDistribution::Range { min: 2.0, max: 1.0 },
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn team_deathmatch_counts_only_distinct_enemy_kills_before_the_deadline() {
        let mut game = TeamDeathmatch::start(10.0, 30.0).unwrap();
        assert_eq!(game.remaining(15.0), 25.0);
        assert!(!game.record_kill(9.99, 2, 3, true));
        assert!(game.record_kill(15.0, 2, 3, true));
        assert!(game.record_kill(20.0, 3, 2, true));
        assert!(!game.record_kill(20.0, 2, 2, true));
        assert!(!game.record_kill(20.0, 2, 3, false));
        assert!(!game.record_kill(20.0, 1, 3, true));
        assert!(!game.record_kill(40.0, 2, 3, true));
        assert_eq!(game.scores(), [1, 1]);
        assert_eq!(game.finish(39.99), None);
        assert_eq!(
            game.finish(40.0),
            Some(TeamResult {
                winner: None,
                scores: [1, 1]
            })
        );
        assert_eq!(game.finish(41.0), None);
        assert!(!game.record_kill(21.0, 2, 3, true));
    }

    #[test]
    fn team_deathmatch_reports_winner_and_rejects_invalid_times() {
        let mut game = TeamDeathmatch::start(0.0, 1.0).unwrap();
        assert!(game.record_kill(0.5, 2, 3, true));
        assert_eq!(
            game.finish(1.0),
            Some(TeamResult {
                winner: Some(2),
                scores: [1, 0]
            })
        );
        assert!(TeamDeathmatch::start(f32::NAN, 1.0).is_err());
        assert!(TeamDeathmatch::start(0.0, f32::INFINITY).is_err());
        assert!(TeamDeathmatch::start(0.0, -1.0).is_err());
        assert!(TeamDeathmatch::start(0.0, 0.0).is_err());
    }
}
