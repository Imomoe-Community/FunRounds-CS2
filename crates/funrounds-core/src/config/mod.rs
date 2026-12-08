// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::*;

mod abilities;
mod combat;
mod economy;
mod input;
pub(crate) mod load;
mod loadout;
mod movement;
mod mutators;
pub(crate) mod resolve;
mod rules;
mod stats;
mod validate;
mod visual;

#[cfg(test)]
pub(crate) mod tests;

pub(crate) use crate::jsonc::{present, valid_ascii_id};
pub use crate::shared_config::{CashPrices, LoggingConfig, NightVisionSettings, QuickDefuseSettings};
use input::*;
pub(crate) use input::{Leaf, OptionalOverride};
pub(crate) use resolve::{choose_optional, merge_ability, valid_movement_multiplier};
pub use visual::{WorldScale, WorldScalePolicy};

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub default_language: String,
    pub logging: LoggingConfig,
    pub hostage_rescue_compat: bool,
    pub prices: CashPrices,
    pub warmup: Option<WarmupConfig>,
    pub chicken: Option<ChickenConfig>,
    /// Presence of `[healthshot]` opts in to replacing native healthshot healing.
    pub healthshot: Option<HealthshotConfig>,
    pub night_vision: Option<NightVisionSettings>,
    pub quick_defuse: Option<QuickDefuseSettings>,
    pub choice_card: Option<ChoiceCardSettings>,
    pub ability_presets: std::collections::BTreeMap<String, AbilityGroup>,
    pub modes: Vec<Mode>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WarmupConfig {
    pub enabled: bool,
    pub mode: Mode,
}

impl Config {
    pub fn parse(source: &str) -> Result<Self, String> {
        Self::parse_set("<config>", source, Vec::new())
    }
    #[cfg(test)]
    pub fn load(path: &std::path::Path) -> Result<Self, String> {
        load::load(path)
    }
}
