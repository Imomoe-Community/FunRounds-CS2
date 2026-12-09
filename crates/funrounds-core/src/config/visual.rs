// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::input::*;
use crate::chicken::{WORLD_SCALE_MAX, WORLD_SCALE_MIN};
pub use crate::shared_config::{NightVisionSettings, QuickDefuseSettings};

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(super) enum NightVisionInput {
    Disabled(bool),
    Settings(NightVisionSettings),
}

impl NightVisionInput {
    pub(super) fn resolve(self) -> Result<Option<NightVisionSettings>, &'static str> {
        let settings = match self {
            Self::Disabled(false) => return Ok(None),
            Self::Disabled(true) => return Err("use false to disable night vision or an object to configure it"),
            Self::Settings(settings) => settings,
        };
        settings.validate()?;
        Ok(Some(settings))
    }
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(super) enum QuickDefuseInput {
    Disabled(bool),
    Settings(QuickDefuseSettings),
}

impl QuickDefuseInput {
    pub(super) fn resolve(self) -> Result<Option<QuickDefuseSettings>, &'static str> {
        match self {
            Self::Disabled(false) => Ok(None),
            Self::Disabled(true) => Err("use false to disable QuickDefuse or an object to configure it"),
            Self::Settings(settings) => {
                settings.validate()?;
                Ok(Some(settings))
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum WorldScalePolicy {
    Disabled,
    #[default]
    Legacy,
    Range {
        min: f32,
        max: f32,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WorldScale {
    pub dropped_weapon: WorldScalePolicy,
    pub planted_c4: WorldScalePolicy,
    pub c4_chicken: WorldScalePolicy,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum WorldScalePreset {
    Legacy,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WorldScaleRange {
    min: f64,
    max: f64,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(untagged)]
enum WorldScaleValue {
    Preset(WorldScalePreset),
    Fixed(f64),
    Range(WorldScaleRange),
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct WorldScaleInput {
    /// Absolute model scale for dropped weapons.
    dropped_weapon: Leaf<OptionalOverride<WorldScaleValue>>,
    /// Absolute model scale for a normally planted C4.
    planted_c4: Leaf<OptionalOverride<WorldScaleValue>>,
    /// Scale multiplier for the chicken and its attached C4.
    c4_chicken: Leaf<OptionalOverride<WorldScaleValue>>,
}

impl WorldScaleInput {
    pub(super) fn resolve(self, defaults: Self) -> Result<WorldScale, String> {
        fn leaf(
            setting: Leaf<OptionalOverride<WorldScaleValue>>,
            default: Leaf<OptionalOverride<WorldScaleValue>>,
            name: &str,
        ) -> Result<WorldScalePolicy, String> {
            let Some(setting) = setting.0.or(default.0) else {
                return Ok(WorldScalePolicy::Legacy);
            };
            let range = match setting {
                OptionalOverride::Clear(false) => return Ok(WorldScalePolicy::Disabled),
                OptionalOverride::Clear(true) => return Err(format!("{name} accepts false, not true")),
                OptionalOverride::Value(WorldScaleValue::Preset(WorldScalePreset::Legacy)) => return Ok(WorldScalePolicy::Legacy),
                OptionalOverride::Value(WorldScaleValue::Fixed(value)) => WorldScaleRange { min: value, max: value },
                OptionalOverride::Value(WorldScaleValue::Range(range)) => range,
            };
            if !(WORLD_SCALE_MIN..=WORLD_SCALE_MAX).contains(&range.min) || !(range.min..=WORLD_SCALE_MAX).contains(&range.max) {
                return Err(format!("{name} requires 0.5 <= min <= max <= 15"));
            }
            Ok(WorldScalePolicy::Range {
                min: range.min as f32,
                max: range.max as f32,
            })
        }
        Ok(WorldScale {
            dropped_weapon: leaf(self.dropped_weapon, defaults.dropped_weapon, "dropped_weapon")?,
            planted_c4: leaf(self.planted_c4, defaults.planted_c4, "planted_c4")?,
            c4_chicken: leaf(self.c4_chicken, defaults.c4_chicken, "c4_chicken")?,
        })
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum HudElement {
    All,
    Radar,
    Crosshair,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct VisualInput {
    /// Player model RGB render tint `[R, G, B]` (`0..=255`); `false`/`null` clears inherited defaults.
    pub(super) color: Leaf<OptionalOverride<[u8; 3]>>,
    /// Render player models semi-transparently.
    pub(super) translucent: Leaf<bool>,
    /// Player field of view (`1..=179`); `false`/`null` clears inherited defaults.
    pub(super) fov: Leaf<OptionalOverride<i32>>,
    /// HUD elements to hide (`all`, `radar`, `crosshair`); whole list replaces (`[]` clears).
    pub(super) hide_hud: Leaf<Vec<HudElement>>,
    /// Hide player target identification and overhead team markers (`null` leaves host value unchanged).
    pub(super) hide_player_identification: Leaf<Option<bool>>,
    /// Speed-based ghost invisibility settings; `false`/`null` clears inherited defaults.
    pub(super) ghost: Leaf<OptionalOverride<GhostInput>>,
    /// Centered third-person camera settings; `false`/`null` clears inherited defaults.
    pub(super) third_person: Leaf<OptionalOverride<ThirdPersonInput>>,
    /// World item scale policies. Omitted leaves inherit; false or null disables scaling.
    pub(super) world_scale: WorldScaleInput,
}
