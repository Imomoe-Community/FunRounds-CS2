// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use serde::Deserialize;

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct HealthBand {
    pub below_percent: u32,
    pub damage: f32,
    pub speed: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HealthCurve {
    pub bands: Vec<HealthBand>,
    pub growth_step_percent: u32,
    pub high_damage: f32,
    pub high_speed: f32,
    pub damage_increment: f32,
    pub speed_increment: f32,
    pub damage_cap: f32,
    pub speed_cap: f32,
}

impl Default for HealthCurve {
    fn default() -> Self {
        Self {
            bands: vec![
                HealthBand {
                    below_percent: 10,
                    damage: 0.6925,
                    speed: 0.385,
                },
                HealthBand {
                    below_percent: 55,
                    damage: 0.86,
                    speed: 0.68,
                },
                HealthBand {
                    below_percent: 133,
                    damage: 1.0,
                    speed: 1.0,
                },
            ],
            growth_step_percent: 33,
            high_damage: 1.0,
            high_speed: 1.0,
            damage_increment: 0.02,
            speed_increment: 0.01,
            damage_cap: 6.0,
            speed_cap: 5.0,
        }
    }
}

impl HealthCurve {
    pub fn damage_scale(&self, attacker_health: Option<(i32, i32)>, self_damage: bool, fall: bool, self_exception: bool) -> Option<f32> {
        if fall {
            return Some(1.0);
        }
        if self_damage {
            return self_exception.then_some(1.0);
        }
        Some(attacker_health.map_or(1.0, |(health, base)| self.scaling(health, base).0))
    }

    pub fn validate(&self) -> Result<(), String> {
        let positive = |value: f32| value.is_finite() && value > 0.0;
        if self.bands.is_empty()
            || self
                .bands
                .iter()
                .any(|band| band.below_percent == 0 || !positive(band.damage) || !positive(band.speed))
            || self.bands.windows(2).any(|pair| pair[0].below_percent >= pair[1].below_percent)
            || self.growth_step_percent == 0
            || !positive(self.high_damage)
            || !positive(self.high_speed)
            || !positive(self.damage_cap)
            || !positive(self.speed_cap)
            || self.damage_cap < self.high_damage
            || self.speed_cap < self.high_speed
            || !self.damage_increment.is_finite()
            || self.damage_increment < 0.0
            || !self.speed_increment.is_finite()
            || self.speed_increment < 0.0
        {
            return Err("health_curve needs increasing positive percentage bands, positive finite multipliers/caps and growth step, and non-negative finite increments".into());
        }
        Ok(())
    }

    pub fn scaling(&self, health: i32, spawn_health: i32) -> (f32, f32) {
        assert!(spawn_health > 0, "spawn health must be validated before computing scaling");
        let numerator = i64::from(health.max(0)) * 100;
        let base = i64::from(spawn_health);
        for band in &self.bands {
            if numerator < base * i64::from(band.below_percent) {
                return (band.damage, band.speed);
            }
        }
        let start = i64::from(self.bands.last().expect("validated health curve has bands").below_percent);
        let step = i64::from(self.growth_step_percent);
        // Keep the legacy integer percentage buckets, including its initial high-health plateau.
        let growth = (numerator / (base * step) - start / step) as f32;
        (
            (self.high_damage + growth * self.damage_increment).min(self.damage_cap),
            (self.high_speed + growth * self.speed_increment).min(self.speed_cap),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HealthDecay {
    pub interval: f32,
    pub percent: u8,
    pub floor_percent: u16,
}

impl Default for HealthDecay {
    fn default() -> Self {
        Self {
            interval: 2.0,
            percent: 5,
            floor_percent: 100,
        }
    }
}

impl HealthDecay {
    pub fn validate(self) -> Result<(), String> {
        if !self.interval.is_finite() || self.interval <= 0.0 || self.percent > 100 || self.floor_percent == 0 {
            return Err("health_decay_settings needs a positive finite interval, percent between 0 and 100, and a positive floor_percent".into());
        }
        Ok(())
    }

    pub fn decay(self, health: i32, spawn_health: i32) -> i32 {
        let floor = (i64::from(spawn_health) * i64::from(self.floor_percent) + 99) / 100;
        if i64::from(health) <= floor {
            return health;
        }
        ((i64::from(health) * i64::from(100 - self.percent) + 99) / 100).max(floor) as i32
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub(crate) struct HealthCurveInput {
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    bands: Option<Vec<HealthBand>>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    growth_step_percent: Option<u32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    high_damage: Option<f32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    high_speed: Option<f32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    damage_increment: Option<f32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    speed_increment: Option<f32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    damage_cap: Option<f32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    speed_cap: Option<f32>,
}

impl HealthCurveInput {
    pub(crate) fn resolve(self, defaults: Option<&Self>) -> HealthCurve {
        let fallback = HealthCurve::default();
        HealthCurve {
            bands: self
                .bands
                .or_else(|| defaults.and_then(|input| input.bands.clone()))
                .unwrap_or(fallback.bands),
            growth_step_percent: self
                .growth_step_percent
                .or_else(|| defaults.and_then(|input| input.growth_step_percent))
                .unwrap_or(fallback.growth_step_percent),
            high_damage: self
                .high_damage
                .or_else(|| defaults.and_then(|input| input.high_damage))
                .unwrap_or(fallback.high_damage),
            high_speed: self
                .high_speed
                .or_else(|| defaults.and_then(|input| input.high_speed))
                .unwrap_or(fallback.high_speed),
            damage_increment: self
                .damage_increment
                .or_else(|| defaults.and_then(|input| input.damage_increment))
                .unwrap_or(fallback.damage_increment),
            speed_increment: self
                .speed_increment
                .or_else(|| defaults.and_then(|input| input.speed_increment))
                .unwrap_or(fallback.speed_increment),
            damage_cap: self
                .damage_cap
                .or_else(|| defaults.and_then(|input| input.damage_cap))
                .unwrap_or(fallback.damage_cap),
            speed_cap: self
                .speed_cap
                .or_else(|| defaults.and_then(|input| input.speed_cap))
                .unwrap_or(fallback.speed_cap),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub(crate) struct HealthDecayInput {
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    interval: Option<f32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    percent: Option<u8>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    floor_percent: Option<u16>,
}

impl HealthDecayInput {
    pub(crate) fn resolve(self, defaults: Option<Self>) -> HealthDecay {
        let fallback = HealthDecay::default();
        HealthDecay {
            interval: self
                .interval
                .or_else(|| defaults.and_then(|input| input.interval))
                .unwrap_or(fallback.interval),
            percent: self
                .percent
                .or_else(|| defaults.and_then(|input| input.percent))
                .unwrap_or(fallback.percent),
            floor_percent: self
                .floor_percent
                .or_else(|| defaults.and_then(|input| input.floor_percent))
                .unwrap_or(fallback.floor_percent),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::self_push_force;

    #[test]
    fn curve_parameters_inherit_individually_without_enabling_the_switches() {
        let config = crate::Config::parse(
            r#"{
    "defaults": {
        "stats": {
            "health_curve": {
                "bands": [
                    {
                        "below_percent": 50,
                        "damage": 0.5,
                        "speed": 0.75
                    },
                    {
                        "below_percent": 150,
                        "damage": 1.2,
                        "speed": 1.1
                    }
                ],
                "growth_step_percent": 25,
                "high_damage": 2.0,
                "high_speed": 1.5,
                "damage_increment": 0.5,
                "speed_increment": 0.25,
                "damage_cap": 3.0,
                "speed_cap": 2.0
            },
            "health_decay_settings": {
                "interval": 0.5,
                "percent": 10,
                "floor_percent": 50
            }
        }
    },
    "modes": [
        {
            "id": "custom",
            "enabled": true,
            "name": "Custom",
            "description": "Configurable life curve",
            "stats": {
                "health_curve": {
                    "damage_cap": 4.0
                },
                "health_decay_settings": {
                    "percent": 25
                }
            }
        }
    ]
}"#,
        )
        .unwrap();
        let mode = &config.modes[0];
        assert!(!mode.health_damage && !mode.health_speed && !mode.health_decay);
        for (health, expected) in [
            (99, (0.5, 0.75)),
            (100, (1.2, 1.1)),
            (300, (2.0, 1.5)),
            (350, (2.5, 1.75)),
            (500, (4.0, 2.0)),
        ] {
            assert_eq!(mode.health_curve.scaling(health, 200), expected);
        }
        assert_eq!(mode.health_decay_settings.interval, 0.5);
        for (health, expected) in [(400, 300), (101, 100), (99, 99), (0, 0)] {
            assert_eq!(mode.health_decay_settings.decay(health, 200), expected);
        }
        assert_eq!(mode.health_curve.damage_scale(Some((350, 200)), false, false, false), Some(2.5));
        assert_eq!(mode.health_curve.damage_scale(Some((350, 200)), false, true, false), Some(1.0));
        assert_eq!(mode.health_curve.damage_scale(Some((350, 200)), true, false, false), None);
        assert_eq!(mode.health_curve.damage_scale(Some((350, 200)), true, false, true), Some(1.0));
        assert_eq!(mode.health_curve.damage_scale(None, false, false, false), Some(1.0));
    }

    #[test]
    fn invalid_health_curve_inputs_are_rejected_before_engine_use() {
        use crate::config::tests::setting;
        use serde_json::json;
        for field in [
            json!({"health_curve": {"bands": []}}),
            json!({"health_curve": {"bands": [{"below_percent": 10, "damage": 1.0, "speed": 1.0}, {"below_percent": 10, "damage": 1.0, "speed": 1.0}]}}),
            json!({"health_curve": {"growth_step_percent": 0}}),
            json!({"health_curve": {"damage_increment": "nan"}}),
            json!({"health_curve": {"speed_increment": -0.1}}),
            json!({"health_curve": {"speed_cap": 0.0}}),
            json!({"health_curve": {"high_damage": 7.0}}),
            json!({"health_curve": {"misspelled": 1}}),
            json!({"health_decay_settings": {"interval": 0.0}}),
            json!({"health_decay_settings": {"percent": 101}}),
            json!({"health_decay_settings": {"floor_percent": 0}}),
            json!({"health_decay_settings": {"floor_percent": -1}}),
        ] {
            let base = include_str!("../../../tests/fixtures/configs/minimal.jsonc");
            let text = setting(base, "/modes/0/stats", field.clone());
            assert!(crate::Config::parse(&text).is_err(), "{field}");
        }
    }

    #[test]
    fn classic_text_preserves_five_green_lines_and_console_labels() {
        let config = crate::Config::parse(
            r#"{
    "modes": [
        {
            "id": "arena",
            "enabled": true,
            "name": "Arena",
            "description": "Custom round"
        }
    ]
}"#,
        )
        .unwrap();
        let mode = &config.modes[0];
        let bundle = crate::TextBundle::embedded("zh-CN").unwrap();
        assert_eq!(
            mode.localized_chat(&bundle, "zh-CN").unwrap(),
            [
                " \u{4}----------------------------------------",
                " \u{4}Arena",
                " \u{4}回合编号 : arena",
                " \u{4}Custom round",
                " \u{4}----------------------------------------",
            ]
        );
        assert_eq!(mode.localized_console(&bundle, "zh-CN").unwrap(), "回合名称 : Arena\n回合编号 : arena");
    }

    #[test]
    fn health_curve_damage_excludes_self_fall_world_and_low_health_finish_from_scaling() {
        let curve = HealthCurve::default();
        assert_eq!(curve.damage_scale(Some((165, 100)), false, false, false), Some(1.02));
        assert_eq!(curve.damage_scale(Some((9, 100)), false, false, false), Some(0.6925));
        assert_eq!(curve.damage_scale(Some((165, 100)), false, true, false), Some(1.0));
        // Native out-of-world damage can attribute DMG_FALL to the victim itself.
        assert_eq!(curve.damage_scale(Some((165, 100)), true, true, false), Some(1.0));
        assert_eq!(curve.damage_scale(None, false, false, false), Some(1.0));
        assert_eq!(curve.damage_scale(Some((165, 100)), true, false, false), None);
        assert_eq!(curve.damage_scale(Some((165, 100)), true, false, true), Some(1.0));
        // Apply the special-headshot multiplier once, after the common decision allows damage.
        assert_eq!(
            curve.damage_scale(Some((165, 100)), false, false, false).map(|scale| scale * 1.5),
            Some(1.53)
        );
    }

    #[test]
    fn health_scaling_uses_exact_percentage_boundaries_and_caps() {
        for (health, expected) in [
            (0, (0.6925, 0.385)),
            (9, (0.6925, 0.385)),
            (10, (0.86, 0.68)),
            (54, (0.86, 0.68)),
            (55, (1.0, 1.0)),
            (132, (1.0, 1.0)),
            (133, (1.0, 1.0)),
            (164, (1.0, 1.0)),
            (165, (1.02, 1.01)),
            (8382, (6.0, 3.5)),
            (13332, (6.0, 5.0)),
            (i32::MAX, (6.0, 5.0)),
        ] {
            assert_eq!(HealthCurve::default().scaling(health, 100), expected, "health={health}");
        }
        // Use the mode's spawn health, including non-100 values.
        assert_eq!(HealthCurve::default().scaling(19, 200), (0.6925, 0.385));
        assert_eq!(HealthCurve::default().scaling(20, 200), (0.86, 0.68));
        assert_eq!(HealthCurve::default().scaling(110, 200), (1.0, 1.0));
        assert_eq!(HealthCurve::default().scaling(330, 200), (1.02, 1.01));
    }

    #[test]
    fn decay_rounds_up_without_reviving_or_overflowing() {
        for (health, expected) in [(0, 0), (99, 99), (100, 100), (101, 100), (102, 100), (105, 100), (106, 101), (200, 190)] {
            assert_eq!(HealthDecay::default().decay(health, 100), expected);
        }
        assert_eq!(HealthDecay::default().decay(201, 200), 200);
        assert_eq!(HealthDecay::default().decay(i32::MAX, 100), 2_040_109_465);
    }

    #[test]
    fn self_push_uses_the_legacy_weapon_tiers_and_excludes_non_guns() {
        for weapon in ["weapon_nova", "weapon_mag7", "weapon_sawedoff", "weapon_xm1014", "weapon_ssg08"] {
            assert_eq!(self_push_force(weapon), Some(700.0));
        }
        for weapon in ["weapon_awp", "weapon_scar20", "weapon_g3sg1"] {
            assert_eq!(self_push_force(weapon), Some(1300.0));
        }
        for weapon in ["weapon_deagle", "weapon_revolver"] {
            assert_eq!(self_push_force(weapon), Some(450.0));
        }
        for weapon in ["weapon_ak47", "weapon_m4a1", "weapon_glock", "weapon_taser"] {
            assert_eq!(self_push_force(weapon), Some(135.0));
        }
        for weapon in ["weapon_knife", "weapon_c4", "weapon_hegrenade", "weapon_molotov", "weapon_unknown"] {
            assert_eq!(self_push_force(weapon), None);
        }
    }
}
