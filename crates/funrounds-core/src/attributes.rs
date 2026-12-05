// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use rand::{Rng, RngExt, distr::uniform::SampleUniform};
use serde::Deserialize;
use std::fmt;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AttributeRange<T = u16> {
    pub min: T,
    pub max: T,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum AttributeValue<T = u16> {
    Fixed(T),
    Range(AttributeRange<T>),
}

impl<T: Copy + PartialOrd + SampleUniform> AttributeValue<T> {
    pub fn validate(self, minimum: T, maximum: T) -> bool {
        let (min, max) = match self {
            Self::Fixed(value) => (value, value),
            Self::Range(range) => (range.min, range.max),
        };
        minimum <= min && min <= max && max <= maximum
    }

    pub fn sample(self, rng: &mut impl Rng) -> T {
        match self {
            Self::Fixed(value) => value,
            Self::Range(range) => rng.random_range(range.min..=range.max),
        }
    }
}

impl<T: fmt::Display> fmt::Display for AttributeValue<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fixed(value) => value.fmt(f),
            Self::Range(range) => write!(f, "{}..={}", range.min, range.max),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum RandomHelmet {
    Random,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum HelmetValue {
    Fixed(bool),
    Random(RandomHelmet),
    #[serde(skip)]
    FromArmor,
}

impl fmt::Display for HelmetValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fixed(value) => value.fmt(f),
            Self::Random(_) => f.write_str("random"),
            Self::FromArmor => f.write_str("from_armor"),
        }
    }
}

// The native damage path subtracts health through f32. At 100,000,000
// a 1 HP hit reports damage but does not decrement the pawn's health.
pub const MAX_SETTLED_HEALTH: i32 = 1 << 24;
pub const MAX_NATIVE_ARMOR: i32 = 100_000_000;

