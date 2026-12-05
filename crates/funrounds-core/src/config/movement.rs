// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::input::*;

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub(super) enum PeriodicSettingInput {
    Enabled(bool),
    Custom(PeriodicSettingFields),
}

#[derive(Clone, Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(transform = super::schema::periodic_setting))]
pub(super) struct PeriodicSettingFields {
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    pub(super) interval_seconds: Option<f32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    pub(super) values: Option<Vec<f32>>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    pub(super) min: Option<f32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    pub(super) max: Option<f32>,
}

impl PeriodicSettingInput {
    pub(super) fn resolve(self, name: &str) -> Result<Option<PeriodicSetting>, String> {
        match self {
            Self::Enabled(false) => Ok(None),
            Self::Enabled(true) => Ok(Some(PeriodicSetting {
                interval_seconds: 10.0,
                distribution: PeriodicDistribution::Legacy,
            })),
            Self::Custom(fields) => {
                let interval_seconds = fields.interval_seconds.ok_or_else(|| format!("{name}.interval_seconds is required"))?;
                let distribution = match (fields.values, fields.min, fields.max) {
                    (Some(values), None, None) => PeriodicDistribution::Tiers(values),
                    (None, Some(min), Some(max)) => PeriodicDistribution::Range { min, max },
                    (None, None, None) => return Err(format!("{name} requires either values or both min and max")),
                    _ => return Err(format!("{name} requires either values or both min and max, not both")),
                };
                let setting = PeriodicSetting {
                    interval_seconds,
                    distribution,
                };
                setting.validate().map_err(|error| format!("{name}: {error}"))?;
                Ok(Some(setting))
            }
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub(super) struct MovementInput {
    /// Gravity multiplier in `(0, 10]` (`1.0` is native gravity).
    #[cfg_attr(feature = "schema", schemars(transform = super::schema::movement_multiplier))]
    pub(super) gravity: Leaf<f32>,
    /// Movement speed multiplier in `(0, 10]` (`1.0` is native speed).
    #[cfg_attr(feature = "schema", schemars(transform = super::schema::movement_multiplier))]
    pub(super) speed: Leaf<f32>,
    /// Enable automatic bunnyhopping (`null` leaves host value unchanged).
    pub(super) bunnyhop: Leaf<Option<bool>>,
    /// Enable air-steering assist when airborne without directional keys held.
    pub(super) autostrafe: Leaf<bool>,
    /// Ground friction `sv_friction` override (nonnegative; `false`/`null` clears).
    pub(super) friction: Leaf<OptionalOverride<f32>>,
    /// Global game clock multiplier `host_timescale` (positive; `false`/`null` clears).
    pub(super) time_scale: Leaf<OptionalOverride<f32>>,
    /// Ground acceleration `sv_accelerate` override (nonnegative; `false`/`null` clears).
    pub(super) ground_acceleration: Leaf<OptionalOverride<f32>>,
    /// Reverse ground movement acceleration (positive; requires cleared or zero `ground_acceleration`).
    pub(super) ground_reverse: Leaf<OptionalOverride<f32>>,
    /// Treat standing on an alive player's head as world ground.
    pub(super) player_ground_as_world: Leaf<bool>,
    /// Firearm firing knockback: false disables, true follows fr_knock, and "forced" ignores the preference.
    pub(super) self_push: Leaf<SelfPush>,
    /// Periodic speed changes (`true` for built-in 10s cycle, custom object, or `false`/`null` to disable).
    pub(super) periodic_speed: Leaf<Option<PeriodicSettingInput>>,
    /// Periodic gravity changes (`true` for built-in 10s cycle, custom object, or `false`/`null` to disable).
    pub(super) periodic_gravity: Leaf<Option<PeriodicSettingInput>>,
    /// Hold Jump while airborne against a world wall to hang in place.
    pub(super) wall_hang: Leaf<bool>,
    /// Grappling hook settings (aim at world surface and hold E); `false`/`null` clears inherited defaults.
    pub(super) grapple: Leaf<OptionalOverride<GrappleInput>>,
    /// Override physics collision bounce `sv_bounce` (finite number; distinct from `rules.bomb.bounce`).
    pub(super) bounce: Leaf<OptionalOverride<f32>>,
    /// Automatically place a hidden map trampoline launch pad when a safe spot exists.
    pub(super) trampoline: Leaf<bool>,
}
