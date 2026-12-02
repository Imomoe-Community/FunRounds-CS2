// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::*;

mod abilities;
mod combat;
mod economy;
mod input;
pub(crate) mod load;
mod loadout;
mod logging;
mod movement;
mod mutators;
mod resolve;
mod rules;
mod stats;
mod validate;
mod visual;

#[cfg(feature = "schema")]
mod schema;
#[cfg(feature = "schema")]
pub use schema::config_schemas;
#[cfg(test)]
pub(crate) mod tests;

use input::*;
pub(crate) use input::{Leaf, OptionalOverride};
pub use logging::{LogLevel, LoggingConfig};
pub(crate) use resolve::{choose_optional, merge_ability, valid_movement_multiplier};
#[cfg(feature = "schema")]
pub(crate) use schema::nonnegative_override;
pub use visual::{NightVisionSettings, WorldScale, WorldScalePolicy};

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub default_language: String,
    pub logging: LoggingConfig,
    pub hostage_rescue_compat: bool,
    pub hostage_rescue_compat_configured: bool,
    pub prices: CashPrices,
    pub warmup: Option<WarmupConfig>,
    pub chicken: Option<ChickenConfig>,
    /// Presence of `[healthshot]` opts in to replacing native healthshot healing.
    pub healthshot: Option<HealthshotConfig>,
    pub night_vision: Option<NightVisionSettings>,
    pub modes: Vec<Mode>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct CashPrices {
    pub c4_cash: u32,
    pub healthshot_cash: u32,
    pub chicken_cash: u32,
}

impl Default for CashPrices {
    fn default() -> Self {
        Self {
            c4_cash: 10_000,
            healthshot_cash: 4_000,
            chicken_cash: 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WarmupConfig {
    pub enabled: bool,
    pub mode: Mode,
}

impl Config {
    pub fn parse_with_bundle(source: &str, bundle: &TextBundle) -> Result<Self, String> {
        let config = Self::parse(source)?;
        bundle.validate_config(&config)?;
        Ok(config)
    }
    pub fn parse(source: &str) -> Result<Self, String> {
        load::parse(source)
    }
    pub fn load(path: &std::path::Path) -> Result<Self, String> {
        load::load(path)
    }
}

pub(crate) fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}
#[cfg(feature = "schema")]
pub(crate) use schema::{catalog_messages, hold_requires_restriction, non_null, positive, target_control_requires_effect};
