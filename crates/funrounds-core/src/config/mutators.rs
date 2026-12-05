// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{Leaf, OptionalOverride};
use crate::mutators::DrawValue;
use crate::{Mutator, MutatorRule, MutatorScope};
use serde::Deserialize;
use std::collections::BTreeMap;

pub(super) type MutatorPools = BTreeMap<String, Vec<Mutator>>;

#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub(super) struct MutatorsInput {
    pub(super) all: Leaf<OptionalOverride<RuleInput>>,
    #[cfg_attr(feature = "schema", schemars(transform = solo_schema))]
    pub(super) solo: Leaf<OptionalOverride<RuleInput>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub(super) struct RuleInput {
    #[cfg_attr(feature = "schema", schemars(range(min = 0, max = 1)))]
    chance: Leaf<f64>,
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    count: Leaf<u32>,
    pool: Leaf<String>,
    speed: Leaf<DrawValue>,
    gravity: Leaf<DrawValue>,
    /// Absolute server ground friction; all-player rules only.
    friction: Leaf<DrawValue>,
}

#[cfg(feature = "schema")]
fn solo_schema(schema: &mut schemars::Schema) {
    schema.insert("not".into(), serde_json::json!({"type":"object","required":["friction"]}));
}

#[cfg(feature = "schema")]
pub(super) fn pool_schema(schema: &mut schemars::Schema) {
    if let Some(pool) = schema.get_mut("additionalProperties").and_then(serde_json::Value::as_object_mut) {
        pool.insert("uniqueItems".into(), true.into());
    }
}

#[derive(Clone, Debug)]
pub(super) struct Rules {
    all: Option<ConfiguredRule>,
    solo: Option<ConfiguredRule>,
}

#[derive(Clone, Debug)]
struct ConfiguredRule {
    pool: Option<String>,
    rule: MutatorRule,
}

impl Rules {
    pub(super) fn finish(self) -> Result<(Option<MutatorRule>, Option<MutatorRule>), String> {
        fn finish(input: Option<ConfiguredRule>, scope: &str) -> Result<Option<MutatorRule>, String> {
            let Some(ConfiguredRule { pool, mut rule }) = input else {
                return Ok(None);
            };
            for (ability, configured) in [
                (Mutator::Speed, rule.speed.is_some()),
                (Mutator::Gravity, rule.gravity.is_some()),
                (Mutator::Friction, rule.friction.is_some()),
            ] {
                if !configured && rule.candidates.contains(&ability) {
                    if let Some(name) = &pool {
                        return Err(format!("mutators.{scope}.{ability} is required by pool {name:?}"));
                    }
                    rule.candidates.retain(|&item| item != ability);
                }
            }
            Ok(Some(rule))
        }
        Ok((finish(self.all, "all")?, finish(self.solo, "solo")?))
    }
}

impl MutatorsInput {
    pub(super) fn resolve(self, base: Option<&Rules>, pools: &MutatorPools) -> Result<Rules, String> {
        fn rule(
            input: Leaf<OptionalOverride<RuleInput>>,
            base: Option<&ConfiguredRule>,
            pools: &MutatorPools,
            scope: MutatorScope,
        ) -> Result<Option<ConfiguredRule>, String> {
            let input = match input.0 {
                None => return Ok(base.cloned()),
                Some(OptionalOverride::Clear(_)) => return Ok(None),
                Some(OptionalOverride::Value(input)) => input,
            };
            let prefix = match scope {
                MutatorScope::All => "mutators.all",
                MutatorScope::Solo => "mutators.solo",
            };
            let chance = input.chance.0.or(base.map(|base| base.rule.chance)).unwrap_or(1.0);
            if !(0.0..=1.0).contains(&chance) {
                return Err(format!("{prefix}.chance must be between 0 and 1"));
            }
            let count = input.count.0.or(base.map(|base| base.rule.count)).unwrap_or(1);
            if count == 0 {
                return Err(format!("{prefix}.count must be positive"));
            }
            let pool_name = input.pool.0.or_else(|| base.and_then(|base| base.pool.clone()));
            let candidates = match &pool_name {
                Some(name) => {
                    let pool = pools.get(name).ok_or_else(|| format!("{prefix}.pool references unknown pool {name:?}"))?;
                    if let Some(item) = pool.iter().find(|item| !scope.catalog().contains(item)) {
                        return Err(format!("{prefix}.pool {name:?} cannot include {item}"));
                    }
                    pool.clone()
                }
                None => scope.catalog().to_vec(),
            };
            let speed = input.speed.0.or_else(|| base.and_then(|base| base.rule.speed.clone()));
            let gravity = input.gravity.0.or_else(|| base.and_then(|base| base.rule.gravity.clone()));
            if scope == MutatorScope::Solo && input.friction.0.is_some() {
                return Err("mutators.solo.friction is only valid in mutators.all".into());
            }
            let friction = input.friction.0.or_else(|| base.and_then(|base| base.rule.friction.clone()));
            for (name, distribution) in [("speed", &speed), ("gravity", &gravity), ("friction", &friction)] {
                if let Some(distribution) = distribution {
                    distribution.validate().map_err(|error| format!("{prefix}.{name}: {error}"))?;
                }
            }
            Ok(Some(ConfiguredRule {
                pool: pool_name,
                rule: MutatorRule {
                    chance,
                    count,
                    candidates,
                    speed,
                    gravity,
                    friction,
                },
            }))
        }

        Ok(Rules {
            all: rule(self.all, base.and_then(|base| base.all.as_ref()), pools, MutatorScope::All)?,
            solo: rule(self.solo, base.and_then(|base| base.solo.as_ref()), pools, MutatorScope::Solo)?,
        })
    }
}
