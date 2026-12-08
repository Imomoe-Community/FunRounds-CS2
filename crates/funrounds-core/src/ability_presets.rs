// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

#[cfg(feature = "legacy-v1-migrate")]
use crate::{AbilityGroup, Ammo, PlayerCapabilities};
use serde::Deserialize;
#[cfg(feature = "legacy-v1-migrate")]
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AbilityTone {
    #[default]
    Positive,
    Negative,
    Wild,
    Neutral,
}

#[cfg(feature = "legacy-v1-migrate")]
pub type AmmoSettings = Ammo;

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LowHpRampSettings {
    #[cfg_attr(feature = "schema", schemars(range(min = 1, max = 10)))]
    pub max_speed: f32,
    #[cfg_attr(feature = "schema", schemars(range(min = 1, max = 100)))]
    pub max_damage: f32,
}

impl LowHpRampSettings {
    pub fn factors(self, health: i64, max_health: i64) -> (f32, f32) {
        let missing = 1.0 - (health as f32 / max_health.max(1) as f32).clamp(0.0, 1.0);
        (1.0 + (self.max_speed - 1.0) * missing, 1.0 + (self.max_damage - 1.0) * missing)
    }
}

#[cfg(feature = "legacy-v1-migrate")]
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChainDamageSettings {
    pub fraction: f32,
    pub radius: f32,
}

#[cfg(feature = "legacy-v1-migrate")]
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviveOnceSettings {
    #[serde(default = "one")]
    pub chance: f32,
    #[serde(default)]
    pub at_death_spot: bool,
}

#[cfg(feature = "legacy-v1-migrate")]
fn one() -> f32 {
    1.0
}

#[cfg(feature = "legacy-v1-migrate")]
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelfPushSettings {
    #[serde(default = "one")]
    pub impulse_scale: f32,
}

#[cfg(feature = "legacy-v1-migrate")]
pub(crate) const MULTIPLIER_BOUNDS: [(f64, f64); 7] = [
    (0.001, 10.0),
    (0.001, 10.0),
    (-1.0e30, 1.0e30),
    (0.0, 100.0),
    (0.0, 100.0),
    (0.0, 100.0),
    (-100.0, 100.0),
];

#[cfg(feature = "legacy-v1-migrate")]
impl PlayerCapabilities {
    pub(crate) fn multipliers(self) -> [Option<f32>; 7] {
        [
            self.speed,
            self.gravity,
            self.damage_multiplier,
            self.damage_taken_multiplier,
            self.crouch_damage_taken_multiplier,
            self.fall_damage_multiplier,
            self.recoil_impulse_scale,
        ]
    }

    /// Layers are passed from lowest to highest priority. Clamp products only
    /// after all layers have contributed, so a later factor can offset an earlier one.
    pub fn compose(layers: impl IntoIterator<Item = Self>) -> Self {
        Self::compose_with_clamp(layers).0
    }

    pub(crate) fn compose_with_clamp(layers: impl IntoIterator<Item = Self>) -> (Self, bool) {
        let mut out = Self::default();
        let mut products: [Option<f64>; 7] = [None; 7];
        for layer in layers {
            for (product, factor) in products.iter_mut().zip(layer.multipliers()) {
                if let Some(factor) = factor {
                    *product = Some(product.unwrap_or(1.0) * f64::from(factor));
                }
            }
            macro_rules! last {
                ($($field:ident),+) => { $(out.$field = layer.$field.or(out.$field);)+ };
            }
            macro_rules! any {
                ($($field:ident),+) => { $(out.$field |= layer.$field;)+ };
            }
            last!(
                head_scale,
                body_scale,
                grapple,
                ghost,
                explosive_bullets,
                ammo,
                kill_heal_fraction,
                low_hp_ramp,
                hit_knockback,
                hit_steal_bullet_chance,
                chain_damage,
                revive_once,
                landing_bounce,
                self_push
            );
            any!(
                throwing_knives,
                bunnyhop,
                autostrafe,
                headshots_only,
                silent_footsteps,
                first_hit_invulnerable
            );
            if let Some(damage) = layer.fixed_outgoing_damage {
                out.fixed_outgoing_damage = Some(out.fixed_outgoing_damage.map_or(damage, |other| other.min(damage)));
            }
        }
        let mut saturated = false;
        let values = std::array::from_fn(|index| {
            let product = products[index];
            let (min, max) = MULTIPLIER_BOUNDS[index];
            saturated |= product.is_some_and(|value| value < min || value > max);
            clamp(product, min, max)
        });
        [
            out.speed,
            out.gravity,
            out.damage_multiplier,
            out.damage_taken_multiplier,
            out.crouch_damage_taken_multiplier,
            out.fall_damage_multiplier,
            out.recoil_impulse_scale,
        ] = values;
        (out, saturated)
    }

