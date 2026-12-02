// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::*;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Headshots {
    #[default]
    Normal,
    Only,
    Disabled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema), schemars(rename_all = "snake_case"))]
pub enum SelfPush {
    Forced,
    #[cfg_attr(feature = "schema", schemars(untagged))]
    Preference(bool),
}

impl<'de> Deserialize<'de> for SelfPush {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Input {
            Preference(bool),
            Keyword(String),
        }
        match Input::deserialize(deserializer)? {
            Input::Preference(enabled) => Ok(Self::Preference(enabled)),
            Input::Keyword(keyword) if keyword == "forced" => Ok(Self::Forced),
            Input::Keyword(_) => Err(serde::de::Error::custom(r#"self_push must be false, true, or "forced""#)),
        }
    }
}

impl SelfPush {
    pub fn enabled(self) -> bool {
        self != Self::Preference(false)
    }
}

impl Default for SelfPush {
    fn default() -> Self {
        Self::Preference(false)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Ammo {
    #[default]
    Inherit,
    Reserve,
    Clip,
    SingleShot,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SelfDamage {
    MissPenalty,
    Native { amount: f32 },
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(transparent)]
pub struct WeaponDamage(pub(crate) BTreeMap<String, f32>);

impl WeaponDamage {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn configured(&self, id: &str) -> Option<f32> {
        self.0.get(id).copied()
    }

    pub fn multiplier(&self, id: &str) -> f32 {
        self.configured(id).unwrap_or(1.0)
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        for (id, multiplier) in &self.0 {
            if let Some(bare) = id.strip_prefix("weapon_") {
                return Err(format!("damage.weapons.{id}: use damage.weapons.{bare}"));
            }
            if equipment::item_classname(id).is_none() {
                return Err(format!("damage.weapons.{id}: unknown weapon ID"));
            }
            if !multiplier.is_finite() {
                return Err(format!("damage.weapons.{id}: multiplier must be finite"));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum BombKind {
    Native,
    Chicken,
    Carry,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum CarrierDeathOutcome {
    Blast,
    DropInstantDefuse,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CarrierDeathWeights {
    pub blast: u32,
    pub drop_instant_defuse: u32,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum CarrierDeathPolicy {
    Fixed(CarrierDeathOutcome),
    Weighted(CarrierDeathWeights),
}

impl CarrierDeathPolicy {
    pub(crate) fn has_outcome(self) -> bool {
        !matches!(
            self,
            Self::Weighted(CarrierDeathWeights {
                blast: 0,
                drop_instant_defuse: 0
            })
        )
    }

    pub fn sample(self, rng: &mut impl rand::Rng) -> CarrierDeathOutcome {
        use rand::RngExt;
        self.draw(|total| rng.random_range(0..total))
    }

    fn draw(self, pick: impl FnOnce(u64) -> u64) -> CarrierDeathOutcome {
        match self {
            Self::Fixed(outcome) => outcome,
            Self::Weighted(weights) => {
                let blast = u64::from(weights.blast);
                if pick(blast + u64::from(weights.drop_instant_defuse)) < blast {
                    CarrierDeathOutcome::Blast
                } else {
                    CarrierDeathOutcome::DropInstantDefuse
                }
            }
        }
    }
}

#[cfg(test)]
mod carrier_death_tests {
    use super::*;

    #[test]
    fn fixed_bypasses_rng_and_weighted_draw_has_one_outcome() {
        use CarrierDeathOutcome::{Blast, DropInstantDefuse};
        assert_eq!(CarrierDeathPolicy::Fixed(Blast).draw(|_| panic!("fixed must not draw")), Blast);
        let weighted = CarrierDeathPolicy::Weighted(CarrierDeathWeights {
            blast: 3,
            drop_instant_defuse: 2,
        });
        assert_eq!(
            weighted.draw(|total| {
                assert_eq!(total, 5);
                2
            }),
            Blast
        );
        assert_eq!(weighted.draw(|_| 3), DropInstantDefuse);
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CarrierChickenSettings {
    pub on_carrier_death: CarrierDeathPolicy,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DamageSettings {
    pub multiplier: f32,
    pub weapons: WeaponDamage,
    pub random: Option<crate::RandomDamageSettings>,
}

impl Default for DamageSettings {
    fn default() -> Self {
        Self {
            multiplier: 1.0,
            weapons: WeaponDamage::default(),
            random: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum PlantTime {
    Random,
    #[serde(untagged)]
    Seconds(f32),
}

impl PlantTime {
    pub fn sample(self, rng: &mut impl rand::Rng) -> f32 {
        use rand::RngExt;
        match self {
            Self::Seconds(seconds) => seconds,
            Self::Random => {
                let range = match rng.random_range(0..=100) {
                    0..=70 => 2.0..=5.0,
                    71..=85 => 0.0..=3.0,
                    _ => 3.0..=30.0,
                };
                rng.random_range(range)
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct BombSettings {
    pub kind: BombKind,
    #[serde(default = "default_plant_time")]
    pub plant_time: PlantTime,
    #[serde(default = "default_explode_time")]
    pub explode_time: f32,
    #[serde(default = "default_defuse_kit_time")]
    pub defuse_kit_time: f32,
    #[serde(default = "default_defuse_time")]
    pub defuse_time: f32,
    #[serde(default)]
    pub bounce: bool,
    #[serde(default)]
    pub carrier_chicken: Option<CarrierChickenSettings>,
}

impl Default for BombSettings {
    fn default() -> Self {
        Self {
            kind: BombKind::Native,
            plant_time: default_plant_time(),
            explode_time: default_explode_time(),
            defuse_kit_time: default_defuse_kit_time(),
            defuse_time: default_defuse_time(),
            bounce: false,
            carrier_chicken: None,
        }
    }
}

pub(crate) fn default_plant_time() -> PlantTime {
    PlantTime::Seconds(3.0)
}

pub(crate) fn default_explode_time() -> f32 {
    45.0
}

pub(crate) fn default_defuse_kit_time() -> f32 {
    5.0
}

pub(crate) fn default_defuse_time() -> f32 {
    10.0
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum TeamFilter {
    #[default]
    None,
    All,
    Terrorists,
    CounterTerrorists,
}

/// A player roots as a mine by inspecting a knife during live play.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PotatoMine {
    pub team: TeamFilter,
    /// Seconds after rooting before contact can trigger the blast.
    #[cfg_attr(feature = "schema", schemars(range(min = 0)))]
    pub arm_seconds: f32,
    /// Allow friendly players to trigger the mine on contact.
    #[serde(default)]
    pub trigger_teammates: bool,
    /// Radius of the blast in game units.
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    pub radius: f32,
    /// Point-blank damage, falling to zero at the radius.
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    pub damage: f32,
}

/// F switches a compatible firearm to the attachment; primary attack fires one random payload.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GrenadeLauncher {
    /// Canonical firearm item IDs. Empty or omitted means any supported firearm.
    #[serde(default)]
    pub weapons: Vec<String>,
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    pub shots_per_life: u16,
    #[cfg_attr(feature = "schema", schemars(range(min = 0)))]
    pub cooldown_seconds: f32,
    /// Initial speed along the crosshair (units/second).
    #[serde(default = "default_launcher_projectile_speed")]
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    pub projectile_speed: f32,
    pub payloads: Vec<LauncherPayload>,
}

fn default_launcher_projectile_speed() -> f32 {
    650.0
}

/// A stock hitscan weapon profile, independent of the player's held weapon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema), schemars(with = "String"))]
pub struct StockFirearm {
    classname: &'static str,
    definition: u16,
}

impl StockFirearm {
    pub fn classname(self) -> &'static str {
        self.classname
    }

    pub fn definition(self) -> u16 {
        self.definition
    }
}

impl<'de> Deserialize<'de> for StockFirearm {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let weapon = String::deserialize(deserializer)?;
        crate::item_id(&weapon)
            .filter(|item| matches!(crate::weapon_slot(item), Some(crate::WeaponSlot::Primary | crate::WeaponSlot::Secondary)))
            .and_then(crate::equipment::item_profile)
            .map(|(classname, definition)| Self { classname, definition })
            .ok_or_else(|| serde::de::Error::custom(format!("expected a stock hitscan firearm, got {weapon:?}")))
    }
}

#[cfg(test)]
#[test]
fn native_shot_chooses_a_stock_profile_and_rejects_non_firearms() {
    for (id, classname, definition) in [("nova", "weapon_nova", 35), ("p250", "weapon_p250", 36)] {
        let payload = serde_json::from_value::<LauncherPayload>(serde_json::json!({
            "kind": "native_shot", "weight": 1, "weapon": id
        }))
        .unwrap();
        let LauncherPayload::NativeShot { weapon, .. } = payload else {
            panic!("expected native shot")
        };
        assert_eq!(weapon.classname(), classname);
        assert_eq!(weapon.definition(), definition);
        assert!(payload.validate());
    }
    for id in ["taser", "flashbang", "unknown"] {
        assert!(
            serde_json::from_value::<LauncherPayload>(serde_json::json!({
                "kind": "native_shot", "weight": 1, "weapon": id
            }))
            .is_err()
        );
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum LauncherPayload {
    /// Fires a native HE grenade with its standard fuse.
    He { weight: u16 },
    /// Fires a native smoke grenade that opens normally after landing.
    Smoke { weight: u16 },
    /// Fires a native Molotov without rain's special self-damage policy.
    Fire { weight: u16 },
    /// Fires once using this stock weapon's real pellet count, spread and damage.
    NativeShot { weight: u16, weapon: StockFirearm },
    /// A visible projectile freezes enemies near its landing point once.
    Ice {
        weight: u16,
        range: f32,
        #[serde(default = "default_launcher_ice_radius")]
        #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
        radius: f32,
        duration_seconds: f32,
    },
}

fn default_launcher_ice_radius() -> f32 {
    160.0
}

impl LauncherPayload {
    pub fn weight(self) -> u16 {
        match self {
            Self::He { weight } | Self::Smoke { weight } | Self::Fire { weight } | Self::NativeShot { weight, .. } | Self::Ice { weight, .. } => {
                weight
            }
        }
    }

    pub fn native_grenade(self) -> Option<GrenadeKind> {
        match self {
            Self::He { .. } => Some(GrenadeKind::He),
            Self::Smoke { .. } => Some(GrenadeKind::Smoke),
            Self::Fire { .. } => Some(GrenadeKind::Molotov),
            Self::NativeShot { .. } | Self::Ice { .. } => None,
        }
    }

    pub fn validate(self) -> bool {
        let positive = |value: f32| value.is_finite() && value > 0.0;
        self.weight() > 0
            && match self {
                Self::Ice {
                    range,
                    radius,
                    duration_seconds,
                    ..
                } => positive(range) && radius.is_finite() && radius >= 1.0 && positive(duration_seconds),
                Self::He { .. } | Self::Smoke { .. } | Self::Fire { .. } | Self::NativeShot { .. } => true,
            }
    }
}

impl TeamFilter {
    pub const fn matches(self, team: i32) -> bool {
        match self {
            Self::None => false,
            Self::All => matches!(team, 2 | 3),
            Self::Terrorists => team == 2,
            Self::CounterTerrorists => team == 3,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema), schemars(rename_all = "lowercase"))]
pub enum GrenadeKind {
    #[cfg_attr(feature = "schema", schemars(rename = "hegrenade"))]
    He,
    #[cfg_attr(feature = "schema", schemars(rename = "flashbang"))]
    Flash,
    #[cfg_attr(feature = "schema", schemars(rename = "smokegrenade"))]
    Smoke,
    Decoy,
    Molotov,
    #[cfg_attr(feature = "schema", schemars(rename = "incgrenade"))]
    Incendiary,
}

/// A set of standard throwable items.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GrenadeSet(u8);

#[cfg(feature = "schema")]
impl schemars::JsonSchema for GrenadeSet {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "GrenadeSet".into()
    }
    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({"type":"array", "minItems":1, "uniqueItems":true, "items":generator.subschema_for::<GrenadeKind>()})
    }
}

impl GrenadeSet {
    pub const HE: Self = Self(1 << GrenadeKind::He as u8);
    pub const MOLOTOV: Self = Self(1 << GrenadeKind::Molotov as u8);
    pub const FIRE: Self = Self((1 << GrenadeKind::Molotov as u8) | (1 << GrenadeKind::Incendiary as u8));
    pub const ALL: Self = Self(0b0011_1111);

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn intersection(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }

    pub(crate) const fn legacy_he() -> Self {
        Self::HE
    }

    pub fn insert(&mut self, kind: GrenadeKind) {
        self.0 |= 1 << kind as u8;
    }

    pub const fn covers(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn contains(self, kind: GrenadeKind) -> bool {
        self.0 & (1 << kind as u8) != 0
    }

    pub fn iter(self) -> impl Iterator<Item = GrenadeKind> {
        [
            GrenadeKind::He,
            GrenadeKind::Flash,
            GrenadeKind::Smoke,
            GrenadeKind::Decoy,
            GrenadeKind::Molotov,
            GrenadeKind::Incendiary,
        ]
        .into_iter()
        .filter(move |kind| self.contains(*kind))
    }
}

impl<'de> Deserialize<'de> for GrenadeSet {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let kinds = Vec::<GrenadeKind>::deserialize(deserializer)?;
        if kinds.is_empty() {
            return Err(serde::de::Error::custom("grenades requires at least one throwable item"));
        }
        let mut result = Self(0);
        for kind in kinds {
            if result.contains(kind) {
                return Err(serde::de::Error::custom(format!("duplicate grenade {}", kind.item_id())));
            }
            result.insert(kind);
        }
        Ok(result)
    }
}

impl GrenadeKind {
    pub(crate) fn from_config_id(item: &str) -> Result<Self, String> {
        match item {
            "hegrenade" => Ok(Self::He),
            "flashbang" => Ok(Self::Flash),
            "smokegrenade" => Ok(Self::Smoke),
            "decoy" => Ok(Self::Decoy),
            "molotov" => Ok(Self::Molotov),
            "incgrenade" => Ok(Self::Incendiary),
            "he" => Err("use canonical item ID 'hegrenade' instead of legacy alias 'he'".into()),
            "flash" => Err("use canonical item ID 'flashbang' instead of legacy alias 'flash'".into()),
            "smoke" => Err("use canonical item ID 'smokegrenade' instead of legacy alias 'smoke'".into()),
            "incendiary" => Err("use canonical item ID 'incgrenade' instead of legacy alias 'incendiary'".into()),
            value if value.starts_with("weapon_") => {
                let canonical = value.strip_prefix("weapon_").unwrap_or(value);
                if matches!(canonical, "hegrenade" | "flashbang" | "smokegrenade" | "decoy" | "molotov" | "incgrenade") {
                    Err(format!("use canonical item ID '{canonical}' without the 'weapon_' prefix"))
                } else {
                    Err(format!("unsupported grenade item ID '{item}'"))
                }
            }
            _ => Err(format!("unsupported grenade item ID '{item}'")),
        }
    }

    pub const fn item_id(self) -> &'static str {
        match self {
            Self::He => "hegrenade",
            Self::Flash => "flashbang",
            Self::Smoke => "smokegrenade",
            Self::Decoy => "decoy",
            Self::Molotov => "molotov",
            Self::Incendiary => "incgrenade",
        }
    }

    pub const fn classname(self) -> &'static str {
        match self {
            Self::He => "weapon_hegrenade",
            Self::Flash => "weapon_flashbang",
            Self::Smoke => "weapon_smokegrenade",
            Self::Decoy => "weapon_decoy",
            Self::Molotov => "weapon_molotov",
            Self::Incendiary => "weapon_incgrenade",
        }
    }
}

impl<'de> Deserialize<'de> for GrenadeKind {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error;

        let item = String::deserialize(deserializer)?;
        Self::from_config_id(&item).map_err(D::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct KnifeFan {
    /// Number of evenly spaced knives in the ring; the targeted knife is additional.
    #[cfg_attr(feature = "schema", schemars(range(min = 1, max = 16)))]
    pub knives: u8,
    /// Seconds before a new right-button press can fire another fan.
    #[cfg_attr(feature = "schema", schemars(range(min = 0)))]
    pub cooldown_seconds: f32,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum WinCondition {
    #[default]
    Native,
    TeamDeathmatch,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum RoundRespawn {
    #[default]
    Disabled,
    Dead,
    All,
}

impl std::fmt::Display for RoundRespawn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Disabled => "disabled",
            Self::Dead => "dead",
            Self::All => "all",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RespawnSettings {
    pub team: TeamFilter,
    pub timing: RespawnTiming,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RespawnTiming {
    Delay(f32),
    Wave(f32),
}

impl RespawnTiming {
    pub fn due_at(self, now: f32, wave_start: Option<f32>) -> Option<f32> {
        match self {
            Self::Delay(seconds) => Some(now + seconds),
            Self::Wave(seconds) => {
                let start = f64::from(wave_start?);
                let seconds = f64::from(seconds);
                let wave = ((f64::from(now) - start) / seconds).floor() + 1.0;
                let mut due = (start + wave * seconds) as f32;
                if due <= now {
                    // Compare in the same clock precision used to dispatch the previous wave.
                    due = ((start + (wave + 1.0) * seconds) as f32).max(now.next_up());
                }
                due.is_finite().then_some(due)
            }
        }
    }

    pub(crate) fn valid(self) -> bool {
        match self {
            Self::Delay(seconds) => seconds.is_finite() && seconds >= 0.0,
            Self::Wave(seconds) => seconds.is_finite() && seconds > 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct MoneyIncome {
    pub interval: f32,
    pub amount: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mode {
    pub id: String,
    pub enabled: bool,
    pub name: String,
    pub description: String,
    pub name_key: Option<String>,
    pub description_key: Option<String>,
    pub round_bgm_cue: Option<String>,
    pub weapons: crate::WeaponLoadout,
    pub health: AttributeValue<i32>,
    pub armor: AttributeValue<i32>,
    pub gravity: f32,
    pub speed: f32,
    pub helmet: HelmetValue,
    pub clear_weapons: TeamFilter,
    pub give_weapons: TeamFilter,
    pub give_knife: KnifeAllocation,
    pub color: Option<[u8; 3]>,
    pub headshots: Headshots,
    pub helmet_headshot_block_percent: u8,
    pub ammo: Ammo,
    pub self_damage: Option<SelfDamage>,
    pub damage: DamageSettings,
    pub taser_charge: Option<f32>,
    pub chrono: bool,
    pub weapon_mode_switch: bool,
    pub temporal_stasis: Option<TemporalStasis>,
    pub temporal_rewind: Option<TemporalRewind>,
    pub spatial_transfer: Option<SpatialTransfer>,
    pub target_control: Option<TargetControl>,
    pub temporary_chicken: Option<TimedAbility>,
    pub world_chicken: Option<WorldChicken>,
    pub body_scale: Option<crate::BodyScale>,
    pub view_turn: Option<crate::ViewTurn>,
    pub temporary_team_conversion: Option<TimedAbility>,
    pub visual_invisibility: Option<TimedAbility>,
    pub recipes: Recipes,
    pub triggers: Triggers,
    pub knife_bullet_parry: Option<KnifeBulletParry>,
    pub weapon_charge: Option<WeaponChargeSettings>,
    pub bunnyhop: Option<bool>,
    pub autostrafe: bool,
    pub friction: Option<f32>,
    pub time_scale: Option<f32>,
    pub ground_acceleration: Option<f32>,
    pub ground_reverse: Option<f32>,
    pub player_ground_as_world: bool,
    pub no_spread: Option<bool>,
    pub recoil_view: Option<f32>,
    pub recoil_impulse: Option<f32>,
    pub fire_rate: Option<f64>,
    pub fast_switch: bool,
    pub replenish: Vec<GrenadeKind>,
    pub suicide: bool,
    pub death_explosion: DeathExplosion,
    pub boss_evolution: Option<BossEvolutionSettings>,
    pub boss_battle: Option<BossBattleSettings>,
    pub boss_abilities: Option<BossAbilities>,
    pub kill_loadout: Option<crate::KillLoadout>,
    pub lifesteal: bool,
    pub reflect_damage: Option<f32>,
    pub energy_shield: bool,
    pub spawn_protection: bool,
    pub kill_protection: bool,
    pub translucent: bool,
    pub ghost: Option<GhostSettings>,
    pub afterburn: Option<AfterburnSettings>,
    pub third_person: Option<ThirdPersonSettings>,
    pub world_scale: WorldScale,
    pub delayed_damage: bool,
    pub win_condition: WinCondition,
    pub bomb: Option<BombSettings>,
    pub block_c4_plant: bool,
    pub dodgeball: bool,
    pub throwing_knives: bool,
    pub knife_fan: Option<KnifeFan>,
    pub view_punch_decay: Option<f32>,
    pub no_scope: bool,
    pub fov: Option<i32>,
    pub hide_crosshair: bool,
    pub health_damage: bool,
    pub health_speed: bool,
    pub health_decay: bool,
    pub health_curve: HealthCurve,
    pub health_decay_settings: HealthDecay,
    pub self_push: SelfPush,
    pub periodic_speed: Option<PeriodicSetting>,
    pub periodic_gravity: Option<PeriodicSetting>,
    pub c4_count: Option<u8>,
    pub c4_buy: bool,
    pub round_respawn: RoundRespawn,
    pub hide_all_hud: bool,
    pub hide_radar: bool,
    pub hide_player_identification: Option<bool>,
    pub respawn: Option<RespawnSettings>,
    pub buy_time: Option<f32>,
    pub buy_limit: Option<u32>,
    pub round_money_floor: Option<u32>,
    pub money_income: Option<MoneyIncome>,
    pub buy_access: Option<TeamFilter>,
    pub buy_anywhere: Option<TeamFilter>,
    pub no_team_flash: bool,
    pub friendly_fire_scale: Option<f32>,
    pub explosive_bullets: Option<ExplosiveBulletsSettings>,
    pub friendly_fire_heal: Option<FriendlyFireHealSettings>,
    pub inferno_damage: Option<f32>,
    pub teamkill_limit: Option<u32>,
    pub hegrenade_impulse: Option<HeGrenadeImpulseSettings>,
    pub proximity_fuse: Option<ProximityFuseSettings>,
    pub wall_hang: bool,
    pub grapple: Option<GrappleSettings>,
    pub grenade_guidance: Option<GrenadeGuidanceSettings>,
    pub random_grenade_fuse: Option<RandomGrenadeFuseSettings>,
    pub grenade_rain: Option<GrenadeRainSettings>,
    pub wood_build: Option<crate::WoodBuild>,
    pub football: Option<FootballSettings>,
    pub reload_sync: bool,
    pub allow_full_magazine_reload: bool,
    pub teammates_as_enemies: Option<bool>,
    pub random_spawn: Option<TeamFilter>,
    pub drop_weapons: Option<bool>,
    pub drop_grenades: Option<bool>,
    pub shoot_dropped_grenades: Option<bool>,
    pub fall_damage_scale: Option<f32>,
    pub bounce: Option<f32>,
    pub chicken_pose: bool,
    pub potato_mine: Option<PotatoMine>,
    pub grenade_launcher: Option<GrenadeLauncher>,
    pub ordinary_chickens: bool,
    pub chicken_eating: Option<bool>,
    pub regeneration: Option<RegenerationSettings>,
    pub chicken_aura: Option<ChickenAuraSettings>,
    pub medical_smoke: bool,
    pub trampoline: bool,
    pub healing_cap_base_multiple: f32,
    pub dont_stop: Option<DontStopSettings>,
    pub hot_floor: Option<HotFloorSettings>,
    pub weapon_on_fire: Option<WeaponOnFireSettings>,
    pub long_flash: Option<LongFlashSettings>,
    pub big_head: Option<BigHeadSettings>,
    pub mutators: crate::Mutators,
}

impl Mode {
    pub fn recoil_impulse_factor(&self) -> Option<f32> {
        self.recoil_impulse.filter(|&scale| scale != 1.0)
    }

    pub fn recipe_inspect_needs_enemy(&self) -> bool {
        self.triggers
            .inspect
            .as_ref()
            .and_then(|trigger| self.recipes.get(&trigger.recipe))
            .is_some_and(|branches| branches.iter().flat_map(|branch| &branch.steps).any(|step| step.needs_enemy()))
    }

    pub fn recipe_abilities(&self) -> impl Iterator<Item = AbilityStep> + '_ {
        self.triggers
            .recipe_ids()
            .filter_map(|id| self.recipes.get(id))
            .flatten()
            .flat_map(|branch| branch.steps.iter().filter_map(|step| step.resolve(self)))
    }

    pub fn uses_team_conversion(&self) -> bool {
        self.recipe_abilities().any(|step| matches!(step, AbilityStep::TeamConversion(_)))
    }

    pub fn uses_knife_strike(&self) -> bool {
        self.recipe_abilities().any(|step| matches!(step, AbilityStep::ArmKnifeStrike(_)))
    }

    pub fn uses_target_chicken(&self) -> bool {
        self.recipe_abilities().any(|step| matches!(step, AbilityStep::Chicken(_)))
    }

    pub(crate) fn can_turn_players_into_chickens(&self) -> bool {
        self.chicken_pose || self.bomb.as_ref().is_some_and(|bomb| bomb.carrier_chicken.is_some()) || self.uses_target_chicken()
    }

    pub fn uses_launcher_ice(&self) -> bool {
        self.grenade_launcher
            .as_ref()
            .is_some_and(|launcher| launcher.payloads.iter().any(|payload| matches!(payload, LauncherPayload::Ice { .. })))
    }

    pub fn uses_target_attack_hold(&self) -> bool {
        self.recipe_abilities()
            .any(|step| matches!(step, AbilityStep::Hold(Hold { fire: true, .. })))
    }

    pub fn grants(&self, test: impl Fn(PlayerCapabilities) -> bool) -> bool {
        self.boss_abilities.as_ref().is_some_and(|pool| pool.groups().any(test))
    }

    pub fn uses_medical_smoke(&self) -> bool {
        self.medical_smoke && self.teammates_as_enemies != Some(true)
    }

    pub fn allows_chicken_eating(&self, eating: ChickenEatingConfig) -> bool {
        !self.chicken_pose && eating.enabled_for_mode(self.chicken_eating)
    }

    pub fn localized_name(&self, bundle: &TextBundle, language: &str) -> Result<String, String> {
        if !self.name.is_empty() {
            return Ok(self.name.clone());
        }
        self.name_key
            .as_deref()
            .map_or_else(|| Ok(self.name.clone()), |key| bundle.render(language, key, &[]))
    }

    pub fn localized_description(&self, bundle: &TextBundle, language: &str) -> Result<String, String> {
        if !self.description.is_empty() {
            return Ok(self.description.clone());
        }
        self.description_key
            .as_deref()
            .map_or_else(|| Ok(self.description.clone()), |key| bundle.render(language, key, &[]))
    }

    pub fn localized_chat(&self, bundle: &TextBundle, language: &str) -> Result<[String; 5], String> {
        let id = bundle.render(language, "mode.chat.id", &[("id", self.id.as_str())])?;
        Ok([
            " \u{4}----------------------------------------".into(),
            format!(" \u{4}{}", self.localized_name(bundle, language)?),
            format!(" \u{4}{id}"),
            format!(" \u{4}{}", self.localized_description(bundle, language)?),
            " \u{4}----------------------------------------".into(),
        ])
    }

    pub fn localized_console(&self, bundle: &TextBundle, language: &str) -> Result<String, String> {
        bundle.render(
            language,
            "mode.console",
            &[("name", &self.localized_name(bundle, language)?), ("id", &self.id)],
        )
    }
}
