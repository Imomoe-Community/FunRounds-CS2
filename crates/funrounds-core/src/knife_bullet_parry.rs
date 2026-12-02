// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use serde::{Deserialize, Deserializer, de};

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct KnifeBulletParry {
    /// Duration of the frontal guard after a primary knife swing, in seconds.
    #[cfg_attr(feature = "schema", schemars(range(min = 0.05, max = 0.30)))]
    pub window_seconds: f32,
    /// Horizontal angle on either side of the defender's facing.
    #[cfg_attr(feature = "schema", schemars(range(min = 1.0, max = 90.0)))]
    pub half_angle_degrees: f32,
    /// Optional return damage. Omit or set to false to block without returning damage.
    #[serde(default, deserialize_with = "choice")]
    #[cfg_attr(feature = "schema", schemars(with = "Choice<Deflect>"))]
    pub deflect: Option<Deflect>,
    /// Optional penalty. Omit or set to false to disable it.
    #[serde(default, deserialize_with = "choice")]
    #[cfg_attr(feature = "schema", schemars(with = "Choice<ParryFumble>"))]
    pub fumble: Option<ParryFumble>,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Deflect {
    /// Initial part of the guard in which a shot can be returned, in seconds. Must not exceed the guard duration.
    #[cfg_attr(feature = "schema", schemars(range(max = 0.30), transform = positive))]
    pub precision_seconds: f32,
    /// Chance to return a shot inside the precision window, as a whole percent.
    #[cfg_attr(feature = "schema", schemars(range(min = 1, max = 100)))]
    pub chance_percent: u8,
    /// Fraction of the blocked damage to return before the shooter's armor.
    #[cfg_attr(feature = "schema", schemars(range(max = 1.0), transform = positive))]
    pub damage_scale: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ParryFumble {
    /// Let the shot through and drop the equipped knife on a failed guard.
    Disarm {
        /// Chance of failing the guard against an eligible shot, as a whole percent.
        #[cfg_attr(feature = "schema", schemars(range(min = 1, max = 100)))]
        chance_percent: u8,
    },
    /// Delay the next guard after a window expires without blocking damage.
    EmptySwingRecovery {
        /// Time after an empty window expires during which swings cannot open a guard.
        #[cfg_attr(feature = "schema", schemars(range(min = 0.05, max = 0.50)))]
        recovery_seconds: f32,
    },
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Choice<T> {
    Toggle(bool),
    Settings(T),
}

fn choice<'de, D: Deserializer<'de>, T: Deserialize<'de>>(deserializer: D) -> Result<Option<T>, D::Error> {
    match Choice::deserialize(deserializer)? {
        Choice::Toggle(false) => Ok(None),
        Choice::Toggle(true) => Err(de::Error::custom("expected false or a settings object")),
        Choice::Settings(settings) => Ok(Some(settings)),
    }
}

#[cfg(feature = "schema")]
impl<T: schemars::JsonSchema> schemars::JsonSchema for Choice<T> {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        format!("{}OrFalse", T::schema_name()).into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({"anyOf": [generator.subschema_for::<T>(), {"const": false}]})
    }
}

#[cfg(feature = "schema")]
fn positive(schema: &mut schemars::Schema) {
    schema.insert("exclusiveMinimum".into(), 0.into());
}

impl KnifeBulletParry {
    pub(super) fn validate(self) -> Result<Self, String> {
        if !(0.05..=0.30).contains(&self.window_seconds) || !(1.0..=90.0).contains(&self.half_angle_degrees) {
            return Err("window_seconds must be in [0.05, 0.30] and half_angle_degrees in [1, 90]".into());
        }
        if let Some(deflect) = self.deflect {
            if !(deflect.precision_seconds > 0.0 && deflect.precision_seconds <= self.window_seconds) {
                return Err("deflect.precision_seconds must be positive and at most window_seconds".into());
            }
            if !(1..=100).contains(&deflect.chance_percent) {
                return Err("deflect.chance_percent must be in [1, 100]".into());
            }
            if !(deflect.damage_scale > 0.0 && deflect.damage_scale <= 1.0) {
                return Err("deflect.damage_scale must be in (0, 1]".into());
            }
        }
        match self.fumble {
            Some(ParryFumble::Disarm { chance_percent }) if !(1..=100).contains(&chance_percent) => {
                return Err("fumble.chance_percent must be in [1, 100]".into());
            }
            Some(ParryFumble::EmptySwingRecovery { recovery_seconds }) if !(0.05..=0.50).contains(&recovery_seconds) => {
                return Err("fumble.recovery_seconds must be in [0.05, 0.50]".into());
            }
            _ => {}
        }
        Ok(self)
    }

    /// Source bearing is the direction *toward* the source of the native hit.
    pub fn covers(self, now: f32, swing: f32, view_yaw: f32, source_bearing: f32) -> bool {
        now >= swing
            && now < swing + self.window_seconds
            && ((source_bearing - view_yaw + 180.0).rem_euclid(360.0) - 180.0).abs() <= self.half_angle_degrees
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Config;

    #[test]
    fn covers_only_the_live_front_sector_including_yaw_wraparound() {
        let parry = KnifeBulletParry {
            window_seconds: 0.18,
            half_angle_degrees: 55.0,
            deflect: None,
            fumble: None,
        };
        assert!(parry.covers(2.0, 2.0, 170.0, -175.0));
        assert!(parry.covers(2.1, 2.0, 0.0, 55.0));
        assert!(!parry.covers(2.1, 2.0, 0.0, 56.0));
        assert!(!parry.covers(2.1, 2.0, 0.0, -180.0));
        assert!(!parry.covers(2.0 + parry.window_seconds, 2.0, 0.0, 0.0));
        assert!(!parry.covers(1.99, 2.0, 0.0, 0.0));
        assert!(!parry.covers(2.1, 2.0, 0.0, f32::NAN));
    }

    #[test]
    fn opt_in_inherits_only_within_the_gameplay_modes_and_can_be_disabled() {
        use crate::config::tests::setting;
        use serde_json::json;
        let modes = r#"{"modes":[{"id":"first","enabled":true,"name":"First","description":"First","loadout":{"weapons":["ak47"]}}]}"#;
        let path = "/defaults/abilities/knife_bullet_parry";
        let override_path = "/modes/0/abilities/knife_bullet_parry";
        let recipe = json!({"window_seconds":0.18,"half_angle_degrees":55.0});
        let full = json!({
            "window_seconds":0.18,"half_angle_degrees":55.0,
            "deflect":{"precision_seconds":0.18,"chance_percent":100,"damage_scale":1.0},
            "fumble":{"kind":"disarm","chance_percent":1}
        });
        assert!(Config::parse(modes).unwrap().modes[0].knife_bullet_parry.is_none());
        let on = setting(modes, path, full.clone());
        let config = Config::parse(&on).unwrap();
        let parry = config.modes[0].knife_bullet_parry.unwrap();
        assert_eq!(parry.deflect.unwrap().precision_seconds, parry.window_seconds);
        assert_eq!(parry.fumble, Some(ParryFumble::Disarm { chance_percent: 1 }));
        let missing = crate::Capabilities::default().missing_for(&config.modes[0]);
        assert!(missing.contains(&"knife_bullet_parry.deflect") && missing.contains(&"knife_bullet_parry.fumble.disarm"));
        let replaced = Config::parse(&setting(&on, override_path, recipe.clone())).unwrap();
        let parry = replaced.modes[0].knife_bullet_parry.unwrap();
        assert_eq!((parry.deflect, parry.fumble), (None, None));
        for off in [json!(false), json!(null)] {
            assert!(
                Config::parse(&setting(&on, override_path, off)).unwrap().modes[0]
                    .knife_bullet_parry
                    .is_none()
            );
        }
        for recipe in [
            json!({"window_seconds":0.0,"half_angle_degrees":55}),
            json!({"window_seconds":0.31,"half_angle_degrees":55}),
            json!({"window_seconds":"inf","half_angle_degrees":55}),
            json!({"window_seconds":0.18,"half_angle_degrees":91}),
        ] {
            assert!(Config::parse(&setting(modes, path, recipe)).is_err());
        }
        for (key, options) in [
            (
                "deflect",
                vec![
                    json!(true),
                    json!(null),
                    json!({"precision_seconds":0.19,"chance_percent":10,"damage_scale":0.5}),
                    json!({"precision_seconds":0.0,"chance_percent":10,"damage_scale":0.5}),
                    json!({"precision_seconds":0.1,"chance_percent":1.5,"damage_scale":0.5}),
                    json!({"precision_seconds":0.1,"chance_percent":101,"damage_scale":0.5}),
                    json!({"precision_seconds":0.1,"chance_percent":10,"damage_scale":0.0}),
                    json!({"precision_seconds":0.1,"chance_percent":10}),
                ],
            ),
            (
                "fumble",
                vec![
                    json!(true),
                    json!(null),
                    json!({"kind":"disarm","chance_percent":0}),
                    json!({"kind":"disarm","chance_percent":1,"recovery_seconds":0.1}),
                    json!({"kind":"empty_swing_recovery","recovery_seconds":0.51}),
                    json!({"kind":"empty_swing_recovery","recovery_seconds":0.01}),
                ],
            ),
        ] {
            for value in options {
                let mut invalid = full.clone();
                invalid[key] = value;
                assert!(Config::parse(&setting(modes, path, invalid.clone())).is_err(), "{invalid}");
            }
        }
        let mut recovery = full;
        recovery["deflect"] = json!(false);
        recovery["fumble"] = json!({"kind":"empty_swing_recovery","recovery_seconds":0.50});
        let recovery = Config::parse(&setting(modes, path, recovery)).unwrap();
        let missing = crate::Capabilities::default().missing_for(&recovery.modes[0]);
        assert!(!missing.contains(&"knife_bullet_parry.deflect") && !missing.contains(&"knife_bullet_parry.fumble.disarm"));
        let warmup = Config::parse(&setting(modes, "/warmup/abilities/knife_bullet_parry", recipe))
            .unwrap()
            .warmup
            .unwrap();
        assert!(warmup.mode.knife_bullet_parry.is_some());
    }
}