    pub(crate) fn validate_atoms(self) -> Result<(), String> {
        for (field, value, min, max) in [
            ("head_scale", self.head_scale, 0.05, 10.0),
            ("body_scale", self.body_scale, 0.05, 10.0),
            ("damage_taken_multiplier", self.damage_taken_multiplier, 0.0, 100.0),
            ("crouch_damage_taken_multiplier", self.crouch_damage_taken_multiplier, 0.0, 100.0),
            ("fall_damage_multiplier", self.fall_damage_multiplier, 0.0, 100.0),
            ("fixed_outgoing_damage", self.fixed_outgoing_damage, 0.0, 32768.0),
            ("kill_heal_fraction", self.kill_heal_fraction, 0.0, 1.0),
            ("hit_knockback", self.hit_knockback, 0.0, 4096.0),
            ("hit_steal_bullet_chance", self.hit_steal_bullet_chance, 0.0, 1.0),
            ("landing_bounce", self.landing_bounce, 0.0, 4096.0),
            ("recoil_impulse_scale", self.recoil_impulse_scale, -100.0, 100.0),
            ("low_hp_ramp.max_speed", self.low_hp_ramp.map(|v| v.max_speed), 1.0, 10.0),
            ("low_hp_ramp.max_damage", self.low_hp_ramp.map(|v| v.max_damage), 1.0, 100.0),
            ("chain_damage.fraction", self.chain_damage.map(|v| v.fraction), 0.0, 1.0),
            ("chain_damage.radius", self.chain_damage.map(|v| v.radius), 1.0, 2048.0),
            ("revive_once.chance", self.revive_once.map(|v| v.chance), 0.0, 1.0),
            ("self_push.impulse_scale", self.self_push.map(|v| v.impulse_scale), 0.0, 10.0),
        ] {
            if value.is_some_and(|value| !(min..=max).contains(&value)) {
                return Err(format!("{field} must be in {min}..={max}"));
            }
        }
        Ok(())
    }
}

#[cfg(feature = "legacy-v1-migrate")]
fn clamp(value: Option<f64>, min: f64, max: f64) -> Option<f32> {
    value.map(|value| value.clamp(min, max) as f32)
}

#[cfg(feature = "legacy-v1-migrate")]
#[derive(Clone, Debug, PartialEq)]
pub struct PresetPool(Vec<AbilityGroup>);

#[cfg(feature = "legacy-v1-migrate")]
impl PresetPool {
    pub(crate) fn resolve(ids: Vec<String>, presets: &BTreeMap<String, AbilityGroup>, min: usize) -> Result<Self, String> {
        let mut seen = BTreeSet::new();
        let mut entries = Vec::new();
        for reference in &ids {
            let id = preset_id(reference);
            if !seen.insert(id) {
                return Err(format!("duplicate ability preset {reference:?}"));
            }
            let preset = presets.get(id).ok_or_else(|| format!("unknown ability preset {reference:?}"))?;
            if preset.weight != 0 {
                entries.push(preset.clone());
            }
        }
        if entries.len() < min {
            return Err(format!("needs at least {min} distinct ability presets with positive weight"));
        }
        Ok(Self(entries))
    }

    pub fn iter(&self) -> impl Iterator<Item = &AbilityGroup> {
        self.0.iter()
    }
}

#[cfg(feature = "legacy-v1-migrate")]
pub(crate) fn preset_id(reference: &str) -> &str {
    reference.strip_prefix('@').unwrap_or(reference)
}

#[cfg(feature = "legacy-v1-migrate")]
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct VipInput {
    roles: Vec<String>,
    team_buff_pool: Vec<String>,
    #[serde(default = "yes")]
    buff_applies_to_vip: bool,
}

#[cfg(feature = "legacy-v1-migrate")]
#[derive(Clone, Debug, PartialEq)]
pub struct VipSettings {
    pub roles: PresetPool,
    pub team_buff_pool: PresetPool,
    pub buff_applies_to_vip: bool,
}

