// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::input::*;

#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub(super) struct EconomyInput {
    /// Allow Ts to buy C4 via `fr_c4` / `!c4`.
    pub(super) c4_buy: Leaf<bool>,
    /// Buy time limit in seconds (nonnegative; `null` leaves host value unchanged).
    pub(super) buy_time: Leaf<Option<f32>>,
    /// Maximum cash limit `mp_maxmoney` (unsigned integer; `null` leaves host value unchanged).
    pub(super) buy_limit: Leaf<Option<u32>>,
    /// Minimum cash granted to playing teams at round preparation; `false`/`null` clears.
    pub(super) round_money_floor: Leaf<OptionalOverride<u32>>,
    /// Periodic passive cash grant `{ interval, amount }` for alive players; whole object replaces.
    pub(super) money_income: Leaf<OptionalOverride<MoneyIncome>>,
    /// Teams allowed to use standard buy menu (`none` disables buying; `false`/`null` clears override).
    pub(super) buy_access: Leaf<OptionalOverride<TeamFilter>>,
    /// Teams allowed to buy anywhere on the map (`none` disables; `false`/`null` clears override).
    pub(super) buy_anywhere: Leaf<OptionalOverride<TeamFilter>>,
}
