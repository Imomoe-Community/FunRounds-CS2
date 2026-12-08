// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use rand::{Rng, RngExt};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RandomDamage {
    pub amount: f32,
    pub attacker_heal: i32,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RandomDamageSettings {
    #[cfg_attr(feature = "schema", schemars(length(min = 1)))]
    tiers: Vec<DamageTier>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
struct DamageTier {
    weight: u32,
    kind: TierKind,
    min: f32,
    max: f32,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
enum TierKind {
    Multiplier,
    AttackerHeal,
    TargetHealthMultiplier,
    TargetHealth,
}

impl RandomDamageSettings {
    #[cfg(feature = "legacy-v1-migrate")]
    pub(crate) fn to_config_value(&self) -> serde_json::Value {
        serde_json::json!({"tiers": self.tiers})
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if !self.tiers.iter().any(|tier| tier.weight > 0) {
            return Err("tiers must include a positive weight".into());
        }
        for (index, tier) in self.tiers.iter().enumerate() {
            if !tier.min.is_finite() || !tier.max.is_finite() || tier.min > tier.max {
                return Err(format!("tiers.{index}: min and max must be finite with min <= max"));
            }
            if tier.kind != TierKind::Multiplier && tier.min < 0.0 {
                return Err(format!("tiers.{index}: min must be nonnegative for this kind"));
            }
        }
        Ok(())
    }

    pub fn sample(&self, damage: f32, target_health: i32, rng: &mut impl Rng) -> Option<RandomDamage> {
        if !damage.is_finite() || damage == 0.0 || target_health <= 0 {
            return None;
        }
        let total = self.tiers.iter().map(|tier| u64::from(tier.weight)).sum();
        if total == 0 {
            return None;
        }
        let mut roll = rng.random_range(0..total);
        let tier = self
            .tiers
            .iter()
            .find(|tier| {
                let weight = u64::from(tier.weight);
                if roll < weight {
                    true
                } else {
                    roll -= weight;
                    false
                }
            })
            .expect("draw uses the sum of weights");

        let factor = if tier.min == tier.max {
            tier.min
        } else if tier.kind == TierKind::AttackerHeal && tier.min.fract() == 0.0 && tier.max.fract() == 0.0 && tier.max < i64::MAX as f32 {
            rng.random_range(tier.min as i64..=tier.max as i64) as f32
        } else {
            // Widen the interval so even opposite-sign finite f32 endpoints can be sampled.
            rng.random_range(f64::from(tier.min)..=f64::from(tier.max)) as f32
        };
        let health = target_health as f32;
        let (amount, attacker_heal) = match tier.kind {
            TierKind::Multiplier => (damage * factor, 0),
            TierKind::AttackerHeal => (damage, (damage * factor).floor().max(0.0) as i32),
            TierKind::TargetHealthMultiplier => (damage * health * factor, 0),
            TierKind::TargetHealth => (health * factor, 0),
        };
        Some(RandomDamage { amount, attacker_heal })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{SeedableRng, rngs::StdRng};
    use serde_json::json;

    fn settings(kind: &str, min: f32, max: f32) -> RandomDamageSettings {
        serde_json::from_value(json!({
            "tiers": [
                {"weight": 0, "kind": "target_health", "min": 0, "max": 0},
                {"weight": 1, "kind": kind, "min": min, "max": max}
            ]
        }))
        .unwrap()
    }

    #[test]
    fn samples_each_equation_and_skips_zero_weight_tiers() {
        let mut rng = StdRng::seed_from_u64(1);
        for (kind, factor, amount, attacker_heal) in [
            ("multiplier", -0.5, -6.0, 0),
            ("multiplier", 0.0, 0.0, 0),
            ("attacker_heal", 3.0, 12.0, 36),
            ("target_health_multiplier", 0.5, 600.0, 0),
            ("target_health", 10.0, 1000.0, 0),
        ] {
            let settings = settings(kind, factor, factor);
            settings.validate().unwrap();
            assert_eq!(settings.sample(12.0, 100, &mut rng), Some(RandomDamage { amount, attacker_heal }));
        }
        assert_eq!(settings("multiplier", -0.5, -0.5).sample(-12.0, 100, &mut rng).unwrap().amount, 6.0);
        assert!(
            settings("multiplier", -f32::MAX, f32::MAX)
                .sample(1.0, 100, &mut rng)
                .unwrap()
                .amount
                .is_finite()
        );
        assert!(
            settings("multiplier", f32::MAX, f32::MAX)
                .sample(2.0, 100, &mut rng)
                .unwrap()
                .amount
                .is_infinite()
        );
    }

    #[test]
    fn attacker_heal_samples_whole_factors_inclusively() {
        let mut rng = StdRng::seed_from_u64(1);
        let settings = settings("attacker_heal", 1.0, 10.0);
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..256 {
            let heal = settings.sample(12.0, 100, &mut rng).unwrap().attacker_heal;
            assert_eq!(heal % 12, 0);
            seen.insert(heal / 12);
        }
        assert_eq!(seen.into_iter().collect::<Vec<_>>(), (1..=10).collect::<Vec<_>>());
    }

    #[test]
    fn rejects_invalid_weights_or_ranges() {
        assert!(RandomDamageSettings { tiers: vec![] }.validate().is_err());
        for kind in ["attacker_heal", "target_health_multiplier", "target_health"] {
            assert!(settings(kind, -1.0, 0.0).validate().is_err());
        }
        assert!(settings("multiplier", 1.0, -1.0).validate().is_err());
        let mut settings = settings("multiplier", 0.0, 1.0);
        settings.tiers[1].weight = 0;
        assert!(settings.validate().is_err());
        settings.tiers[1].weight = 1;
        settings.tiers[1].max = f32::INFINITY;
        assert!(settings.validate().is_err());
    }
}
