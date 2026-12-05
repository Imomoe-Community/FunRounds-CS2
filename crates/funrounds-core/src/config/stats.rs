// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::input::*;

#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub(super) struct StatsInput {
    /// Spawn health: fixed integer or `{ min, max }` range in `1..=16777216`.
    #[cfg_attr(feature = "schema", schemars(transform = super::schema::health))]
    pub(super) health: Leaf<AttributeValue<i32>>,
    /// Spawn armor: fixed integer or `{ min, max }` range in `0..=100000000`; shield modes store this as initial shield balance.
    #[cfg_attr(feature = "schema", schemars(transform = super::schema::armor))]
    pub(super) armor: Leaf<AttributeValue<i32>>,
    /// Spawn helmet (`true`, `false`, or `"random"`; when omitted, enabled whenever spawned armor > 0).
    pub(super) helmet: Leaf<HelmetValue>,
    /// Scale outgoing damage according to current health relative to spawn health.
    pub(super) health_damage: Leaf<bool>,
    /// Scale movement speed according to current health relative to spawn health.
    pub(super) health_speed: Leaf<bool>,
    /// Periodically decay health above spawn base health.
    pub(super) health_decay: Leaf<bool>,
    /// Curve parameters for `health_damage` and `health_speed` (patched per child; disable via the booleans).
    pub(super) health_curve: Leaf<HealthCurveInput>,
    /// Decay rate and floor for `health_decay` (patched per child; disable via `health_decay: false`).
    pub(super) health_decay_settings: Leaf<HealthDecayInput>,
    /// Maximum healing cap as a positive multiple of spawn base health (default `1.0`).
    pub(super) healing_cap_base_multiple: Leaf<f32>,
}
