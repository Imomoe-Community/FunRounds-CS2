// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::GrenadeSet;
use rand::RngExt;
use serde::Deserialize;

/// Random fuse choices for a configured grenade projectile. One entry is sampled uniformly
/// from the combined short and long lists at throw time.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RandomGrenadeFuseSettings {
    #[serde(default = "GrenadeSet::legacy_he")]
    pub grenades: GrenadeSet,
    #[serde(default)]
    pub short_seconds: Vec<f32>,
    #[serde(default)]
    pub long_seconds: Vec<f32>,
    #[serde(default = "default_guidance_first")]
    pub guidance_first: bool,
    #[serde(default = "default_dud_after_landing_seconds")]
    pub dud_after_landing_seconds: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RandomGrenadeFuseChoice {
    pub seconds: f32,
    pub kind: RandomGrenadeFuseKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RandomGrenadeFuseKind {
    Short,
    Long,
}

const fn default_guidance_first() -> bool {
    true
}

const fn default_dud_after_landing_seconds() -> f32 {
    5.0
}

impl RandomGrenadeFuseSettings {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.short_seconds.is_empty() && self.long_seconds.is_empty() {
            return Err("random_grenade_fuse requires at least one fuse choice");
        }
        if self
            .short_seconds
            .iter()
            .chain(&self.long_seconds)
            .any(|seconds| !seconds.is_finite() || *seconds < 0.0)
        {
            return Err("random_grenade_fuse fuse choices must be finite and non-negative");
        }
        if !self.dud_after_landing_seconds.is_finite() || self.dud_after_landing_seconds < 0.0 {
            return Err("random_grenade_fuse dud_after_landing_seconds must be finite and non-negative");
        }
        Ok(())
    }

    pub fn sample(&self, rng: &mut impl rand::Rng) -> Option<RandomGrenadeFuseChoice> {
        let total = self.short_seconds.len().checked_add(self.long_seconds.len())?;
        if total == 0 {
            return None;
        }
        let choice = rng.random_range(0..total);
        if let Some(seconds) = self.short_seconds.get(choice) {
            Some(RandomGrenadeFuseChoice {
                seconds: *seconds,
                kind: RandomGrenadeFuseKind::Short,
            })
        } else {
            Some(RandomGrenadeFuseChoice {
                seconds: self.long_seconds[choice - self.short_seconds.len()],
                kind: RandomGrenadeFuseKind::Long,
            })
        }
    }
}

/// Terminal action for a grenade whose fuse and other triggers share one
/// lifecycle. The caller performs the corresponding engine action and retires
/// the projectile exactly once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrenadeTerminal {
    Wait,
    ProximityDetonation,
    TimedDetonation,
    DudConversion,
}

/// Resolve competing grenade terminal events in contract order:
/// proximity, expired fuse, then a landed long-fuse dud.
///
/// The deadline is the effective fuse deadline after any guidance pause policy
/// has been applied. stable_landing_elapsed is Some only while the projectile
/// remains continuously grounded; callers reset it on takeoff.
pub fn resolve_grenade_terminal(
    now: f64,
    deadline: f64,
    proximity_ready: bool,
    stable_landing_elapsed: Option<f64>,
    dud_after_landing_seconds: f64,
) -> GrenadeTerminal {
    if proximity_ready {
        return GrenadeTerminal::ProximityDetonation;
    }
    if now.is_finite() && deadline.is_finite() && now >= deadline {
        return GrenadeTerminal::TimedDetonation;
    }
    if now.is_finite()
        && deadline.is_finite()
        && now < deadline
        && dud_after_landing_seconds.is_finite()
        && dud_after_landing_seconds >= 0.0
        && stable_landing_elapsed.is_some_and(|elapsed| elapsed.is_finite() && elapsed >= dud_after_landing_seconds)
    {
        return GrenadeTerminal::DudConversion;
    }
    GrenadeTerminal::Wait
}

#[cfg(test)]
mod tests {
    use super::{GrenadeTerminal as Terminal, RandomGrenadeFuseKind, RandomGrenadeFuseSettings, resolve_grenade_terminal as resolve};
    use rand::{SeedableRng, rngs::StdRng};

    fn settings() -> RandomGrenadeFuseSettings {
        RandomGrenadeFuseSettings {
            grenades: Default::default(),
            short_seconds: vec![0.0, 0.6],
            long_seconds: vec![8.0],
            guidance_first: true,
            dud_after_landing_seconds: 5.0,
        }
    }

    #[test]
    fn samples_once_from_the_combined_choices_and_keeps_fuse_class() {
        let settings = settings();
        let mut rng = StdRng::seed_from_u64(0x14_15_12);
        let choices = (0..128).filter_map(|_| settings.sample(&mut rng)).collect::<Vec<_>>();
        assert!(
            choices
                .iter()
                .any(|choice| choice.seconds == 0.0 && choice.kind == RandomGrenadeFuseKind::Short)
        );
        assert!(
            choices
                .iter()
                .any(|choice| choice.seconds == 0.6 && choice.kind == RandomGrenadeFuseKind::Short)
        );
        assert!(
            choices
                .iter()
                .any(|choice| choice.seconds == 8.0 && choice.kind == RandomGrenadeFuseKind::Long)
        );
    }

    #[test]
    fn invalid_fuse_choices_cannot_be_sampled() {
        let mut empty_choices = settings();
        empty_choices.short_seconds.clear();
        empty_choices.long_seconds.clear();
        assert!(empty_choices.validate().is_err());
        assert!(empty_choices.sample(&mut StdRng::seed_from_u64(1)).is_none());
        let mut non_finite_choice = settings();
        non_finite_choice.short_seconds[0] = f32::NAN;
        assert!(non_finite_choice.validate().is_err());
        let mut negative_dud_delay = settings();
        negative_dud_delay.dud_after_landing_seconds = -1.0;
        assert!(negative_dud_delay.validate().is_err());
    }

    #[test]
    fn proximity_wins_over_due_fuse_and_dud() {
        assert_eq!(resolve(5.0, 5.0, true, Some(9.0), 5.0), Terminal::ProximityDetonation);
    }

    #[test]
    fn due_fuse_wins_over_landed_dud() {
        assert_eq!(resolve(5.0, 5.0, false, Some(9.0), 5.0), Terminal::TimedDetonation);
    }

    #[test]
    fn converts_only_a_stable_landing_before_deadline() {
        assert_eq!(resolve(4.0, 5.0, false, Some(5.0), 5.0), Terminal::DudConversion);
        assert_eq!(resolve(4.0, 5.0, false, Some(4.99), 5.0), Terminal::Wait);
        assert_eq!(resolve(4.0, 5.0, false, None, 5.0), Terminal::Wait);
    }

    #[test]
    fn malformed_clock_or_duration_never_creates_a_terminal_action() {
        assert_eq!(resolve(f64::NAN, 5.0, false, Some(8.0), 5.0), Terminal::Wait);
        assert_eq!(resolve(4.0, f64::NAN, false, Some(8.0), 5.0), Terminal::Wait);
        assert_eq!(resolve(4.0, 5.0, false, Some(8.0), f64::NAN), Terminal::Wait);
        assert_eq!(resolve(4.0, 5.0, false, Some(f64::NAN), 5.0), Terminal::Wait);
    }
}
