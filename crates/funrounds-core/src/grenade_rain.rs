// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::GrenadeSet;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum GrenadeRainAttribution {
    #[default]
    World,
    #[serde(rename = "self")]
    Target,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GrenadeRainSettings {
    pub grenades: GrenadeSet,
    pub interval_seconds: f32,
    pub targets: u8,
    pub fall_speed: f32,
    pub attribution: GrenadeRainAttribution,
    pub force_self_damage: bool,
}

impl Default for GrenadeRainSettings {
    fn default() -> Self {
        Self {
            grenades: GrenadeSet::MOLOTOV,
            interval_seconds: 5.0,
            targets: 1,
            fall_speed: 100.0,
            attribution: GrenadeRainAttribution::World,
            force_self_damage: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(crate) struct GrenadeRainInput {
    /// Select grenade types to draw uniformly per target (default: molotov).
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    grenades: Option<GrenadeSet>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    interval_seconds: Option<f32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    targets: Option<u8>,
    /// Downward launch speed in units/second (default 100).
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null, range(min = 1)))]
    fall_speed: Option<f32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    attribution: Option<GrenadeRainAttribution>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    force_self_damage: Option<bool>,
}

impl GrenadeRainInput {
    pub(crate) fn resolve(self, base: Option<GrenadeRainSettings>) -> Result<GrenadeRainSettings, String> {
        let base = base.unwrap_or_default();
        let settings = GrenadeRainSettings {
            grenades: self.grenades.unwrap_or(base.grenades),
            interval_seconds: self.interval_seconds.unwrap_or(base.interval_seconds),
            targets: self.targets.unwrap_or(base.targets),
            fall_speed: self.fall_speed.unwrap_or(base.fall_speed),
            attribution: self.attribution.unwrap_or(base.attribution),
            force_self_damage: self.force_self_damage.unwrap_or(base.force_self_damage),
        };
        settings.validate().map_err(str::to_owned)?;
        Ok(settings)
    }
}

impl GrenadeRainSettings {
    pub(crate) fn validate(self) -> Result<(), &'static str> {
        if !self.interval_seconds.is_finite() || self.interval_seconds < 1.0 {
            return Err("grenade_rain.interval_seconds must be at least one finite second");
        }
        if !self.fall_speed.is_finite() || self.fall_speed < 1.0 {
            return Err("grenade_rain.fall_speed must be at least one finite unit per second");
        }
        if !(1..=64).contains(&self.targets) {
            return Err("grenade_rain.targets must be in 1..=64");
        }
        Ok(())
    }

    pub const fn fire_grenades(self) -> GrenadeSet {
        self.grenades.intersection(GrenadeSet::FIRE)
    }

    pub fn forces_own_inferno_damage(self) -> bool {
        self.attribution == GrenadeRainAttribution::Target && self.force_self_damage && !self.fire_grenades().is_empty()
    }
}