#[cfg(feature = "legacy-v1-migrate")]
impl VipInput {
    pub(crate) fn resolve(self, presets: &BTreeMap<String, AbilityGroup>) -> Result<VipSettings, String> {
        Ok(VipSettings {
            roles: PresetPool::resolve(self.roles, presets, 1).map_err(|error| format!("vip.roles: {error}"))?,
            team_buff_pool: PresetPool::resolve(self.team_buff_pool, presets, 1).map_err(|error| format!("vip.team_buff_pool: {error}"))?,
            buff_applies_to_vip: self.buff_applies_to_vip,
        })
    }
}

#[cfg(feature = "legacy-v1-migrate")]
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SkillPickInput {
    pool: Vec<String>,
    #[serde(default = "three")]
    offer_count: u8,
    #[serde(default = "choice_timeout")]
    timeout_seconds: f32,
    #[serde(default = "yes")]
    allow_skip_random: bool,
}

#[cfg(feature = "legacy-v1-migrate")]
#[derive(Clone, Debug, PartialEq)]
pub struct SkillPickSettings {
    pub pool: PresetPool,
    pub offer_count: u8,
    pub timeout_seconds: f32,
    pub allow_skip_random: bool,
}

#[cfg(feature = "legacy-v1-migrate")]
impl SkillPickInput {
    pub(crate) fn resolve(self, presets: &BTreeMap<String, AbilityGroup>) -> Result<SkillPickSettings, String> {
        if !(2..=4).contains(&self.offer_count) {
            return Err("skill_pick.offer_count must be between 2 and 4".into());
        }
        if !(0.1..=120.0).contains(&self.timeout_seconds) {
            return Err("skill_pick.timeout_seconds must be in 0.1..=120".into());
        }
        Ok(SkillPickSettings {
            pool: PresetPool::resolve(self.pool, presets, usize::from(self.offer_count)).map_err(|error| format!("skill_pick.pool: {error}"))?,
            offer_count: self.offer_count,
            timeout_seconds: self.timeout_seconds,
            allow_skip_random: self.allow_skip_random,
        })
    }
}
#[cfg(feature = "legacy-v1-migrate")]
fn three() -> u8 {
    3
}
#[cfg(feature = "legacy-v1-migrate")]
fn yes() -> bool {
    true
}
#[cfg(feature = "legacy-v1-migrate")]
pub fn choice_timeout() -> f32 {
    25.0
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct ChoiceCardSettings {
    pub layout_resource: String,
    #[serde(default = "default_capture_triggers")]
    pub capture_triggers: Vec<String>,
}

pub fn default_capture_triggers() -> Vec<String> {
    vec!["player_ping".into(), "autobuy".into(), "rebuy".into()]
}

impl Default for ChoiceCardSettings {
    fn default() -> Self {
        Self {
            layout_resource: "panorama/layout/custom_game/imomoe_ui/choice_card.vxml_c".into(),
            capture_triggers: default_capture_triggers(),
        }
    }
}

impl ChoiceCardSettings {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if !self.layout_resource.starts_with("panorama/layout/")
            || !self.layout_resource.ends_with(".vxml_c")
            || self
                .layout_resource
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == ".." || !part.bytes().all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c)))
        {
            return Err("layout_resource must be a compiled Panorama path under panorama/layout/".into());
        }
        let mut seen = std::collections::BTreeSet::new();
        for trigger in &self.capture_triggers {
            if trigger.is_empty() || trigger.len() > 32 || !trigger.bytes().all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c)) {
                return Err("capture_triggers entries must match [A-Za-z0-9_-]{1,32}".into());
            }
            let lower = trigger.to_ascii_lowercase();
            if matches!(lower.as_str(), "say" | "say_team" | "vote" | "fr_pick") {
                return Err(format!("capture_triggers cannot include reserved command '{trigger}'"));
            }
            if !seen.insert(lower) {
                return Err(format!("duplicate capture_triggers entry '{trigger}'"));
            }
        }
        Ok(())
    }
}

#[cfg(all(test, feature = "legacy-v1-migrate"))]
mod tests {
    use crate::{Config, PlayerCapabilities};