pub fn capped_growth(current: i32, next: i64, ceiling: i32) -> i32 {
    next.min(i64::from(ceiling)).max(i64::from(current)) as i32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LifeAttributes {
    pub health: i32,
    pub armor: i32,
    pub helmet: bool,
}

impl LifeAttributes {
    pub fn sample(health: AttributeValue<i32>, armor: AttributeValue<i32>, helmet: HelmetValue, rng: &mut impl Rng) -> Self {
        let health = health.sample(rng);
        let armor = armor.sample(rng);
        let helmet = match helmet {
            HelmetValue::Fixed(value) => value,
            HelmetValue::Random(RandomHelmet::Random) => rng.random_bool(0.5),
            HelmetValue::FromArmor => armor > 0,
        };
        Self { health, armor, helmet }
    }
}

impl crate::Mode {
    pub fn sample_attributes(&self, rng: &mut impl Rng) -> LifeAttributes {
        LifeAttributes::sample(self.health, self.armor, self.helmet, rng)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{SeedableRng, rngs::StdRng};
    use std::collections::HashSet;

    #[test]
    fn fixed_values_and_helmet_inference_preserve_the_original_contract() {
        let mut rng = StdRng::seed_from_u64(3);
        for armor in [0, 17, 1000] {
            let attributes = LifeAttributes::sample(AttributeValue::Fixed(123), AttributeValue::Fixed(armor), HelmetValue::FromArmor, &mut rng);
            assert_eq!(
                attributes,
                LifeAttributes {
                    health: 123,
                    armor,
                    helmet: armor > 0
                }
            );
            let explicit = LifeAttributes::sample(
                AttributeValue::Fixed(123),
                AttributeValue::Fixed(armor),
                HelmetValue::Fixed(false),
                &mut rng,
            );
            assert!(!explicit.helmet);
        }
    }

    #[test]
    fn ranges_include_both_endpoints_and_helmet_is_independent_of_armor() {
        let mut rng = StdRng::seed_from_u64(19);
        let mut observed = HashSet::new();
        for _ in 0..256 {
            let attributes = LifeAttributes::sample(
                AttributeValue::Range(AttributeRange { min: 1, max: 2 }),
                AttributeValue::Range(AttributeRange { min: 0, max: 1 }),
                HelmetValue::Random(RandomHelmet::Random),
                &mut rng,
            );
            assert!((1..=2).contains(&attributes.health));
            assert!(attributes.armor <= 1);
            observed.insert((attributes.health, attributes.armor, attributes.helmet));
        }
        assert_eq!(observed.len(), 8);
        assert_eq!(AttributeValue::Range(AttributeRange { min: 999, max: 999 }).sample(&mut rng), 999);
    }

    #[test]
    fn validation_rejects_reversed_and_out_of_bounds_ranges() {
        assert!(AttributeValue::Range(AttributeRange { min: 1, max: u16::MAX }).validate(1, u16::MAX));
        assert!(AttributeValue::Range(AttributeRange { min: 0, max: u16::MAX }).validate(0, u16::MAX));
        for value in [
            AttributeValue::Fixed(0),
            AttributeValue::Range(AttributeRange { min: 9, max: 8 }),
            AttributeValue::Range(AttributeRange { min: 1, max: 10001 }),
        ] {
            assert!(!value.validate(1, 10000));
        }
    }

    #[test]
    fn configured_ranges_inherit_and_fixed_overrides_keep_their_meaning() {
        let config = crate::Config::parse(
            r#"{
    "defaults": {
        "stats": {
            "health": {
                "min": 13,
                "max": 17
            },
            "armor": {
                "min": 0,
                "max": 3
            },
            "helmet": "random"
        }
    },
    "modes": [
        {
            "id": "range-inherited",
            "enabled": true,
            "name": "Inherited range",
            "description": "Synthetic random attributes"
        },
        {
            "id": "fixed-override",
            "enabled": true,
            "name": "Fixed override",
            "description": "Fixed values replace ranges",
            "stats": {
                "health": 71,
                "armor": 8,
                "helmet": false
            }
        }
    ]
}"#,
        )
        .unwrap();
        let mut rng = StdRng::seed_from_u64(91);
        let value = config.modes[0].sample_attributes(&mut rng);
        assert!((13..=17).contains(&value.health));
        assert!(value.armor <= 3);
        assert_eq!(
            config.modes[1].sample_attributes(&mut rng),
            LifeAttributes {
                health: 71,
                armor: 8,
                helmet: false
            }
        );
    }

    #[test]
    fn invalid_random_inputs_are_rejected_before_replacing_a_configuration() {
        let mode_with_stats = |stats: &str| {
            format!(
                r#"{{
    "modes": [
        {{
            "id": "validation",
            "enabled": true,
            "name": "Validation",
            "description": "Synthetic range validation",
            "stats": {stats}
        }}
    ]
}}"#
            )
        };
        for stats in [
            r#"{"health":{"min":0,"max":4}}"#,
            r#"{"health":{"min":16777217,"max":16777217}}"#,
            r#"{"health":{"min":10,"max":9}}"#,
            r#"{"health":{"min":1}}"#,
            r#"{"health":{"min":1,"max":2,"step":1}}"#,
            r#"{"armor":{"min":-1,"max":10}}"#,
            r#"{"armor":{"min":0,"max":100000001}}"#,
            r#"{"armor":100000001}"#,
            r#"{"helmet":"sometimes"}"#,
            r#"{"helmet":1}"#,
        ] {
            assert!(crate::Config::parse(&mode_with_stats(stats)).is_err(), "{stats}");
        }
        for stats in [r#"{"health":16777216}"#, r#"{"armor":10000}"#, r#"{"armor":100000000}"#] {
            assert!(crate::Config::parse(&mode_with_stats(stats)).is_ok(), "{stats}");
        }
        let overridden_default = mode_with_stats(r#"{"health":100}"#).replace(r#""modes":"#, r#""defaults":{"stats":{"health":16777217}}, "modes":"#);
        assert!(
            crate::Config::parse(&overridden_default)
                .unwrap_err()
                .contains("health must be in 1..=16777216")
        );
    }
}
