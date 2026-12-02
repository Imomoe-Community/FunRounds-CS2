// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AfterburnSettings {
    pub duration_seconds: f32,
    pub damage_fraction: f32,
    pub minimum_damage: f32,
}

impl Default for AfterburnSettings {
    fn default() -> Self {
        Self {
            duration_seconds: 15.0,
            damage_fraction: 0.01,
            minimum_damage: 1.0,
        }
    }
}

impl AfterburnSettings {
    pub(crate) fn validate(self) -> Result<(), String> {
        if !self.duration_seconds.is_finite() || self.duration_seconds <= 0.0 {
            return Err("afterburn duration_seconds must be finite and positive".into());
        }
        if !self.damage_fraction.is_finite() || self.damage_fraction < 0.0 {
            return Err("afterburn damage_fraction must be finite and non-negative".into());
        }
        if !self.minimum_damage.is_finite() || self.minimum_damage < 0.0 {
            return Err("afterburn minimum_damage must be finite and non-negative".into());
        }
        Ok(())
    }

    /// Only the captured, plugin-owned entityflame uses this rule; inferno ticks stay native.
    pub fn tick_damage(self, current_health: i32) -> f32 {
        if current_health <= 0 {
            return 0.0;
        }
        (f64::from(current_health) * f64::from(self.damage_fraction))
            .max(f64::from(self.minimum_damage))
            .min(f64::from(f32::MAX)) as f32
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub(crate) struct AfterburnInput {
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    duration_seconds: Option<f32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    damage_fraction: Option<f32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    minimum_damage: Option<f32>,
}

impl AfterburnInput {
    pub(crate) fn resolve(self, base: AfterburnSettings) -> Result<AfterburnSettings, String> {
        let settings = AfterburnSettings {
            duration_seconds: self.duration_seconds.unwrap_or(base.duration_seconds),
            damage_fraction: self.damage_fraction.unwrap_or(base.damage_fraction),
            minimum_damage: self.minimum_damage.unwrap_or(base.minimum_damage),
        };
        settings.validate()?;
        Ok(settings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Capabilities, Config};

    const MINIMAL: &str = include_str!("../../../tests/fixtures/configs/minimal.jsonc");

    #[test]
    fn afterburn_is_opt_in_merges_fields_and_can_clear_an_inherited_profile() {
        assert_eq!(Config::parse(MINIMAL).unwrap().modes[0].afterburn, None);
        let source = r#"{
    "defaults": {
        "abilities": {
            "afterburn": {
                "duration_seconds": 8.0,
                "damage_fraction": 0.02
            }
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "afterburn": {
                    "minimum_damage": 2.0
                }
            }
        },
        {
            "id": "no-burn",
            "enabled": true,
            "name": "No burn",
            "description": "Clear inherited burn",
            "abilities": {
                "afterburn": false
            }
        }
    ]
}"#;
        let config = Config::parse(source).unwrap();
        let settings = config.modes[0].afterburn.unwrap();
        assert_eq!(
            settings,
            AfterburnSettings {
                duration_seconds: 8.0,
                damage_fraction: 0.02,
                minimum_damage: 2.0
            }
        );
        assert_eq!(config.modes[1].afterburn, None);
        let defaulted = Config::parse(
            r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "afterburn": {}
            }
        }
    ]
}"#,
        )
        .unwrap();
        assert_eq!(defaulted.modes[0].afterburn, Some(AfterburnSettings::default()));
    }

    #[test]
    fn invalid_burn_profiles_are_rejected_instead_of_entering_the_pool() {
        use crate::config::tests::setting;
        use serde_json::json;
        for patch in [
            json!({"duration_seconds":0.0}),
            json!({"duration_seconds":-1.0}),
            json!({"duration_seconds":"nonfinite"}),
            json!({"damage_fraction":-0.01}),
            json!({"damage_fraction":"nonfinite"}),
            json!({"minimum_damage":-1.0}),
            json!({"minimum_damage":"nonfinite"}),
            json!({"unknown_setting":1.0}),
        ] {
            assert!(
                Config::parse(&setting(MINIMAL, "/modes/0/abilities/afterburn", patch.clone())).is_err(),
                "{patch}"
            );
        }
        assert!(
            Config::parse(
                r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "afterburn": true
            }
        }
    ]
}"#
            )
            .is_err()
        );
    }

    #[test]
    fn only_modes_requesting_afterburn_need_the_new_capability() {
        let config = Config::parse(
            r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "afterburn": {}
            }
        }
    ]
}"#,
        )
        .unwrap();
        let mode = &config.modes[0];
        assert!(Capabilities::default().missing_for(mode).contains(&"afterburn"));
        assert!(
            !Capabilities {
                afterburn: true,
                ..Capabilities::default()
            }
            .missing_for(mode)
            .contains(&"afterburn")
        );
        let old = Config::parse(MINIMAL).unwrap();
        assert!(!Capabilities::default().missing_for(&old.modes[0]).contains(&"afterburn"));
    }

    #[test]
    fn added_flame_uses_current_health_with_the_legacy_floor_without_integer_rounding() {
        let settings = AfterburnSettings::default();
        assert_eq!(settings.tick_damage(500), 5.0);
        assert_eq!(settings.tick_damage(125), 1.25);
        assert_eq!(settings.tick_damage(25), 1.0);
        assert_eq!(settings.tick_damage(0), 0.0);
        assert_eq!(settings.tick_damage(-1), 0.0);
    }

    #[test]
    fn configured_fraction_and_floor_are_independent_and_engine_damage_stays_finite() {
        let settings = AfterburnSettings {
            damage_fraction: 0.02,
            minimum_damage: 3.0,
            ..AfterburnSettings::default()
        };
        assert_eq!(settings.tick_damage(100), 3.0);
        assert_eq!(settings.tick_damage(500), 10.0);
        let large = AfterburnSettings {
            damage_fraction: f32::MAX,
            ..settings
        };
        assert!(large.validate().is_ok());
        assert_eq!(large.tick_damage(i32::MAX), f32::MAX);
    }
}
