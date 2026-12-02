// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::input::*;

#[derive(Clone, Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub(super) struct BombInput {
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    pub(super) kind: Option<BombKind>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    pub(super) plant_time: Option<PlantTime>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    pub(super) explode_time: Option<f32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    pub(super) defuse_kit_time: Option<f32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    pub(super) defuse_time: Option<f32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    pub(super) bounce: Option<bool>,
    pub(super) carrier_chicken: Leaf<OptionalOverride<CarrierChickenSettings>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(transform = super::schema::respawn_timing))]
pub(super) struct RespawnInput {
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    pub(super) team: Option<TeamFilter>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    pub(super) delay_seconds: Option<f32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    pub(super) wave_seconds: Option<f32>,
}

impl RespawnInput {
    pub(super) fn timing(&self) -> Result<Option<RespawnTiming>, String> {
        match (self.delay_seconds, self.wave_seconds) {
            (Some(_), Some(_)) => Err("respawn: choose delay_seconds or wave_seconds, not both".into()),
            (Some(seconds), None) => Ok(Some(RespawnTiming::Delay(seconds))),
            (None, Some(seconds)) => Ok(Some(RespawnTiming::Wave(seconds))),
            (None, None) => Ok(None),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub(super) struct RulesInput {
    /// Round win condition (`native` or `team_deathmatch`).
    pub(super) win_condition: Leaf<WinCondition>,
    /// Special bomb mode (`native`, `chicken`, or `carry`); changing `kind` resets inherited timers and `bounce`.
    pub(super) bomb: Leaf<OptionalOverride<BombInput>>,
    /// Block native C4 planting while still allowing holding, buying, and suicide detonation.
    pub(super) block_c4_plant: Leaf<bool>,
    /// Number of standard C4s granted to alive Ts at round start (`0..=255`; `false`/`null` clears).
    pub(super) c4_count: Leaf<OptionalOverride<u8>>,
    /// Round-start respawn policy (`disabled`, `dead`, or `all`).
    pub(super) round_respawn: Leaf<RoundRespawn>,
    /// Post-death respawn team and timing (`delay_seconds` or `wave_seconds`); explicit clear suppresses Boss fallback.
    pub(super) respawn: Leaf<OptionalOverride<RespawnInput>>,
    /// Override `mp_teammates_are_enemies` (`null` leaves host value unchanged).
    pub(super) teammates_as_enemies: Leaf<Option<bool>>,
    /// Teams spawned at random deathmatch spawn points (`null` leaves host value unchanged).
    pub(super) random_spawn: Leaf<Option<TeamFilter>>,
    /// Maintain ordinary chicken population in this mode (default `true`; requires global `chicken` config).
    pub(super) ordinary_chickens: Leaf<bool>,
}
