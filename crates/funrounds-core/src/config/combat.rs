// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::input::*;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub(super) enum SelfDamageKind {
    MissPenalty,
    Native,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub(super) struct SelfDamageInput {
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    pub(super) kind: Option<SelfDamageKind>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    pub(super) amount: Option<f32>,
}

fn helmet_headshot_block_percent<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Leaf<u8>, D::Error> {
    let percent = u8::deserialize(deserializer)?;
    if percent > 100 {
        return Err(serde::de::Error::custom("expected a whole percent from 0 to 100"));
    }
    Ok(Leaf(Some(percent)))
}

#[derive(Clone, Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub(super) struct DamageInput {
    /// Global PvP multiplier. False or null resets to 1; negative effective damage heals.
    multiplier: Leaf<OptionalOverride<f32>>,
    /// Per-item multipliers; merge by ID, or use null to clear the map.
    weapons: Leaf<Option<WeaponDamage>>,
    /// Weighted random tiers. False or null clears the table.
    random: Leaf<OptionalOverride<RandomDamageSettings>>,
}

impl DamageInput {
    pub(super) fn resolve(self, defaults: &Self) -> Result<DamageSettings, String> {
        let multiplier = choose_optional(self.multiplier.0, defaults.multiplier.0.clone(), "damage.multiplier")?.unwrap_or(1.0);
        if !multiplier.is_finite() {
            return Err("damage.multiplier must be finite".into());
        }
        let mut weapons = defaults.weapons.0.clone().flatten().unwrap_or_default();
        match self.weapons.0 {
            Some(Some(overrides)) => weapons.0.extend(overrides.0),
            Some(None) => weapons.0.clear(),
            None => {}
        }
        weapons.validate()?;
        let random = choose_optional(self.random.0, defaults.random.0.clone(), "damage.random")?;
        if let Some(random) = &random {
            random.validate().map_err(|error| format!("damage.random: {error}"))?;
        }
        Ok(DamageSettings { multiplier, weapons, random })
    }
}

#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub(super) struct CombatInput {
    /// Global, weapon-specific and weighted random damage rules.
    pub(super) damage: DamageInput,
    /// Positive finite primary fire rate multiplier for regular full-auto firearms (1, false or null keeps native).
    #[cfg_attr(feature = "schema", schemars(transform = super::schema::positive))]
    pub(super) fire_rate: Leaf<OptionalOverride<f64>>,
    /// Headshot damage policy (`normal`, `only`, or `disabled`).
    pub(super) headshots: Leaf<Headshots>,
    /// Whole-percent chance to block a head hit while wearing a helmet. Zero disables it.
    #[serde(deserialize_with = "helmet_headshot_block_percent")]
    #[cfg_attr(feature = "schema", schemars(range(min = 0, max = 100)))]
    pub(super) helmet_headshot_block_percent: Leaf<u8>,
    /// Self-damage rule on fire (`miss_penalty` or `native` with `amount`); switching `kind` discards inherited `amount`.
    pub(super) self_damage: Leaf<OptionalOverride<SelfDamageInput>>,
    /// Zeus recharge time in seconds (nonnegative; requires `taser` in `loadout.weapons`).
    pub(super) taser_charge: Leaf<OptionalOverride<f32>>,
    /// Restore health (and armor when not using energy shield) on enemy hit.
    pub(super) lifesteal: Leaf<bool>,
    /// Fraction of incoming damage reflected back to the attacker (nonnegative); `false`/`null` clears.
    pub(super) reflect_damage: Leaf<OptionalOverride<f32>>,
    /// Turn armor into a regenerating energy shield that absorbs whole hits.
    pub(super) energy_shield: Leaf<bool>,
    /// Grant 0.5s invulnerability after spawning.
    pub(super) spawn_protection: Leaf<bool>,
    /// Grant 0.5s invulnerability after a kill.
    pub(super) kill_protection: Leaf<bool>,
    /// Defer incoming damage by 3 seconds before applying it.
    pub(super) delayed_damage: Leaf<bool>,
    /// Disable weapon scoping on sniper rifles and scoped firearms.
    pub(super) no_scope: Leaf<bool>,
    /// Prevent teammates' flashbangs from blinding allies (preserves existing enemy flashes, self-flashes, and FFA).
    pub(super) no_team_flash: Leaf<bool>,
    /// Native friendly-fire damage reduction ConVar scale (nonnegative; `null` leaves host value unchanged).
    pub(super) friendly_fire_scale: Leaf<Option<f32>>,
    /// Native `inferno_damage` ConVar override (nonnegative; `0` disables fire damage; `false`/`null` clears).
    pub(super) inferno_damage: Leaf<OptionalOverride<f32>>,
    /// Execute a player with a visual blast after this many unique teamkills in one life (positive integer).
    pub(super) teamkill_limit: Leaf<OptionalOverride<u32>>,
    /// Override `mp_shoot_dropped_grenades` (`null` leaves host value unchanged).
    pub(super) shoot_dropped_grenades: Leaf<Option<bool>>,
    /// Fall damage multiplier (nonnegative; `0` disables fall damage; `null` leaves host value unchanged).
    pub(super) fall_damage_scale: Leaf<Option<f32>>,
    /// Weapon spread and recoil controls.
    pub(super) recoil: RecoilInput,
}
#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub(super) struct RecoilInput {
    /// Remove weapon shooting spread (`null` leaves host value unchanged).
    pub(super) no_spread: Leaf<Option<bool>>,
    /// View-recoil kick scale (nonnegative; `false`/`null` clears).
    #[cfg_attr(feature = "schema", schemars(transform = super::schema::nonnegative_override))]
    pub(super) view_scale: Leaf<OptionalOverride<f32>>,
    /// Scale new live-fire recoil impulses (finite multiplier; negative reverses, 0 adds no impulse, 1 keeps native).
    /// False or null clears the default.
    pub(super) impulse_scale: Leaf<OptionalOverride<f32>>,
    /// View-punch decay rate (nonnegative); `false`/`null` clears inherited defaults.
    pub(super) view_punch_decay: Leaf<OptionalOverride<f32>>,
}
