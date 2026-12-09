// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::grants::{PoolEntry, PoolEntryInput};
use super::primitives::{
    BlastSettings, BoolOrStruct, DrawValue, MutatorKey, NullableOverride, OptionalOverride, RandomSpawnWorld, RespawnTimingV2, validate_cue,
    validate_one_line,
};
use crate::{
    BossThreshold, CarrierDeathPolicy, FootballField, FootballSettings, FootballSite, GrenadeGuidanceSettings, GrenadeRainSettings,
    HeGrenadeImpulseSettings, PostBossOutcome, ProximityFuseSettings, RandomDamageSettings, RandomGrenadeFuseSettings, RoundRespawn, SelfDamage,
    TeamFilter, WinCondition,
};
use serde::{Deserialize, de};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TeamNamesSettings {
    pub t: Option<String>,
    pub ct: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct TeamNamesPatch {
    pub t: NullableOverride<String>,
    pub ct: NullableOverride<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct TrampolineSettings {
    pub launch_velocity_z: f32,
    pub radius: f32,
    pub half_height: f32,
}

impl Default for TrampolineSettings {
    fn default() -> Self {
        Self {
            launch_velocity_z: crate::regions::TRAMPOLINE_LAUNCH_Z,
            radius: crate::regions::TRAMPOLINE_RADIUS,
            half_height: crate::regions::TRAMPOLINE_HALF_HEIGHT,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct BunnyhopConvarSettings {
    pub auto_bunnyhop: bool,
    pub remove_stamina: bool,
    pub ignore_weapon_speed_accel: bool,
}

impl Default for BunnyhopConvarSettings {
    fn default() -> Self {
        Self {
            auto_bunnyhop: true,
            remove_stamina: true,
            ignore_weapon_speed_accel: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BunnyhopConvarPolicy {
    DisableCore,
    Enabled(BunnyhopConvarSettings),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BunnyhopConvarPatch {
    #[default]
    Unset,
    Unmanaged,
    DisableCore,
    Enabled(BunnyhopConvarSettings),
}

impl<'de> Deserialize<'de> for BunnyhopConvarPatch {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> de::Visitor<'de> for Visitor {
            type Value = BunnyhopConvarPatch;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("true, false, null, or a bunnyhop settings object")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(BunnyhopConvarPatch::Unmanaged)
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<Self::Value, E> {
                if v {
                    Ok(BunnyhopConvarPatch::Enabled(BunnyhopConvarSettings::default()))
                } else {
                    Ok(BunnyhopConvarPatch::DisableCore)
                }
            }
            fn visit_map<A: de::MapAccess<'de>>(self, v: A) -> Result<Self::Value, A::Error> {
                BunnyhopConvarSettings::deserialize(de::value::MapAccessDeserializer::new(v)).map(BunnyhopConvarPatch::Enabled)
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

#[cfg(feature = "schema")]
impl schemars::JsonSchema for BunnyhopConvarPatch {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "V2BunnyhopConvarPatch".into()
    }
    fn schema_id() -> std::borrow::Cow<'static, str> {
        "v2::BunnyhopConvarPatch".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "anyOf": [
                generator.subschema_for::<BunnyhopConvarSettings>(),
                { "type": "boolean" },
                { "type": "null" }
            ]
        })
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct BombBouncePatch {
    pub interval_seconds: Option<f32>,
    pub horizontal_speed: Option<f32>,
    pub vertical_speed: Option<[f32; 2]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BombBounceSettings {
    pub interval_seconds: f32,
    pub horizontal_speed: f32,
    pub vertical_speed: [f32; 2],
}

impl Default for BombBounceSettings {
    fn default() -> Self {
        Self {
            interval_seconds: 1.0,
            horizontal_speed: 360.0,
            vertical_speed: [300.0, 360.0],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct BombMobileBlastPatch {
    pub damage: Option<f32>,
    pub radius: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BombMobileBlastSettings {
    pub damage: f32,
    pub radius: f32,
}

impl Default for BombMobileBlastSettings {
    fn default() -> Self {
        Self {
            damage: 500.0,
            radius: 1750.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct CarrierChickenPatchV2 {
    pub on_carrier_death: Option<CarrierDeathPolicy>,
    pub blast_damage: Option<f32>,
    pub blast_radius: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CarrierChickenSettingsV2 {
    pub on_carrier_death: CarrierDeathPolicy,
    pub blast_damage: f32,
    pub blast_radius: f32,
}

const fn default_carrier_blast_damage() -> f32 {
    100.0
}
const fn default_carrier_blast_radius() -> f32 {
    288.0
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct BombPatchV2 {
    pub kind: Option<crate::BombKind>,
    pub plant_time: Option<DrawValue<f32>>,
    pub explode_time: Option<f32>,
    pub defuse_kit_time: Option<f32>,
    pub defuse_time: Option<f32>,
    pub bounce: BoolOrStruct<BombBouncePatch>,
    pub mobile_blast: Option<BombMobileBlastPatch>,
    pub quick_defuse_no_kit_chance: Option<f32>,
    pub carrier_chicken: OptionalOverride<CarrierChickenPatchV2>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BombSettingsV2 {
    pub kind: crate::BombKind,
    pub plant_time: DrawValue<f32>,
    pub explode_time: f32,
    pub defuse_kit_time: f32,
    pub defuse_time: f32,
    pub bounce: BoolOrStruct<BombBounceSettings>,
    pub mobile_blast: BombMobileBlastSettings,
    pub quick_defuse_no_kit_chance: f32,
    pub carrier_chicken: Option<CarrierChickenSettingsV2>,
}

const fn default_plant_time() -> DrawValue<f32> {
    DrawValue::Fixed(3.0)
}
const fn default_explode_time() -> f32 {
    45.0
}
const fn default_defuse_kit_time() -> f32 {
    5.0
}
const fn default_defuse_time() -> f32 {
    10.0
}
const fn default_no_kit_chance() -> f32 {
    0.5
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct WorldScalePatch {
    pub dropped_weapon: OptionalOverride<DrawValue<f32>>,
    pub planted_c4: OptionalOverride<DrawValue<f32>>,
    pub c4_chicken: OptionalOverride<DrawValue<f32>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorldScaleV2 {
    pub dropped_weapon: Option<DrawValue<f32>>,
    pub planted_c4: Option<DrawValue<f32>>,
    pub c4_chicken: Option<DrawValue<f32>>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PeriodicSettingV2 {
    #[serde(default = "default_periodic_interval")]
    pub interval_seconds: f32,
    pub draw: DrawValue<f32>,
}

const fn default_periodic_interval() -> f32 {
    10.0
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct DeathExplosionV2 {
    pub t: u32,
    pub ct: u32,
    pub blast: BlastSettings,
}

impl DeathExplosionV2 {
    pub fn enabled(self) -> bool {
        self.t > 0 || self.ct > 0
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct FootballCarryPatch {
    pub hold_seconds: Option<f32>,
    pub cooldown_seconds: Option<f32>,
    pub use_range: Option<f32>,
    pub aim_radius: Option<f32>,
    pub carry_distance: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FootballCarrySettings {
    pub hold_seconds: f32,
    pub cooldown_seconds: f32,
    pub use_range: f32,
    pub aim_radius: f32,
    pub carry_distance: f32,
}

impl Default for FootballCarrySettings {
    fn default() -> Self {
        Self {
            hold_seconds: 3.0,
            cooldown_seconds: 2.0,
            use_range: 128.0,
            aim_radius: 18.0,
            carry_distance: 48.0,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct FootballPatchV2 {
    pub reset_drop_height: Option<f32>,
    pub goal_grace_seconds: Option<f64>,
    pub maps: Option<BTreeMap<String, FootballField>>,
    pub auto: NullableOverride<FootballSite>,
    pub carry: Option<FootballCarryPatch>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FootballSettingsV2 {
    pub base: FootballSettings,
    pub carry: FootballCarrySettings,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct WorldPresetRefInput {
    pub world_preset: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum MutatorEntryRefInput {
    WorldPreset(WorldPresetRefInput),
    StringRef(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MutatorEntryRef {
    WorldPreset(String),
    Preset(String),
    Tag(String),
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct WorldMutatorsInput {
    #[serde(default = "default_one_f32")]
    #[cfg_attr(feature = "schema", schemars(range(min = 0.0, max = 1.0)))]
    pub chance: f32,
    #[serde(default = "default_one_u32")]
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    pub count: u32,
    pub entries: Vec<MutatorEntryRefInput>,
    pub exclude_presets: Vec<String>,
    pub exclude_tags: Vec<String>,
}

impl Default for WorldMutatorsInput {
    fn default() -> Self {
        Self {
            chance: 1.0,
            count: 1,
            entries: Vec::new(),
            exclude_presets: Vec::new(),
            exclude_tags: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorldMutatorsSettings {
    pub chance: f32,
    pub count: u32,
    pub entries: Vec<MutatorEntryRef>,
    pub exclude_presets: Vec<String>,
    pub exclude_tags: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct BossBattlePatchV2 {
    pub count: Option<usize>,
    pub post_boss_outcome: Option<PostBossOutcome>,
    pub boss_pool: Option<Vec<PoolEntryInput>>,
    pub ct_respawn: OptionalOverride<RespawnTimingV2>,
    pub boss_health_multiplier: Option<f32>,
    pub boss_armor_multiplier: Option<f32>,
    pub freeze_boss_during_prep: Option<bool>,
    pub block_challenger_ff: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BossBattleSettingsV2 {
    pub count: usize,
    pub post_boss_outcome: PostBossOutcome,
    pub boss_pool: Vec<PoolEntry>,
    pub ct_respawn: Option<crate::RespawnTiming>,
    pub boss_health_multiplier: f32,
    pub boss_armor_multiplier: f32,
    pub freeze_boss_during_prep: bool,
    pub block_challenger_ff: bool,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct BossKillGrowthPatch {
    pub health_floor_threshold: Option<i32>,
    pub health_floor_result: Option<i32>,
    pub health_bonus_before_mul: Option<i32>,
    pub health_multiplier: Option<f32>,
    pub armor_floor_threshold: Option<i32>,
    pub armor_floor_result: Option<i32>,
    pub armor_multiplier: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BossKillGrowthSettings {
    pub health_floor_threshold: i32,
    pub health_floor_result: i32,
    pub health_bonus_before_mul: i32,
    pub health_multiplier: f32,
    pub armor_floor_threshold: i32,
    pub armor_floor_result: i32,
    pub armor_multiplier: f32,
}

impl Default for BossKillGrowthSettings {
    fn default() -> Self {
        Self {
            health_floor_threshold: 150,
            health_floor_result: 300,
            health_bonus_before_mul: 100,
            health_multiplier: 2.0,
            armor_floor_threshold: 100,
            armor_floor_result: 200,
            armor_multiplier: 2.0,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct BossEvolutionPatchV2 {
    pub threshold_hp: Option<BossThreshold>,
    pub random_damage: OptionalOverride<RandomDamageSettings>,
    pub heal_interval_seconds: Option<f32>,
    pub incumbent_heal: Option<i32>,
    pub challenger_heal: Option<i32>,
    pub kill_growth: Option<BossKillGrowthPatch>,
    pub boss_pool: Option<Vec<PoolEntryInput>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BossEvolutionSettingsV2 {
    pub threshold_hp: BossThreshold,
    pub random_damage: Option<RandomDamageSettings>,
    pub heal_interval_seconds: f32,
    pub incumbent_heal: i32,
    pub challenger_heal: i32,
    pub kill_growth: BossKillGrowthSettings,
    pub boss_pool: Vec<PoolEntry>,
}

impl BossEvolutionSettingsV2 {
    pub fn advance(
        &self,
        players: &mut [(crate::PlayerIdentity, i32)],
        incumbent: Option<crate::PlayerIdentity>,
    ) -> (Option<crate::PlayerIdentity>, bool) {
        crate::boss::boss_evolution_tick_with_healing(players, incumbent, self.threshold_hp, self.incumbent_heal, self.challenger_heal)
    }
}

impl BossKillGrowthSettings {
    pub fn grow(self, health: i32, armor: i32) -> (i32, i32) {
        let next_health = if health < self.health_floor_threshold {
            i64::from(self.health_floor_result)
        } else {
            ((f64::from(health) + f64::from(self.health_bonus_before_mul)) * f64::from(self.health_multiplier)) as i64
        };
        let next_armor = if armor < self.armor_floor_threshold {
            i64::from(self.armor_floor_result)
        } else {
            (f64::from(armor) * f64::from(self.armor_multiplier)) as i64
        };
        (
            crate::capped_growth(health, next_health, crate::MAX_SETTLED_HEALTH),
            crate::capped_growth(armor, next_armor, crate::MAX_NATIVE_ARMOR),
        )
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct WorldRulesPatch {
    pub time_scale: OptionalOverride<f32>,
    pub teammates_as_enemies: NullableOverride<bool>,
    pub friendly_fire_scale: OptionalOverride<f32>,
    pub inferno_damage: OptionalOverride<f32>,
    pub bounce: OptionalOverride<f32>,
    pub shoot_dropped_grenades: NullableOverride<bool>,
    pub drop_weapons: NullableOverride<bool>,
    pub drop_grenades: NullableOverride<bool>,
    pub self_damage: OptionalOverride<SelfDamage>,
    pub player_ground_as_world: Option<bool>,
    pub trampoline: BoolOrStruct<TrampolineSettings>,
    pub reload_sync: Option<bool>,
    pub team_names: OptionalOverride<TeamNamesPatch>,

    pub no_spread: NullableOverride<bool>,
    pub friction: OptionalOverride<f32>,
    pub ground_acceleration: OptionalOverride<f32>,
    pub ground_reverse: OptionalOverride<f32>,
    pub bunnyhop_convar: BunnyhopConvarPatch,
    pub taser_charge: OptionalOverride<f32>,
    pub view_punch_decay: OptionalOverride<f32>,
    pub teamid_overhead: NullableOverride<bool>,
    pub random_spawn: OptionalOverride<RandomSpawnWorld>,

    pub win_condition: Option<WinCondition>,
    pub bomb: OptionalOverride<BombPatchV2>,
    pub block_c4_plant: Option<bool>,
    pub c4_count: OptionalOverride<u8>,
    pub c4_buy: Option<bool>,
    pub buy_time: OptionalOverride<f32>,
    pub buy_limit: OptionalOverride<u32>,
    pub round_money_floor: OptionalOverride<u32>,
    pub buy_access: OptionalOverride<TeamFilter>,
    pub buy_anywhere: OptionalOverride<TeamFilter>,
    pub round_respawn: Option<RoundRespawn>,
    pub round_bgm_cue: OptionalOverride<String>,

    pub ordinary_chickens: Option<bool>,
    pub chicken_eating: NullableOverride<bool>,
    pub world_scale: OptionalOverride<WorldScalePatch>,
    pub periodic_speed: OptionalOverride<PeriodicSettingV2>,
    pub periodic_gravity: OptionalOverride<PeriodicSettingV2>,
    pub hegrenade_impulse: OptionalOverride<HeGrenadeImpulseSettings>,
    pub proximity_fuse: OptionalOverride<ProximityFuseSettings>,
    pub grenade_guidance: OptionalOverride<GrenadeGuidanceSettings>,
    pub random_grenade_fuse: OptionalOverride<RandomGrenadeFuseSettings>,
    pub grenade_rain: OptionalOverride<GrenadeRainSettings>,
    pub death_explosion: OptionalOverride<DeathExplosionV2>,

    pub football: OptionalOverride<FootballPatchV2>,
    pub mutators: OptionalOverride<WorldMutatorsInput>,
    pub boss_battle: OptionalOverride<BossBattlePatchV2>,
    pub boss_evolution: OptionalOverride<BossEvolutionPatchV2>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorldRules {
    pub time_scale: Option<f32>,
    pub teammates_as_enemies: Option<bool>,
    pub friendly_fire_scale: Option<f32>,
    pub inferno_damage: Option<f32>,
    pub bounce: Option<f32>,
    pub shoot_dropped_grenades: Option<bool>,
    pub drop_weapons: Option<bool>,
    pub drop_grenades: Option<bool>,
    pub self_damage: Option<SelfDamage>,
    pub player_ground_as_world: bool,
    pub trampoline: Option<TrampolineSettings>,
    pub reload_sync: bool,
    pub team_names: Option<TeamNamesSettings>,

    pub no_spread: Option<bool>,
    pub friction: Option<f32>,
    pub ground_acceleration: Option<f32>,
    pub ground_reverse: Option<f32>,
    pub bunnyhop_convar: Option<BunnyhopConvarPolicy>,
    pub taser_charge: Option<f32>,
    pub view_punch_decay: Option<f32>,
    pub teamid_overhead: Option<bool>,
    pub random_spawn: Option<RandomSpawnWorld>,

    pub win_condition: WinCondition,
    pub bomb: Option<BombSettingsV2>,
    pub block_c4_plant: bool,
    pub c4_count: Option<u8>,
    pub c4_buy: bool,
    pub buy_time: Option<f32>,
    pub buy_limit: Option<u32>,
    pub round_money_floor: Option<u32>,
    pub buy_access: Option<TeamFilter>,
    pub buy_anywhere: Option<TeamFilter>,
    pub round_respawn: RoundRespawn,
    pub round_bgm_cue: Option<String>,

    pub ordinary_chickens: bool,
    pub chicken_eating: Option<bool>,
    pub world_scale: WorldScaleV2,
    pub periodic_speed: Option<PeriodicSettingV2>,
    pub periodic_gravity: Option<PeriodicSettingV2>,
    pub hegrenade_impulse: Option<HeGrenadeImpulseSettings>,
    pub proximity_fuse: Option<ProximityFuseSettings>,
    pub grenade_guidance: Option<GrenadeGuidanceSettings>,
    pub random_grenade_fuse: Option<RandomGrenadeFuseSettings>,
    pub grenade_rain: Option<GrenadeRainSettings>,
    pub death_explosion: Option<DeathExplosionV2>,

    pub football: Option<FootballSettingsV2>,
    pub mutators: Option<WorldMutatorsSettings>,
    pub boss_battle: Option<BossBattleSettingsV2>,
    pub boss_evolution: Option<BossEvolutionSettingsV2>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct WorldPresetInput {
    pub tags: Vec<String>,
    pub mutator_key: Option<MutatorKey>,
    #[serde(default = "default_one_u32")]
    pub weight: u32,
    pub name: Option<String>,
    pub name_key: Option<String>,
    pub description: Option<String>,
    pub description_key: Option<String>,
    pub friction: Option<DrawValue<f32>>,
    pub ground_acceleration: Option<DrawValue<f32>>,
    pub time_scale: Option<DrawValue<f32>>,
    pub bounce: Option<DrawValue<f32>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorldPreset {
    pub id: String,
    pub tags: Vec<String>,
    pub mutator_key: Option<MutatorKey>,
    pub weight: u32,
    pub name: Option<String>,
    pub name_key: Option<String>,
    pub description: Option<String>,
    pub description_key: Option<String>,
    pub friction: Option<DrawValue<f32>>,
    pub ground_acceleration: Option<DrawValue<f32>>,
    pub time_scale: Option<DrawValue<f32>>,
    pub bounce: Option<DrawValue<f32>>,
}

const fn default_one_f32() -> f32 {
    1.0
}
const fn default_one_u32() -> u32 {
    1
}

impl WorldPresetInput {
    pub fn resolve(self, id: String, owner: &str) -> Result<WorldPreset, String> {
        if let Some(ref name) = self.name {
            validate_one_line(name, owner, "world_preset.name")?;
        }
        if let Some(ref name_key) = self.name_key {
            validate_one_line(name_key, owner, "world_preset.name_key")?;
        }
        if let Some(ref desc) = self.description {
            validate_one_line(desc, owner, "world_preset.description")?;
        }
        if let Some(ref desc_key) = self.description_key {
            validate_one_line(desc_key, owner, "world_preset.description_key")?;
        }
        if let Some(ref k) = self.mutator_key
            && !matches!(k, MutatorKey::Friction | MutatorKey::GroundAcceleration)
        {
            return Err(format!("{owner}.mutator_key on world_preset can only be friction or ground_acceleration"));
        }
        if let Some(ref f) = self.friction {
            f.validate(&format!("{owner}.friction"), Some(0.0), None, false)?;
        }
        if let Some(ref a) = self.ground_acceleration {
            a.validate(&format!("{owner}.ground_acceleration"), Some(0.0), None, false)?;
        }
        if let Some(ref t) = self.time_scale {
            t.validate(&format!("{owner}.time_scale"), None, None, true)?;
        }
        if let Some(ref b) = self.bounce {
            b.validate(&format!("{owner}.bounce"), None, None, false)?;
        }
        Ok(WorldPreset {
            id,
            tags: self.tags,
            mutator_key: self.mutator_key,
            weight: self.weight,
            name: self.name,
            name_key: self.name_key,
            description: self.description,
            description_key: self.description_key,
            friction: self.friction,
            ground_acceleration: self.ground_acceleration,
            time_scale: self.time_scale,
            bounce: self.bounce,
        })
    }
}

pub fn resolve_world_rules(
    defaults: Option<&WorldRulesPatch>,
    mode: &WorldRulesPatch,
    groups: &BTreeMap<String, Vec<String>>,
    presets: &BTreeMap<String, super::pack::Preset>,
    raw_presets: &BTreeMap<String, super::pack::PresetNode>,
    world_presets: &BTreeMap<String, WorldPreset>,
    owner: &str,
) -> Result<WorldRules, String> {
    let merge_ovr = |d: OptionalOverride<f32>, m: OptionalOverride<f32>| -> Option<f32> { m.apply(d.apply(None)) };
    let empty_defaults = WorldRulesPatch::default();
    let d = defaults.unwrap_or(&empty_defaults);

    let time_scale = merge_ovr(d.time_scale, mode.time_scale);
    if time_scale.is_some_and(|v| !v.is_finite() || v <= 0.0) {
        return Err(format!("{owner}.world.time_scale must be finite and positive"));
    }
    let teammates_as_enemies = mode.teammates_as_enemies.apply(d.teammates_as_enemies.apply(None));
    let friendly_fire_scale = merge_ovr(d.friendly_fire_scale, mode.friendly_fire_scale);
    if friendly_fire_scale.is_some_and(|v| !v.is_finite() || v < 0.0) {
        return Err(format!("{owner}.world.friendly_fire_scale must be finite and >= 0"));
    }
    let inferno_damage = merge_ovr(d.inferno_damage, mode.inferno_damage);
    if inferno_damage.is_some_and(|v| !v.is_finite() || v < 0.0) {
        return Err(format!("{owner}.world.inferno_damage must be finite and >= 0"));
    }
    let bounce = merge_ovr(d.bounce, mode.bounce);
    if bounce.is_some_and(|v| !v.is_finite()) {
        return Err(format!("{owner}.world.bounce must be finite"));
    }
    let shoot_dropped_grenades = mode.shoot_dropped_grenades.apply(d.shoot_dropped_grenades.apply(None));
    let drop_weapons = mode.drop_weapons.apply(d.drop_weapons.apply(None));
    let drop_grenades = mode.drop_grenades.apply(d.drop_grenades.apply(None));
    let self_damage = mode
        .self_damage
        .apply(d.self_damage.apply(None))
        .map(|s| match s {
            SelfDamage::MissPenalty => Ok(SelfDamage::MissPenalty),
            SelfDamage::Native { amount } => {
                if !amount.is_finite() || amount < 0.0 {
                    Err(format!("{owner}.world.self_damage.amount must be finite and >= 0"))
                } else {
                    Ok(SelfDamage::Native { amount })
                }
            }
        })
        .transpose()?;

    let player_ground_as_world = mode.player_ground_as_world.or(d.player_ground_as_world).unwrap_or(false);
    let trampoline = mode.trampoline.apply(d.trampoline.apply(None));
    if let Some(t) = trampoline
        && (!t.launch_velocity_z.is_finite() || !t.radius.is_finite() || t.radius <= 0.0 || !t.half_height.is_finite() || t.half_height <= 0.0)
    {
        return Err(format!("{owner}.world.trampoline: radius and half_height must be > 0"));
    }
    let reload_sync = mode.reload_sync.or(d.reload_sync).unwrap_or(false);
    let team_names = resolve_team_names(&d.team_names, &mode.team_names, owner)?;

    let no_spread = mode.no_spread.apply(d.no_spread.apply(None));
    let friction = merge_ovr(d.friction, mode.friction);
    if friction.is_some_and(|v| !v.is_finite() || v < 0.0) {
        return Err(format!("{owner}.world.friction must be finite and >= 0"));
    }
    let ground_acceleration = merge_ovr(d.ground_acceleration, mode.ground_acceleration);
    if ground_acceleration.is_some_and(|v| !v.is_finite() || v < 0.0) {
        return Err(format!("{owner}.world.ground_acceleration must be finite and >= 0"));
    }
    let ground_reverse = merge_ovr(d.ground_reverse, mode.ground_reverse);
    if ground_reverse.is_some_and(|v| !v.is_finite() || v <= 0.0) {
        return Err(format!("{owner}.world.ground_reverse must be finite and > 0"));
    }
    if ground_reverse.is_some() && ground_acceleration.is_some_and(|a| a != 0.0) {
        return Err(format!("{owner}.world.ground_reverse requires ground_acceleration unset or 0"));
    }

    let resolve_bhop = |p: BunnyhopConvarPatch| -> Option<BunnyhopConvarPolicy> {
        match p {
            BunnyhopConvarPatch::Unset | BunnyhopConvarPatch::Unmanaged => None,
            BunnyhopConvarPatch::DisableCore => Some(BunnyhopConvarPolicy::DisableCore),
            BunnyhopConvarPatch::Enabled(s) => Some(BunnyhopConvarPolicy::Enabled(s)),
        }
    };
    let bunnyhop_convar = match mode.bunnyhop_convar {
        BunnyhopConvarPatch::Unset => resolve_bhop(d.bunnyhop_convar),
        other => resolve_bhop(other),
    };

    let taser_charge = merge_ovr(d.taser_charge, mode.taser_charge);
    if taser_charge.is_some_and(|v| !v.is_finite() || v < 0.0) {
        return Err(format!("{owner}.world.taser_charge must be finite and >= 0"));
    }
    let view_punch_decay = merge_ovr(d.view_punch_decay, mode.view_punch_decay);
    if view_punch_decay.is_some_and(|v| !v.is_finite() || v < 0.0) {
        return Err(format!("{owner}.world.view_punch_decay must be finite and >= 0"));
    }
    let teamid_overhead = mode.teamid_overhead.apply(d.teamid_overhead.apply(None));
    let random_spawn = mode.random_spawn.apply(d.random_spawn.apply(None));

    let win_condition = mode.win_condition.or(d.win_condition).unwrap_or_default();
    let bomb = resolve_bomb(&d.bomb, &mode.bomb, owner)?;

    let block_c4_plant = mode.block_c4_plant.or(d.block_c4_plant).unwrap_or(false);
    let c4_count = mode.c4_count.apply(d.c4_count.apply(None));
    let c4_buy = mode.c4_buy.or(d.c4_buy).unwrap_or(false);
    let buy_time = merge_ovr(d.buy_time, mode.buy_time);
    if buy_time.is_some_and(|v| !v.is_finite() || v < 0.0) {
        return Err(format!("{owner}.world.buy_time must be finite and >= 0"));
    }
    let buy_limit = mode.buy_limit.apply(d.buy_limit.apply(None));
    let round_money_floor = mode.round_money_floor.apply(d.round_money_floor.apply(None));
    let buy_access = mode.buy_access.apply(d.buy_access.apply(None));
    let buy_anywhere = mode.buy_anywhere.apply(d.buy_anywhere.apply(None));
    let round_respawn = mode.round_respawn.or(d.round_respawn).unwrap_or_default();
    let round_bgm_cue = mode.round_bgm_cue.clone().apply(d.round_bgm_cue.clone().apply(None));
    if let Some(ref cue) = round_bgm_cue {
        validate_cue(cue, "funrounds.flavor.", &format!("{owner}.world.round_bgm_cue"))?;
    }

    let ordinary_chickens = mode.ordinary_chickens.or(d.ordinary_chickens).unwrap_or(false);
    let chicken_eating = mode.chicken_eating.apply(d.chicken_eating.apply(None));

    let world_scale = {
        let base_ws = d.world_scale.clone().apply(None).unwrap_or_default();
        let top_ws = mode.world_scale.clone();
        match top_ws {
            OptionalOverride::Clear => WorldScaleV2::default(),
            OptionalOverride::Unset => resolve_ws_leaves(&base_ws, &WorldScalePatch::default(), owner)?,
            OptionalOverride::Value(patch) => resolve_ws_leaves(&base_ws, &patch, owner)?,
        }
    };

    let periodic_speed = mode.periodic_speed.clone().apply(d.periodic_speed.clone().apply(None));
    if let Some(ref ps) = periodic_speed {
        if !ps.interval_seconds.is_finite() || ps.interval_seconds <= 0.0 {
            return Err(format!("{owner}.world.periodic_speed.interval_seconds must be > 0"));
        }
        ps.draw.validate(&format!("{owner}.world.periodic_speed.draw"), None, None, true)?;
    }
    let periodic_gravity = mode.periodic_gravity.clone().apply(d.periodic_gravity.clone().apply(None));
    if let Some(ref pg) = periodic_gravity {
        if !pg.interval_seconds.is_finite() || pg.interval_seconds <= 0.0 {
            return Err(format!("{owner}.world.periodic_gravity.interval_seconds must be > 0"));
        }
        pg.draw.validate(&format!("{owner}.world.periodic_gravity.draw"), None, None, true)?;
    }

    let hegrenade_impulse = mode
        .hegrenade_impulse
        .apply(d.hegrenade_impulse.apply(None))
        .map(|s| {
            s.validate().map_err(|e| format!("{owner}.world.hegrenade_impulse: {e}"))?;
            Ok::<_, String>(s)
        })
        .transpose()?;

    let proximity_fuse = mode
        .proximity_fuse
        .clone()
        .apply(d.proximity_fuse.clone().apply(None))
        .map(|s| {
            s.validate().map_err(|e| format!("{owner}.world.proximity_fuse: {e}"))?;
            Ok::<_, String>(s)
        })
        .transpose()?;

    let grenade_guidance = mode
        .grenade_guidance
        .apply(d.grenade_guidance.apply(None))
        .map(|s| {
            s.validate().map_err(|e| format!("{owner}.world.grenade_guidance: {e}"))?;
            Ok::<_, String>(s)
        })
        .transpose()?;

    let random_grenade_fuse = mode.random_grenade_fuse.clone().apply(d.random_grenade_fuse.clone().apply(None));
    if let Some(ref rgf) = random_grenade_fuse {
        rgf.validate().map_err(|e| format!("{owner}.world.random_grenade_fuse: {e}"))?;
    }

    let grenade_rain = mode
        .grenade_rain
        .apply(d.grenade_rain.apply(None))
        .map(|s| {
            s.validate().map_err(|e| format!("{owner}.world.grenade_rain: {e}"))?;
            Ok::<_, String>(s)
        })
        .transpose()?;

    let death_explosion = mode.death_explosion.apply(d.death_explosion.apply(None)).filter(|de| de.enabled());
    if let Some(de) = death_explosion {
        de.blast.validate(&format!("{owner}.world.death_explosion.blast"))?;
    }

    let football = resolve_football(&d.football, &mode.football, owner)?;

    let mutators = mode
        .mutators
        .clone()
        .apply(d.mutators.clone().apply(None))
        .map(|mut_in| {
            if !mut_in.chance.is_finite() || !(0.0..=1.0).contains(&mut_in.chance) || mut_in.count == 0 {
                return Err(format!("{owner}.world.mutators: invalid chance or count"));
            }
            let entries = mut_in
                .entries
                .into_iter()
                .map(|entry| match entry {
                    MutatorEntryRefInput::WorldPreset(WorldPresetRefInput { world_preset }) => {
                        if !world_presets.contains_key(&world_preset) {
                            return Err(format!("{owner}.world.mutators: unknown world_preset '{world_preset}'"));
                        }
                        Ok(MutatorEntryRef::WorldPreset(world_preset))
                    }
                    MutatorEntryRefInput::StringRef(s) => {
                        if let Some(tag) = s.strip_prefix("tag:") {
                            if tag.trim().is_empty() {
                                return Err(format!("{owner}.world.mutators: empty tag reference"));
                            }
                            Ok(MutatorEntryRef::Tag(tag.to_owned()))
                        } else {
                            let id = s.strip_prefix("preset:").unwrap_or(&s);
                            if !presets.contains_key(id) {
                                return Err(format!("{owner}.world.mutators: unknown preset '{id}'"));
                            }
                            Ok(MutatorEntryRef::Preset(id.to_owned()))
                        }
                    }
                })
                .collect::<Result<Vec<_>, _>>()?;
            if entries.is_empty() {
                return Err(format!("{owner}.world.mutators.entries must not be empty"));
            }
            Ok(WorldMutatorsSettings {
                chance: mut_in.chance,
                count: mut_in.count,
                entries,
                exclude_presets: mut_in.exclude_presets,
                exclude_tags: mut_in.exclude_tags,
            })
        })
        .transpose()?;

    let boss_battle = resolve_boss_battle(&d.boss_battle, &mode.boss_battle, groups, presets, raw_presets, owner)?;
    let boss_evolution = resolve_boss_evolution(&d.boss_evolution, &mode.boss_evolution, groups, presets, raw_presets, owner)?;

    Ok(WorldRules {
        time_scale,
        teammates_as_enemies,
        friendly_fire_scale,
        inferno_damage,
        bounce,
        shoot_dropped_grenades,
        drop_weapons,
        drop_grenades,
        self_damage,
        player_ground_as_world,
        trampoline,
        reload_sync,
        team_names,
        no_spread,
        friction,
        ground_acceleration,
        ground_reverse,
        bunnyhop_convar,
        taser_charge,
        view_punch_decay,
        teamid_overhead,
        random_spawn,
        win_condition,
        bomb,
        block_c4_plant,
        c4_count,
        c4_buy,
        buy_time,
        buy_limit,
        round_money_floor,
        buy_access,
        buy_anywhere,
        round_respawn,
        round_bgm_cue,
        ordinary_chickens,
        chicken_eating,
        world_scale,
        periodic_speed,
        periodic_gravity,
        hegrenade_impulse,
        proximity_fuse,
        grenade_guidance,
        random_grenade_fuse,
        grenade_rain,
        death_explosion,
        football,
        mutators,
        boss_battle,
        boss_evolution,
    })
}

fn health_growth_invalid(g: &BossKillGrowthSettings) -> bool {
    !g.health_multiplier.is_finite()
        || g.health_multiplier <= 0.0
        || !g.armor_multiplier.is_finite()
        || g.armor_multiplier <= 0.0
        || g.health_floor_result < 1
        || g.armor_floor_result < 0
}

fn resolve_team_names(
    d: &OptionalOverride<TeamNamesPatch>,
    mode: &OptionalOverride<TeamNamesPatch>,
    owner: &str,
) -> Result<Option<TeamNamesSettings>, String> {
    let base_patch = match d {
        OptionalOverride::Unset | OptionalOverride::Clear => None,
        OptionalOverride::Value(p) => Some(p),
    };
    let merged = match mode {
        OptionalOverride::Clear => return Ok(None),
        OptionalOverride::Unset => match base_patch {
            None => return Ok(None),
            Some(b) => TeamNamesSettings {
                t: b.t.clone().apply(None),
                ct: b.ct.clone().apply(None),
            },
        },
        OptionalOverride::Value(m) => {
            let (bt, bct) = match base_patch {
                Some(b) => (b.t.clone().apply(None), b.ct.clone().apply(None)),
                None => (None, None),
            };
            TeamNamesSettings {
                t: m.t.clone().apply(bt),
                ct: m.ct.clone().apply(bct),
            }
        }
    };
    if let Some(ref name) = merged.t {
        validate_one_line(name, owner, "world.team_names.t")?;
    }
    if let Some(ref name) = merged.ct {
        validate_one_line(name, owner, "world.team_names.ct")?;
    }
    Ok((merged.t.is_some() || merged.ct.is_some()).then_some(merged))
}

fn resolve_bomb(d: &OptionalOverride<BombPatchV2>, mode: &OptionalOverride<BombPatchV2>, owner: &str) -> Result<Option<BombSettingsV2>, String> {
    let base = match d {
        OptionalOverride::Unset | OptionalOverride::Clear => None,
        OptionalOverride::Value(p) => Some(p),
    };
    let (base, top) = match mode {
        OptionalOverride::Clear => return Ok(None),
        OptionalOverride::Unset => match base {
            None => return Ok(None),
            Some(b) => (None, b),
        },
        OptionalOverride::Value(m) => {
            let same_kind = base.is_some_and(|b| m.kind.is_none() || b.kind.is_none() || m.kind == b.kind);
            (base.filter(|_| same_kind), m)
        }
    };
    let kind = top
        .kind
        .or_else(|| base.and_then(|b| b.kind))
        .ok_or_else(|| format!("{owner}.world.bomb.kind is required"))?;
    let plant_time = top
        .plant_time
        .clone()
        .or_else(|| base.and_then(|b| b.plant_time.clone()))
        .unwrap_or_else(default_plant_time);
    let explode_time = top
        .explode_time
        .or_else(|| base.and_then(|b| b.explode_time))
        .unwrap_or_else(default_explode_time);
    let defuse_kit_time = top
        .defuse_kit_time
        .or_else(|| base.and_then(|b| b.defuse_kit_time))
        .unwrap_or_else(default_defuse_kit_time);
    let defuse_time = top
        .defuse_time
        .or_else(|| base.and_then(|b| b.defuse_time))
        .unwrap_or_else(default_defuse_time);
    let bounce = match (&top.bounce, base.map(|b| &b.bounce)) {
        (BoolOrStruct::Clear, _) => BoolOrStruct::Clear,
        (BoolOrStruct::Unset, Some(BoolOrStruct::Value(bp))) => {
            let def = BombBounceSettings::default();
            BoolOrStruct::Value(BombBounceSettings {
                interval_seconds: bp.interval_seconds.unwrap_or(def.interval_seconds),
                horizontal_speed: bp.horizontal_speed.unwrap_or(def.horizontal_speed),
                vertical_speed: bp.vertical_speed.unwrap_or(def.vertical_speed),
            })
        }
        (BoolOrStruct::Unset, Some(BoolOrStruct::Clear)) => BoolOrStruct::Clear,
        (BoolOrStruct::Unset, _) => BoolOrStruct::Unset,
        (BoolOrStruct::Value(tp), base_bounce) => {
            let base_p = match base_bounce {
                Some(BoolOrStruct::Value(bp)) => Some(bp),
                _ => None,
            };
            let def = BombBounceSettings::default();
            BoolOrStruct::Value(BombBounceSettings {
                interval_seconds: tp
                    .interval_seconds
                    .or_else(|| base_p.and_then(|b| b.interval_seconds))
                    .unwrap_or(def.interval_seconds),
                horizontal_speed: tp
                    .horizontal_speed
                    .or_else(|| base_p.and_then(|b| b.horizontal_speed))
                    .unwrap_or(def.horizontal_speed),
                vertical_speed: tp
                    .vertical_speed
                    .or_else(|| base_p.and_then(|b| b.vertical_speed))
                    .unwrap_or(def.vertical_speed),
            })
        }
    };
    let mb_default = BombMobileBlastSettings::default();
    let base_mb = base.and_then(|b| b.mobile_blast);
    let top_mb = top.mobile_blast;
    let mobile_blast = BombMobileBlastSettings {
        damage: top_mb
            .and_then(|p| p.damage)
            .or_else(|| base_mb.and_then(|p| p.damage))
            .unwrap_or(mb_default.damage),
        radius: top_mb
            .and_then(|p| p.radius)
            .or_else(|| base_mb.and_then(|p| p.radius))
            .unwrap_or(mb_default.radius),
    };
    let quick_defuse_no_kit_chance = top
        .quick_defuse_no_kit_chance
        .or_else(|| base.and_then(|b| b.quick_defuse_no_kit_chance))
        .unwrap_or_else(default_no_kit_chance);
    let base_cc = base.map(|b| b.carrier_chicken).unwrap_or_default().apply(None);
    let merged_cc_patch = top.carrier_chicken.apply(base_cc);
    let carrier_chicken = match merged_cc_patch {
        None => None,
        Some(tp) => {
            let bp = match top.carrier_chicken {
                OptionalOverride::Value(_) => base_cc,
                _ => None,
            };
            let on_carrier_death = tp
                .on_carrier_death
                .or_else(|| bp.and_then(|b| b.on_carrier_death))
                .ok_or_else(|| format!("{owner}.world.bomb.carrier_chicken.on_carrier_death is required"))?;
            Some(CarrierChickenSettingsV2 {
                on_carrier_death,
                blast_damage: tp
                    .blast_damage
                    .or_else(|| bp.and_then(|b| b.blast_damage))
                    .unwrap_or_else(default_carrier_blast_damage),
                blast_radius: tp
                    .blast_radius
                    .or_else(|| bp.and_then(|b| b.blast_radius))
                    .unwrap_or_else(default_carrier_blast_radius),
            })
        }
    };

    plant_time.validate(&format!("{owner}.world.bomb.plant_time"), Some(0.0), None, false)?;
    if [explode_time, defuse_kit_time, defuse_time].iter().any(|v| !v.is_finite() || *v < 0.0) {
        return Err(format!("{owner}.world.bomb times must be finite and >= 0"));
    }
    if !mobile_blast.damage.is_finite()
        || mobile_blast.damage < 0.0
        || !mobile_blast.radius.is_finite()
        || mobile_blast.radius < 0.0
        || !quick_defuse_no_kit_chance.is_finite()
        || !(0.0..=1.0).contains(&quick_defuse_no_kit_chance)
    {
        return Err(format!("{owner}.world.bomb: invalid mobile_blast or quick_defuse_no_kit_chance"));
    }
    if let BoolOrStruct::Value(ref bnc) = bounce
        && (!bnc.interval_seconds.is_finite()
            || bnc.interval_seconds <= 0.0
            || !bnc.horizontal_speed.is_finite()
            || bnc.horizontal_speed < 0.0
            || bnc.vertical_speed[0] > bnc.vertical_speed[1])
    {
        return Err(format!("{owner}.world.bomb.bounce: invalid parameters"));
    }
    if let Some(carrier) = carrier_chicken
        && (kind != crate::BombKind::Native
            || !carrier.on_carrier_death.has_outcome()
            || !carrier.blast_damage.is_finite()
            || carrier.blast_damage < 0.0
            || !carrier.blast_radius.is_finite()
            || carrier.blast_radius < 0.0)
    {
        return Err(format!("{owner}.world.bomb.carrier_chicken requires kind=native and valid blast/outcome"));
    }

    Ok(Some(BombSettingsV2 {
        kind,
        plant_time,
        explode_time,
        defuse_kit_time,
        defuse_time,
        bounce,
        mobile_blast,
        quick_defuse_no_kit_chance,
        carrier_chicken,
    }))
}

fn resolve_football(
    d: &OptionalOverride<FootballPatchV2>,
    mode: &OptionalOverride<FootballPatchV2>,
    owner: &str,
) -> Result<Option<FootballSettingsV2>, String> {
    let base = match d {
        OptionalOverride::Unset | OptionalOverride::Clear => None,
        OptionalOverride::Value(p) => Some(p),
    };
    let (base, top) = match mode {
        OptionalOverride::Clear => return Ok(None),
        OptionalOverride::Unset => match base {
            None => return Ok(None),
            Some(b) => (None, b),
        },
        OptionalOverride::Value(m) => (base, m),
    };
    let base_auto = base.map(|b| b.auto).unwrap_or_default().apply(None);
    let carry_default = FootballCarrySettings::default();
    let base_carry = base.and_then(|b| b.carry);
    let top_carry = top.carry;
    let carry = FootballCarrySettings {
        hold_seconds: top_carry
            .and_then(|c| c.hold_seconds)
            .or_else(|| base_carry.and_then(|c| c.hold_seconds))
            .unwrap_or(carry_default.hold_seconds),
        cooldown_seconds: top_carry
            .and_then(|c| c.cooldown_seconds)
            .or_else(|| base_carry.and_then(|c| c.cooldown_seconds))
            .unwrap_or(carry_default.cooldown_seconds),
        use_range: top_carry
            .and_then(|c| c.use_range)
            .or_else(|| base_carry.and_then(|c| c.use_range))
            .unwrap_or(carry_default.use_range),
        aim_radius: top_carry
            .and_then(|c| c.aim_radius)
            .or_else(|| base_carry.and_then(|c| c.aim_radius))
            .unwrap_or(carry_default.aim_radius),
        carry_distance: top_carry
            .and_then(|c| c.carry_distance)
            .or_else(|| base_carry.and_then(|c| c.carry_distance))
            .unwrap_or(carry_default.carry_distance),
    };
    let fb_base = FootballSettings {
        reset_drop_height: top.reset_drop_height.or_else(|| base.and_then(|b| b.reset_drop_height)).unwrap_or(1024.0),
        goal_grace_seconds: top.goal_grace_seconds.or_else(|| base.and_then(|b| b.goal_grace_seconds)).unwrap_or(20.0),
        maps: top.maps.clone().or_else(|| base.and_then(|b| b.maps.clone())).unwrap_or_default(),
        auto: top.auto.apply(base_auto),
    };
    fb_base.validate().map_err(|e| format!("{owner}.world.football: {e}"))?;
    if !carry.hold_seconds.is_finite()
        || carry.hold_seconds <= 0.0
        || !carry.cooldown_seconds.is_finite()
        || carry.cooldown_seconds < 0.0
        || !carry.use_range.is_finite()
        || carry.use_range <= 0.0
        || !carry.aim_radius.is_finite()
        || carry.aim_radius < 0.0
        || !carry.carry_distance.is_finite()
        || carry.carry_distance <= 0.0
    {
        return Err(format!("{owner}.world.football.carry: invalid parameters"));
    }
    Ok(Some(FootballSettingsV2 { base: fb_base, carry }))
}

fn resolve_boss_battle(
    d: &OptionalOverride<BossBattlePatchV2>,
    mode: &OptionalOverride<BossBattlePatchV2>,
    groups: &BTreeMap<String, Vec<String>>,
    presets: &BTreeMap<String, super::pack::Preset>,
    raw_presets: &BTreeMap<String, super::pack::PresetNode>,
    owner: &str,
) -> Result<Option<BossBattleSettingsV2>, String> {
    let base = match d {
        OptionalOverride::Unset | OptionalOverride::Clear => None,
        OptionalOverride::Value(p) => Some(p),
    };
    let (base, top) = match mode {
        OptionalOverride::Clear => return Ok(None),
        OptionalOverride::Unset => match base {
            None => return Ok(None),
            Some(b) => (None, b),
        },
        OptionalOverride::Value(m) => (base, m),
    };
    let count = top.count.or_else(|| base.and_then(|b| b.count)).unwrap_or(1);
    let post_boss_outcome = top
        .post_boss_outcome
        .or_else(|| base.and_then(|b| b.post_boss_outcome))
        .unwrap_or(PostBossOutcome::Ffa);
    let boss_health_multiplier = top
        .boss_health_multiplier
        .or_else(|| base.and_then(|b| b.boss_health_multiplier))
        .unwrap_or(10.0);
    let boss_armor_multiplier = top
        .boss_armor_multiplier
        .or_else(|| base.and_then(|b| b.boss_armor_multiplier))
        .unwrap_or(4.0);
    let freeze_boss_during_prep = top
        .freeze_boss_during_prep
        .or_else(|| base.and_then(|b| b.freeze_boss_during_prep))
        .unwrap_or(true);
    let block_challenger_ff = top
        .block_challenger_ff
        .or_else(|| base.and_then(|b| b.block_challenger_ff))
        .unwrap_or(true);
    if count == 0
        || !boss_health_multiplier.is_finite()
        || boss_health_multiplier <= 0.0
        || !boss_armor_multiplier.is_finite()
        || boss_armor_multiplier < 0.0
    {
        return Err(format!("{owner}.world.boss_battle: invalid count or boss multipliers"));
    }
    let base_respawn = base
        .map(|b| b.ct_respawn)
        .unwrap_or_default()
        .try_map(|r| {
            r.validate(&format!("{owner}.world.boss_battle.ct_respawn"))?;
            Ok(r.to_v1())
        })?
        .apply(None);
    let ct_respawn = top
        .ct_respawn
        .try_map(|r| {
            r.validate(&format!("{owner}.world.boss_battle.ct_respawn"))?;
            Ok(r.to_v1())
        })?
        .apply(base_respawn);
    let pool_input = top
        .boss_pool
        .clone()
        .or_else(|| base.and_then(|b| b.boss_pool.clone()))
        .unwrap_or_default();
    let boss_pool = resolve_pool_entries(pool_input, groups, presets, raw_presets, &format!("{owner}.world.boss_battle.boss_pool"))?;
    Ok(Some(BossBattleSettingsV2 {
        count,
        post_boss_outcome,
        boss_pool,
        ct_respawn,
        boss_health_multiplier,
        boss_armor_multiplier,
        freeze_boss_during_prep,
        block_challenger_ff,
    }))
}

fn resolve_boss_evolution(
    d: &OptionalOverride<BossEvolutionPatchV2>,
    mode: &OptionalOverride<BossEvolutionPatchV2>,
    groups: &BTreeMap<String, Vec<String>>,
    presets: &BTreeMap<String, super::pack::Preset>,
    raw_presets: &BTreeMap<String, super::pack::PresetNode>,
    owner: &str,
) -> Result<Option<BossEvolutionSettingsV2>, String> {
    let base = match d {
        OptionalOverride::Unset | OptionalOverride::Clear => None,
        OptionalOverride::Value(p) => Some(p),
    };
    let (base, top) = match mode {
        OptionalOverride::Clear => return Ok(None),
        OptionalOverride::Unset => match base {
            None => return Ok(None),
            Some(b) => (None, b),
        },
        OptionalOverride::Value(m) => (base, m),
    };
    let threshold_hp = top.threshold_hp.or_else(|| base.and_then(|b| b.threshold_hp)).unwrap_or_default();
    let heal_interval_seconds = top
        .heal_interval_seconds
        .or_else(|| base.and_then(|b| b.heal_interval_seconds))
        .unwrap_or(crate::BOSS_EVOLUTION_INTERVAL);
    let incumbent_heal = top.incumbent_heal.or_else(|| base.and_then(|b| b.incumbent_heal)).unwrap_or(75);
    let challenger_heal = top.challenger_heal.or_else(|| base.and_then(|b| b.challenger_heal)).unwrap_or(50);
    let kg_default = BossKillGrowthSettings::default();
    let base_kg = base.and_then(|b| b.kill_growth);
    let top_kg = top.kill_growth;
    let kill_growth = BossKillGrowthSettings {
        health_floor_threshold: top_kg
            .and_then(|g| g.health_floor_threshold)
            .or_else(|| base_kg.and_then(|g| g.health_floor_threshold))
            .unwrap_or(kg_default.health_floor_threshold),
        health_floor_result: top_kg
            .and_then(|g| g.health_floor_result)
            .or_else(|| base_kg.and_then(|g| g.health_floor_result))
            .unwrap_or(kg_default.health_floor_result),
        health_bonus_before_mul: top_kg
            .and_then(|g| g.health_bonus_before_mul)
            .or_else(|| base_kg.and_then(|g| g.health_bonus_before_mul))
            .unwrap_or(kg_default.health_bonus_before_mul),
        health_multiplier: top_kg
            .and_then(|g| g.health_multiplier)
            .or_else(|| base_kg.and_then(|g| g.health_multiplier))
            .unwrap_or(kg_default.health_multiplier),
        armor_floor_threshold: top_kg
            .and_then(|g| g.armor_floor_threshold)
            .or_else(|| base_kg.and_then(|g| g.armor_floor_threshold))
            .unwrap_or(kg_default.armor_floor_threshold),
        armor_floor_result: top_kg
            .and_then(|g| g.armor_floor_result)
            .or_else(|| base_kg.and_then(|g| g.armor_floor_result))
            .unwrap_or(kg_default.armor_floor_result),
        armor_multiplier: top_kg
            .and_then(|g| g.armor_multiplier)
            .or_else(|| base_kg.and_then(|g| g.armor_multiplier))
            .unwrap_or(kg_default.armor_multiplier),
    };
    if !heal_interval_seconds.is_finite() || heal_interval_seconds <= 0.0 || health_growth_invalid(&kill_growth) {
        return Err(format!("{owner}.world.boss_evolution: invalid heal interval or kill_growth"));
    }
    let base_rd = base.map(|b| b.random_damage.clone()).unwrap_or_default().apply(None);
    let random_damage = top.random_damage.clone().apply(base_rd);
    if let Some(ref rd) = random_damage {
        rd.validate().map_err(|e| format!("{owner}.world.boss_evolution.random_damage: {e}"))?;
    }
    let pool_input = top
        .boss_pool
        .clone()
        .or_else(|| base.and_then(|b| b.boss_pool.clone()))
        .unwrap_or_default();
    let boss_pool = resolve_pool_entries(
        pool_input,
        groups,
        presets,
        raw_presets,
        &format!("{owner}.world.boss_evolution.boss_pool"),
    )?;
    Ok(Some(BossEvolutionSettingsV2 {
        threshold_hp,
        random_damage,
        heal_interval_seconds,
        incumbent_heal,
        challenger_heal,
        kill_growth,
        boss_pool,
    }))
}

fn resolve_ws_leaves(base: &WorldScalePatch, top: &WorldScalePatch, owner: &str) -> Result<WorldScaleV2, String> {
    let pick = |b: &OptionalOverride<DrawValue<f32>>, t: &OptionalOverride<DrawValue<f32>>, name: &str| -> Result<Option<DrawValue<f32>>, String> {
        let val = t.clone().apply(b.clone().apply(None));
        if let Some(ref dv) = val {
            dv.validate(&format!("{owner}.world.world_scale.{name}"), Some(0.5), Some(15.0), true)?;
        }
        Ok(val)
    };
    Ok(WorldScaleV2 {
        dropped_weapon: pick(&base.dropped_weapon, &top.dropped_weapon, "dropped_weapon")?,
        planted_c4: pick(&base.planted_c4, &top.planted_c4, "planted_c4")?,
        c4_chicken: pick(&base.c4_chicken, &top.c4_chicken, "c4_chicken")?,
    })
}

pub(crate) fn resolve_pool_entries(
    entries: Vec<PoolEntryInput>,
    groups: &BTreeMap<String, Vec<String>>,
    presets: &BTreeMap<String, super::pack::Preset>,
    raw_presets: &BTreeMap<String, super::pack::PresetNode>,
    owner: &str,
) -> Result<Vec<PoolEntry>, String> {
    let mut out = Vec::with_capacity(entries.len());
    for entry in entries {
        match entry {
            PoolEntryInput::Ref(r) => {
                if let Some(tag) = r.strip_prefix("tag:") {
                    if tag.trim().is_empty() {
                        return Err(format!("{owner}: empty tag reference"));
                    }
                    out.push(PoolEntry::Tag(tag.to_owned()));
                } else {
                    let id = r.strip_prefix("preset:").unwrap_or(&r);
                    if !presets.contains_key(id) {
                        return Err(format!("{owner}: unknown preset '{id}'"));
                    }
                    out.push(PoolEntry::Preset(id.to_owned()));
                }
            }
            PoolEntryInput::Inline(inline_entry) => {
                let pack = super::pack::resolve_inline_pack(*inline_entry.inline, groups, raw_presets, &[], owner)?;
                out.push(PoolEntry::Inline {
                    pack: Box::new(pack),
                    weight: inline_entry.weight,
                    tone: inline_entry.tone,
                    name: inline_entry.name,
                    name_key: inline_entry.name_key,
                    description: inline_entry.description,
                    description_key: inline_entry.description_key,
                });
            }
        }
    }
    Ok(out)
}
