// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{Capabilities, Mode};
use rand::{
    Rng, RngExt,
    seq::{IndexedRandom, SliceRandom},
};
use serde::Deserialize;
use std::fmt;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Mutator {
    BigHead,
    SelfPush,
    GroundAcceleration,
    Friction,
    Speed,
    Gravity,
}

impl fmt::Display for Mutator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::BigHead => "big_head",
            Self::SelfPush => "self_push",
            Self::GroundAcceleration => "ground_acceleration",
            Self::Friction => "friction",
            Self::Speed => "speed",
            Self::Gravity => "gravity",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MutatorScope {
    All,
    Solo,
}

impl MutatorScope {
    pub(crate) fn catalog(self) -> &'static [Mutator] {
        use Mutator::*;
        match self {
            Self::All => &[BigHead, GroundAcceleration, Speed, Gravity, Friction],
            Self::Solo => &[BigHead, SelfPush, Speed, Gravity],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MutatorSkip {
    MainModeDisabled,
    MainModeConflict,
    AllConflict,
    DependencyUnavailable,
    NoEligiblePlayer,
    ApplyFailed,
}

/// Skipping one candidate continues the draw; an unsafe shared state ends it immediately.
#[derive(Debug)]
pub enum MutatorFailure<E> {
    Skip(MutatorSkip),
    Abort(E),
}

impl<E> From<MutatorSkip> for MutatorFailure<E> {
    fn from(reason: MutatorSkip) -> Self {
        Self::Skip(reason)
    }
}

impl fmt::Display for MutatorSkip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::MainModeDisabled => "main_mode_disabled",
            Self::MainModeConflict => "main_mode_conflict",
            Self::AllConflict => "all_conflict",
            Self::DependencyUnavailable => "dependency_unavailable",
            Self::NoEligiblePlayer => "no_eligible_player",
            Self::ApplyFailed => "apply_failed",
        })
    }
}

