// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::input::*;
use rand::RngExt;

const WORLD_SCALE_MIN: f64 = 0.5;
const WORLD_SCALE_MAX: f64 = 15.0;
const EXPOSURE_MIN: f64 = 0.5;
const EXPOSURE_MAX: f64 = 2.0;
const FADE_MAX: f64 = 1.0;
const COOLDOWN_MAX: f64 = 3.0;

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct NightVisionSettings {
    /// Minimum exposure.
    #[cfg_attr(feature = "schema", schemars(transform = exposure_bounds))]
    pub exposure_min: f64,
    /// Maximum exposure.
    #[cfg_attr(feature = "schema", schemars(transform = exposure_bounds))]
    pub exposure_max: f64,
    /// Exposure transition time in seconds.
    #[cfg_attr(feature = "schema", schemars(transform = fade_bounds))]
    pub fade_seconds: f64,
    /// Time between successful toggles, in seconds.
    #[cfg_attr(feature = "schema", schemars(transform = cooldown_bounds))]
    pub cooldown_seconds: f64,
    /// Optional sound cue played only to the player on activation.
    #[cfg_attr(feature = "schema", schemars(regex(pattern = "\\S")))]
    pub cue_on: Option<String>,
    /// Optional sound cue played only to the player on deactivation.
    #[cfg_attr(feature = "schema", schemars(regex(pattern = "\\S")))]
    pub cue_off: Option<String>,
}

impl Default for NightVisionSettings {
    fn default() -> Self {
        Self {
            exposure_min: 1.5,
            exposure_max: 1.5,
            fade_seconds: 0.0,
            cooldown_seconds: 0.0,
            cue_on: None,
            cue_off: None,
        }
    }
}

#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub(super) enum NightVisionInput {
    Disabled(#[cfg_attr(feature = "schema", schemars(transform = false_only))] bool),
    Settings(NightVisionSettings),
}

impl NightVisionInput {
    pub(super) fn resolve(self) -> Result<Option<NightVisionSettings>, &'static str> {
        let settings = match self {
            Self::Disabled(false) => return Ok(None),
            Self::Disabled(true) => return Err("use false to disable night vision or an object to configure it"),
            Self::Settings(settings) => settings,
        };
        if !(EXPOSURE_MIN..=EXPOSURE_MAX).contains(&settings.exposure_min) || !(settings.exposure_min..=EXPOSURE_MAX).contains(&settings.exposure_max)
        {
            return Err("require 0.5 <= exposure_min <= exposure_max <= 2.0");
        }
        if !(0.0..=FADE_MAX).contains(&settings.fade_seconds) {
            return Err("fade_seconds must be in [0, 1]");
        }
        if !(0.0..=COOLDOWN_MAX).contains(&settings.cooldown_seconds) {
            return Err("cooldown_seconds must be in [0, 3]");
        }
        if settings.cue_on.iter().chain(&settings.cue_off).any(|cue| cue.trim().is_empty()) {
            return Err("cue_on and cue_off must be nonempty names or null");
        }
        Ok(Some(settings))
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

impl WorldScalePolicy {
    pub fn sample(self, rng: &mut impl rand::Rng) -> Option<f32> {
        Some(match self {
            Self::Disabled => return None,
            Self::Legacy => match rng.random_range(1..=5) {
                5 => rng.random_range(3.0..=WORLD_SCALE_MAX as f32),
                4 => rng.random_range(WORLD_SCALE_MIN as f32..=0.75),
                _ => rng.random_range(0.75..=3.0),
            },
            Self::Range { min, max } if min == max => min,
            Self::Range { min, max } => rng.random_range(min..=max),
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WorldScale {
    pub dropped_weapon: WorldScalePolicy,
    pub planted_c4: WorldScalePolicy,
    pub c4_chicken: WorldScalePolicy,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
enum WorldScalePreset {
    Legacy,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
struct WorldScaleRange {
    #[cfg_attr(feature = "schema", schemars(transform = world_scale_bounds))]
    min: f64,
    #[cfg_attr(feature = "schema", schemars(transform = world_scale_bounds))]
    max: f64,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
enum WorldScaleValue {
    Preset(WorldScalePreset),
    Fixed(#[cfg_attr(feature = "schema", schemars(transform = world_scale_bounds))] f64),
    Range(WorldScaleRange),
}

#[derive(Clone, Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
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

#[cfg(feature = "schema")]
fn false_only(schema: &mut schemars::Schema) {
    schema.insert("const".into(), false.into());
}

#[cfg(feature = "schema")]
fn number_bounds(schema: &mut schemars::Schema, min: f64, max: f64) {
    schema.insert("minimum".into(), serde_json::json!(min));
    schema.insert("maximum".into(), serde_json::json!(max));
}

#[cfg(feature = "schema")]
fn exposure_bounds(schema: &mut schemars::Schema) {
    number_bounds(schema, EXPOSURE_MIN, EXPOSURE_MAX);
}

#[cfg(feature = "schema")]
fn fade_bounds(schema: &mut schemars::Schema) {
    number_bounds(schema, 0.0, FADE_MAX);
}

#[cfg(feature = "schema")]
fn cooldown_bounds(schema: &mut schemars::Schema) {
    number_bounds(schema, 0.0, COOLDOWN_MAX);
}

#[cfg(feature = "schema")]
fn world_scale_bounds(schema: &mut schemars::Schema) {
    number_bounds(schema, WORLD_SCALE_MIN, WORLD_SCALE_MAX);
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub(super) enum HudElement {
    All,
    Radar,
    Crosshair,
}

#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub(super) struct VisualInput {
    /// Player model RGB render tint `[R, G, B]` (`0..=255`); `false`/`null` clears inherited defaults.
    pub(super) color: Leaf<OptionalOverride<[u8; 3]>>,
    /// Render player models semi-transparently.
    pub(super) translucent: Leaf<bool>,
    /// Player field of view (`1..=179`); `false`/`null` clears inherited defaults.
    #[cfg_attr(feature = "schema", schemars(transform = super::schema::fov))]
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
