// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

#[cfg(feature = "legacy-v1-migrate")]
use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThirdPersonSettings {
    pub distance: f32,
    pub follow_eyes: bool,
    pub clip_camera_offset: bool,
    pub return_strength: f32,
}

impl Default for ThirdPersonSettings {
    fn default() -> Self {
        Self {
            distance: 64.0,
            follow_eyes: true,
            clip_camera_offset: true,
            return_strength: 1.0,
        }
    }
}

impl ThirdPersonSettings {
    pub(crate) fn validate(self) -> Result<(), String> {
        if !self.distance.is_finite() || !(15.0..=150.0).contains(&self.distance) {
            return Err("third_person distance must be finite and between 15 and 150".into());
        }
        if !self.return_strength.is_finite() || self.return_strength <= 0.0 {
            return Err("third_person return_strength must be finite and positive".into());
        }
        Ok(())
    }
}

#[cfg(feature = "legacy-v1-migrate")]
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ThirdPersonInput {
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    distance: Option<f32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    follow_eyes: Option<bool>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    clip_camera_offset: Option<bool>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    return_strength: Option<f32>,
}

#[cfg(feature = "legacy-v1-migrate")]
impl ThirdPersonInput {
    pub(crate) fn resolve(self, base: ThirdPersonSettings) -> ThirdPersonSettings {
        ThirdPersonSettings {
            distance: self.distance.unwrap_or(base.distance),
            follow_eyes: self.follow_eyes.unwrap_or(base.follow_eyes),
            clip_camera_offset: self.clip_camera_offset.unwrap_or(base.clip_camera_offset),
            return_strength: self.return_strength.unwrap_or(base.return_strength),
        }
    }
}

#[cfg(all(test, feature = "legacy-v1-migrate"))]
mod tests {
    use super::ThirdPersonSettings;
    use crate::Config;

    const MINIMAL: &str = include_str!("migrate/fixtures/v1-minimal.jsonc");

    #[test]
    fn third_person_is_opt_in_fieldwise_inherited_and_can_be_cleared() {
        let legacy = Config::parse(MINIMAL).unwrap();
        assert!(legacy.modes.iter().all(|mode| mode.third_person.is_none()));

        let source = r#"{
    "defaults": {
        "visual": {
            "third_person": {
                "distance": 72.0,
                "clip_camera_offset": false
            }
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "visual": {
                "third_person": {
                    "return_strength": 0.5
                }
            }
        },
        {
            "id": "clear-third-person",
            "enabled": true,
            "name": "Clear",
            "description": "Clear camera",
            "visual": {
                "third_person": false
            }
        }
    ]
}"#;
        let config = Config::parse(source).unwrap();
        assert_eq!(
            config.modes[0].third_person,
            Some(ThirdPersonSettings {
                distance: 72.0,
                follow_eyes: true,
                clip_camera_offset: false,
                return_strength: 0.5,
            })
        );
        assert_eq!(config.modes[1].third_person, None);

        let defaults = Config::parse(
            r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "visual": {
                "third_person": {}
            }
        }
    ]
}"#,
        )
        .unwrap();
        assert_eq!(defaults.modes[0].third_person, Some(ThirdPersonSettings::default()));
    }

    #[test]
    fn third_person_accepts_false_only_for_clear_and_rejects_invalid_parameters() {
        use crate::config::tests::setting;
        use serde_json::json;
        assert!(
            Config::parse(
                r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "visual": {
                "third_person": true
            }
        }
    ]
}"#
            )
            .is_err()
        );
        for patch in [
            json!({"distance":14.99}),
            json!({"distance":150.01}),
            json!({"distance":"nonfinite"}),
            json!({"return_strength":0.0}),
            json!({"return_strength":-1.0}),
            json!({"return_strength":"nonfinite"}),
            json!({"unknown_setting":true}),
        ] {
            assert!(
                Config::parse(&setting(MINIMAL, "/modes/0/visual/third_person", patch.clone())).is_err(),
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
            "visual": {
                "third_person": {
                    "distance": 15.0,
                    "return_strength": 0.0001
                }
            }
        }
    ]
}"#
            )
            .is_ok()
        );
        assert!(
            Config::parse(
                r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "visual": {
                "third_person": {
                    "distance": 150.0
                }
            }
        }
    ]
}"#
            )
            .is_ok()
        );
    }
}