impl Mutator {
    pub fn availability(self, mode: &Mode, caps: Capabilities) -> Result<(), MutatorSkip> {
        if mode.mutators.vetoes.contains(&self) {
            return Err(MutatorSkip::MainModeDisabled);
        }
        let (conflict, available) = match self {
            Self::BigHead => (mode.big_head.is_some() || mode.can_turn_players_into_chickens(), caps.big_head),
            Self::SelfPush => (
                mode.self_push.enabled() || mode.wall_hang || mode.grapple.is_some() || mode.grants(|group| group.grapple.is_some()),
                caps.self_push,
            ),
            Self::GroundAcceleration => (
                mode.ground_acceleration.is_some() || mode.ground_reverse.is_some(),
                caps.ground_acceleration,
            ),
            Self::Friction => (mode.friction.is_some(), caps.friction),
            Self::Speed => (mode.speed != 1.0 || mode.health_speed || mode.periodic_speed.is_some(), caps.speed),
            Self::Gravity => (mode.gravity != 1.0 || mode.periodic_gravity.is_some(), caps.gravity),
        };
        if conflict {
            Err(MutatorSkip::MainModeConflict)
        } else if !available {
            Err(MutatorSkip::DependencyUnavailable)
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mutators {
    pub all: Option<MutatorRule>,
    pub solo: Option<MutatorRule>,
    pub(crate) vetoes: Vec<Mutator>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MutatorRule {
    pub chance: f64,
    pub count: u32,
    pub candidates: Vec<Mutator>,
    pub(crate) speed: Option<DrawValue>,
    pub(crate) gravity: Option<DrawValue>,
    pub(crate) friction: Option<DrawValue>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub(crate) enum DrawValue {
    Fixed(#[cfg_attr(feature = "schema", schemars(range(min = 0)))] f32),
    Ranges(#[cfg_attr(feature = "schema", schemars(length(min = 1)))] Vec<WeightedRange>),
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(crate) struct WeightedRange {
    #[cfg_attr(feature = "schema", schemars(range(min = 0)))]
    min: f32,
    #[cfg_attr(feature = "schema", schemars(range(min = 0)))]
    max: f32,
    #[serde(default = "unit_weight")]
    weight: u32,
}

fn unit_weight() -> u32 {
    1
}

impl DrawValue {
    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        match self {
            Self::Fixed(value) if !value.is_finite() || *value < 0.0 => Err("must be finite and nonnegative"),
            Self::Ranges(ranges) if !ranges.iter().any(|range| range.weight > 0) => Err("requires at least one positive weight"),
            Self::Ranges(ranges)
                if ranges
                    .iter()
                    .any(|range| !range.min.is_finite() || !range.max.is_finite() || range.min < 0.0 || range.min > range.max) =>
            {
                Err("ranges require finite endpoints with 0 <= min <= max")
            }
            _ => Ok(()),
        }
    }

    fn sample(&self, rng: &mut impl Rng) -> f32 {
        match self {
            Self::Fixed(value) => *value,
            Self::Ranges(ranges) => {
                let range = ranges.choose_weighted(rng, |range| u64::from(range.weight)).expect("validated weights");
                if range.min == range.max {
                    range.min
                } else {
                    rng.random_range(f64::from(range.min)..=f64::from(range.max)) as f32
                }
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum MutatorDraw<T> {
    Disabled,
    Miss,
    EmptyPool,
    Rolled {
        picked: Vec<(Mutator, T)>,
        skipped: Vec<(Mutator, MutatorSkip)>,
    },
}

impl<T> MutatorDraw<T> {
    pub fn picked(&self, candidate: Mutator) -> Option<&T> {
        match self {
            Self::Rolled { picked, .. } => picked.iter().find(|(ability, _)| *ability == candidate).map(|(_, value)| value),
            _ => None,
        }
    }
}

impl MutatorRule {
    /// Friction is an absolute server coefficient; speed and gravity are player multipliers.
    pub fn sample_value(&self, candidate: Mutator, rng: &mut impl Rng) -> Option<f32> {
        if candidate == Mutator::Friction {
            self.friction.as_ref().map(|distribution| distribution.sample(rng))
        } else {
            self.sample_multiplier(candidate, rng)
        }
    }

    pub fn sample_multiplier(&self, candidate: Mutator, rng: &mut impl Rng) -> Option<f32> {
        match candidate {
            Mutator::Speed => self.speed.as_ref(),
            Mutator::Gravity => self.gravity.as_ref(),
            _ => None,
        }
        .map(|distribution| distribution.sample(rng))
    }

    pub fn draw<R: Rng, T>(rule: Option<&Self>, rng: &mut R, mut admit: impl FnMut(Mutator, &mut R) -> Result<T, MutatorSkip>) -> MutatorDraw<T> {
        let Ok(draw) = Self::try_draw::<_, _, std::convert::Infallible>(rule, rng, |ability, rng| admit(ability, rng).map_err(Into::into));
        draw
    }

    pub fn try_draw<R: Rng, T, E>(
        rule: Option<&Self>,
        rng: &mut R,
        mut admit: impl FnMut(Mutator, &mut R) -> Result<T, MutatorFailure<E>>,
    ) -> Result<MutatorDraw<T>, E> {
        let Some(rule) = rule else { return Ok(MutatorDraw::Disabled) };
        if rule.chance == 0.0 || (rule.chance < 1.0 && rng.random::<f64>() >= rule.chance) {
            return Ok(MutatorDraw::Miss);
        }
        if rule.candidates.is_empty() {
            return Ok(MutatorDraw::EmptyPool);
        }
        let mut candidates = rule.candidates.clone();
        if candidates.len() > rule.count as usize {
            candidates.shuffle(rng);
        }
        let mut picked = Vec::new();
        let mut skipped = Vec::new();
        for candidate in candidates {
            match admit(candidate, rng) {
                Ok(value) => {
                    picked.push((candidate, value));
                    if picked.len() == rule.count as usize {
                        break;
                    }
                }
                Err(MutatorFailure::Skip(reason)) => skipped.push((candidate, reason)),
                Err(MutatorFailure::Abort(error)) => return Err(error),
            }
        }
        Ok(MutatorDraw::Rolled { picked, skipped })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Mutator::*;
    use rand::{SeedableRng, rngs::StdRng};

    #[test]
    fn draw_stops_on_miss_and_fills_only_with_distinct_admitted_candidates() {
        let mut rng = StdRng::seed_from_u64(7);
        let mut rule = MutatorRule {
            chance: 0.0,
            count: 2,
            candidates: vec![BigHead, GroundAcceleration],
            speed: None,
            gravity: None,
            friction: None,
        };
        let no_pick = |_, _: &mut StdRng| -> Result<(), MutatorSkip> { panic!("no candidate should be examined") };
        assert_eq!(MutatorRule::draw(None, &mut rng, no_pick), MutatorDraw::Disabled);
        assert_eq!(MutatorRule::draw(Some(&rule), &mut rng, no_pick), MutatorDraw::Miss);
        rule.chance = 1.0;
        assert_eq!(
            MutatorRule::draw(Some(&rule), &mut rng, |_, _| Ok(())),
            MutatorDraw::Rolled {
                picked: vec![(BigHead, ()), (GroundAcceleration, ())],
                skipped: vec![]
            }
        );
        assert_eq!(
            MutatorRule::draw(Some(&rule), &mut rng, |ability, _| {
                if ability == BigHead {
                    Err(MutatorSkip::DependencyUnavailable)
                } else {
                    Ok(())
                }
            }),
            MutatorDraw::Rolled {
                picked: vec![(GroundAcceleration, ())],
                skipped: vec![(BigHead, MutatorSkip::DependencyUnavailable)]
            }
        );
        rule.candidates.clear();
        assert_eq!(MutatorRule::draw(Some(&rule), &mut rng, no_pick), MutatorDraw::EmptyPool);
    }
}