    #[test]
    fn shared_ancestor_is_composed_once_and_explicit_values_win() {
        let config = Config::parse(
            r#"{"ability_presets":{
            "base":{"speed":2,"head_scale":1.5,"silent_footsteps":true},
            "defense":{"include":["@base"],"damage_taken_multiplier":0.5},
            "move":{"include":["base"],"speed":1.5,"gravity":0.5},
            "combo":{"include":["defense","move"],"head_scale":0.8,"body_scale":1.2}
        }, "modes":[{"id":"base","enabled":true,"name":"Base","description":"Base"}]}"#,
        )
        .unwrap();
        let abilities = config.ability_presets["combo"].abilities;
        assert_eq!(
            abilities,
            PlayerCapabilities {
                speed: Some(3.),
                gravity: Some(0.5),
                damage_taken_multiplier: Some(0.5),
                head_scale: Some(0.8),
                body_scale: Some(1.2),
                silent_footsteps: true,
                ..Default::default()
            }
        );
    }

    #[test]
    fn validates_graph_and_all_references_even_in_disabled_modes() {
        for (body, error) in [
            (r#"{"ability_presets":{"a":{"include":["b"]},"b":{"include":["@a"]}}}"#, "a -> b -> a"),
            (r#"{"ability_presets":{"a":{"include":["missing"]}}}"#, "unknown ability preset"),
            (r#"{"ability_presets":{"a":{"include":["a"]}}}"#, "a -> a"),
            (
                r#"{"modes":[{"id":"off","enabled":false,"name":"X","description":"X","vip":{"roles":["@missing"],"team_buff_pool":[]}}]}"#,
                "vip.roles",
            ),
            (
                r#"{"modes":[{"id":"off","enabled":false,"name":"X","description":"X","skill_pick":{"pool":[],"offer_count":1}}]}"#,
                "skill_pick.offer_count",
            ),
            (
                r#"{"modes":[{"id":"off","enabled":false,"name":"X","description":"X","mutators":{"solo":{"choice_count":3}}}]}"#,
                "mutators.solo.choice_count",
            ),
        ] {
            let diagnostic = Config::parse_set("funrounds.jsonc", body, Vec::new()).unwrap_err();
            assert!(diagnostic.starts_with("funrounds.jsonc:") && diagnostic.contains(error), "{diagnostic}");
        }
    }

    #[test]
    fn boss_include_shares_one_visited_set_and_composes_raw_atoms() {
        let config = Config::parse(
            r#"{
            "ability_presets":{
                "shared":{"speed":2},
                "left":{"include":["@shared"],"speed":1.5},
                "right":{"include":["shared"],"gravity":0.5}
            },
            "boss_abilities":{"diamond":{"include":["@left","right"],"speed":0.5}},
            "modes":[{"id":"boss","enabled":true,"name":"Boss","description":"Test","abilities":{"boss_evolution":{}}}]
        }"#,
        )
        .unwrap();
        let group = config.modes[0].boss_abilities.as_ref().unwrap().groups[0].abilities;
        assert_eq!((group.speed, group.gravity), (Some(1.5), Some(0.5)));
    }

    #[test]
    fn limits_include_depth_independently_of_reference_order() {
        let input = |length: usize, first: [&str; 2]| {
            let graph: serde_json::Map<String, serde_json::Value> = (0..length)
                .map(|i| {
                    let entry = if i == 0 {
                        serde_json::json!({"include":first})
                    } else if i + 1 == length {
                        serde_json::json!({"speed": 2})
                    } else {
                        serde_json::json!({"include":[format!("@p{:02}", i + 1)]})
                    };
                    (format!("p{i:02}"), entry)
                })
                .collect();
            serde_json::json!({"ability_presets":graph,"modes":[{"id":"m","enabled":true,"name":"M","description":"Test"}]}).to_string()
        };
        let orders = [["p30", "p01"], ["p01", "p30"]];
        for order in orders {
            assert_eq!(
                Config::parse(&input(32, order)).unwrap().ability_presets["p00"].abilities.speed,
                Some(2.0)
            );
        }
        let [first, second] = orders.map(|order| Config::parse(&input(33, order)).unwrap_err());
        assert_eq!(first, second);
        assert!(
            first.contains("ability_presets") && first.contains("p00: ability preset include depth exceeds 32 (depth 33)"),
            "{first}"
        );
    }

    #[test]
    fn personal_solo_picks_one_preset_and_rejects_legacy_pool_or_count_after_inheritance() {
        use serde_json::json;
        let document = |defaults, explicit| {
            json!({
                "ability_presets":{"a":{"speed":1.5},"b":{"gravity":0.5}},
                "mutator_pools":{"old":["big_head"]},
                "defaults":{"mutators":{"solo":defaults}},
                "modes":[{"id":"m","enabled":true,"name":"M","description":"Test","mutators":{"solo":explicit}}]
            })
            .to_string()
        };
        for (defaults, explicit) in [
            (json!(null), json!({"presets":["a"],"pool":"old"})),
            (json!(null), json!({"presets":["a"],"count":2})),
            (json!({"pool":"old"}), json!({"presets":["a"]})),
            (json!({"count":2}), json!({"presets":["a"]})),
            (json!({"presets":["a"]}), json!({"pool":"old"})),
        ] {
            let error = Config::parse(&document(defaults, explicit)).unwrap_err();
            assert!(error.contains("mutators.solo.presets cannot be combined"), "{error}");
        }
        let mode = Config::parse(&document(json!(null), json!({"presets":["a","b"],"count":1,"choice_count":2})))
            .unwrap()
            .modes
            .remove(0);
        let solo = mode.mutators.solo.unwrap();
        assert!(solo.candidates.is_empty());
        assert_eq!(solo.count, 1);
        assert_eq!(solo.choice_count, Some(2));
        assert_eq!(solo.timeout_seconds, 25.0);
        let inherited = json!({"presets":["a","b"],"choice_count":2,"timeout_seconds":9.5});
        for (explicit, expected) in [
            (json!({}), 9.5),
            (json!({"timeout_seconds":0.1}), 0.1),
            (json!({"timeout_seconds":120}), 120.0),
        ] {
            let parsed = Config::parse(&document(inherited.clone(), explicit)).unwrap();
            assert_eq!(parsed.modes[0].mutators.solo.as_ref().unwrap().timeout_seconds, expected);
        }
        for (defaults, explicit) in [
            (inherited.clone(), json!({"timeout_seconds":0.09})),
            (inherited, json!({"timeout_seconds":120.1})),
            (json!(null), json!({"presets":["a"],"timeout_seconds":25})),
        ] {
            let error = Config::parse(&document(defaults, explicit)).unwrap_err();
            assert!(error.contains("mutators.solo.timeout_seconds"), "{error}");
        }
        let all = document(json!(null), json!({"timeout_seconds":25})).replace("\"solo\"", "\"all\"");
        let error = Config::parse(&all).unwrap_err();
        assert!(error.contains("mutators.all.timeout_seconds"), "{error}");
    }

    #[test]
    fn flattened_abilities_are_visible_from_each_pool() {
        let config = Config::parse(
            r#"{
          "ability_presets":{
            "combat":{"fall_damage_multiplier":0.5,"damage_taken_multiplier":0.75,"crouch_damage_taken_multiplier":0.5,
              "fixed_outgoing_damage":1,"headshots_only":true,"first_hit_invulnerable":true,"kill_heal_fraction":0.5,
              "low_hp_ramp":{"max_speed":2,"max_damage":3},"chain_damage":{"fraction":0.5,"radius":140},
              "hit_knockback":200,"hit_steal_bullet_chance":0.2},
            "movement":{"gravity":1.5,"landing_bounce":200,"silent_footsteps":true,"recoil_impulse_scale":0.7,
              "self_push":{},"ammo":"clip","revive_once":{"at_death_spot":true},"head_scale":1.5,"body_scale":0.8},
            "both":{"include":["combat","movement"]}
          },
          "boss_abilities":{"personal":{"include":["@both"]}},
          "modes":[
            {"id":"boss","enabled":true,"name":"Boss","description":"Test","abilities":{"boss_evolution":{}}},
            {"id":"vip","enabled":true,"name":"VIP","description":"Test","vip":{"roles":["@both"],"team_buff_pool":["combat"]}},
            {"id":"card","enabled":true,"name":"Card","description":"Test","skill_pick":{"pool":["movement","both"],"offer_count":2}},
            {"id":"solo","enabled":true,"name":"Solo","description":"Test","mutators":{"solo":{"presets":["movement","both"],"choice_count":2}}}
          ]
        }"#,
        )
        .unwrap();
        let caps = config.ability_presets["both"].abilities;
        assert_eq!(caps.low_hp_ramp.unwrap().factors(50, 100), (1.5, 2.0));
        assert_eq!(caps.revive_once.unwrap().chance, 1.);
        assert_eq!(caps.self_push.unwrap().impulse_scale, 1.);
        for mode in &config.modes {
            assert!(mode.grants(|grant| grant == caps), "{}", mode.id);
        }
    }
}
