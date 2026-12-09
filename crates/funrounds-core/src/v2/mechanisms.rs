// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::primitives::{BoolOrStruct, NullableOverride, OptionalOverride, RespawnTimingV2, resolve_healing_opt};
use crate::{
    AfterburnSettings, BigHeadSettings, ChickenAuraSettings, DontStopSettings, ExplosiveBulletsSettings, FriendlyFireHealKind,
    FriendlyFireHealSettings, GrappleSettings, GrenadeLauncher, HealthBand, HealthCurve, HealthDecay, HealthshotConfig, HotFloorSettings,
    KnifeBulletParry, LongFlashSettings, LowHpRampSettings, RegenerationSettings, WeaponChargeSettings,
};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::num::NonZeroU16;

use super::primitives::BlastSettings;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct ThrowingKnivesSettings {
    pub body_damage: f32,
    pub head_damage: f32,
    pub speed: f32,
    pub gravity: f32,
    pub elasticity: f32,
    pub lifetime_seconds: f32,
    pub inherit_velocity: bool,
    pub allow_self_hit: bool,
}

impl Default for ThrowingKnivesSettings {
    fn default() -> Self {
        Self {
            body_damage: crate::THROWING_KNIFE_BODY_DAMAGE,
            head_damage: crate::THROWING_KNIFE_HEAD_DAMAGE,
            speed: crate::THROWING_KNIFE_SPEED,
            gravity: crate::THROWING_KNIFE_GRAVITY,
            elasticity: crate::THROWING_KNIFE_ELASTICITY,
            lifetime_seconds: crate::THROWING_KNIFE_LIFETIME,
            inherit_velocity: true,
            allow_self_hit: true,
        }
    }
}

impl ThrowingKnivesSettings {
    pub fn fan_default() -> Self {
        Self {
            inherit_velocity: false,
            allow_self_hit: false,
            ..Self::default()
        }
    }

    pub fn validate(self, owner: &str) -> Result<(), String> {
        if !self.body_damage.is_finite()
            || self.body_damage < 0.0
            || !self.head_damage.is_finite()
            || self.head_damage < 0.0
            || !self.speed.is_finite()
            || self.speed <= 0.0
            || !self.gravity.is_finite()
            || self.gravity < 0.0
            || !self.elasticity.is_finite()
            || !(0.0..=1.0).contains(&self.elasticity)
            || !self.lifetime_seconds.is_finite()
            || self.lifetime_seconds <= 0.0
        {
            return Err(format!("{owner}: invalid throwing knife physics or damage bounds"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct KnifeFanPatch {
    pub body_damage: Option<f32>,
    pub head_damage: Option<f32>,
    pub speed: Option<f32>,
    pub gravity: Option<f32>,
    pub elasticity: Option<f32>,
    pub lifetime_seconds: Option<f32>,
    pub inherit_velocity: Option<bool>,
    pub allow_self_hit: Option<bool>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct KnifeFanInput {
    #[cfg_attr(feature = "schema", schemars(range(min = 1, max = 16)))]
    pub knives: u8,
    #[cfg_attr(feature = "schema", schemars(range(min = 0.0)))]
    pub cooldown_seconds: f32,
    #[serde(default = "default_auto_aim_range")]
    pub auto_aim_range: Option<f32>,
    #[serde(default)]
    pub knife: Option<KnifeFanPatch>,
}

const fn default_auto_aim_range() -> Option<f32> {
    Some(KnifeFanSettings::DEFAULT_AUTO_AIM_RANGE)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KnifeFanSettings {
    pub knives: u8,
    pub cooldown_seconds: f32,
    pub auto_aim_range: Option<f32>,
    pub knife: ThrowingKnivesSettings,
}

impl KnifeFanSettings {
    pub const DEFAULT_AUTO_AIM_RANGE: f32 = 256.0;
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct LifestealSettings {
    pub health_ratio: f32,
    pub armor_ratio: f32,
    pub max_health_cap: Option<u32>,
    pub grant_assaultsuit_on_armor_steal: bool,
}

impl Default for LifestealSettings {
    fn default() -> Self {
        Self {
            health_ratio: 1.0,
            armor_ratio: 1.0,
            max_health_cap: None,
            grant_assaultsuit_on_armor_steal: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct EnergyShieldSettings {
    pub damage_divisor: f32,
    pub overflow_damage: bool,
    pub recharge_interval_seconds: f32,
    pub recharge_amount: i32,
    pub permanent_break: bool,
    pub restore_health_on_recharge: bool,
}

impl Default for EnergyShieldSettings {
    fn default() -> Self {
        Self {
            damage_divisor: 1.5,
            overflow_damage: false,
            recharge_interval_seconds: 0.5,
            recharge_amount: 1,
            permanent_break: true,
            restore_health_on_recharge: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct DelayedDamageSettings {
    pub delay_seconds: f32,
    pub include_fall_damage: bool,
}

impl Default for DelayedDamageSettings {
    fn default() -> Self {
        Self {
            delay_seconds: 3.0,
            include_fall_damage: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct MedicalSmokeInput {
    pub radius: f32,
    pub interval_seconds: f64,
    pub heal: Option<i32>,
    pub heal_percent: Option<f32>,
    pub heal_enemies: bool,
}

impl Default for MedicalSmokeInput {
    fn default() -> Self {
        Self {
            radius: crate::regions::MEDICAL_SMOKE_RADIUS,
            interval_seconds: crate::regions::MEDICAL_SMOKE_INTERVAL_SECONDS,
            heal: None,
            heal_percent: None,
            heal_enemies: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MedicalSmokeSettings {
    pub radius: f32,
    pub interval_seconds: f64,
    pub heal: crate::HealingAmount,
    pub heal_enemies: bool,
}

impl Default for MedicalSmokeSettings {
    fn default() -> Self {
        Self {
            radius: crate::regions::MEDICAL_SMOKE_RADIUS,
            interval_seconds: crate::regions::MEDICAL_SMOKE_INTERVAL_SECONDS,
            heal: crate::HealingAmount::Fixed(crate::regions::MEDICAL_SMOKE_HEAL),
            heal_enemies: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DodgeballDamageSpec {
    Multiplier { damage_multiplier: f32 },
    Fixed { fixed_damage: f32 },
}

impl Default for DodgeballDamageSpec {
    fn default() -> Self {
        Self::Multiplier {
            damage_multiplier: crate::DODGEBALL_DAMAGE_MULTIPLIER,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct DodgeballInputV2 {
    pub damage_multiplier: Option<f32>,
    pub fixed_damage: Option<f32>,
    pub remove_on_world_hit: bool,
}

impl Default for DodgeballInputV2 {
    fn default() -> Self {
        Self {
            damage_multiplier: None,
            fixed_damage: None,
            remove_on_world_hit: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DodgeballSettings {
    pub damage: DodgeballDamageSpec,
    pub remove_on_world_hit: bool,
}

impl Default for DodgeballSettings {
    fn default() -> Self {
        Self {
            damage: DodgeballDamageSpec::default(),
            remove_on_world_hit: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct SuicideSettings {
    pub t_fuse_seconds: f32,
    pub ct_fuse_seconds: f32,
    pub speed_multiplier: f32,
    pub incoming_damage_multiplier: f32,
    pub disarm: bool,
    pub chain_detonate: bool,
    pub blast: BlastSettings,
}

impl Default for SuicideSettings {
    fn default() -> Self {
        Self {
            t_fuse_seconds: 5.0,
            ct_fuse_seconds: 0.0,
            speed_multiplier: 1.6,
            incoming_damage_multiplier: 5.0,
            disarm: true,
            chain_detonate: true,
            blast: BlastSettings::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct ChickenPoseSettings {
    pub run_speed: f32,
    pub walk_speed: f32,
    pub air_glide_max_fall_speed: f32,
    pub disable_strafe: bool,
    pub suppress_footsteps: bool,
    pub call_cooldown_seconds: f32,
}

impl Default for ChickenPoseSettings {
    fn default() -> Self {
        Self {
            run_speed: 102.0,
            walk_speed: 6.5,
            air_glide_max_fall_speed: 100.0,
            disable_strafe: true,
            suppress_footsteps: true,
            call_cooldown_seconds: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum DevourTrigger {
    Use,
    KnifeHit,
    #[default]
    Both,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DevourPoint {
    pub origin: [f32; 3],
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct DevourMapLayout {
    pub isolated_points: Vec<DevourPoint>,
    pub return_points: Vec<DevourPoint>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct DevourSettings {
    pub trigger: DevourTrigger,
    #[cfg_attr(feature = "schema", schemars(range(min = 16.0, max = 256.0)))]
    pub range_units: f32,
    #[cfg_attr(feature = "schema", schemars(range(min = 0.0)))]
    pub cooldown_seconds: f32,
    #[cfg_attr(feature = "schema", schemars(range(min = 1, max = 8)))]
    pub max_held: u8,
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::positive))]
    pub digest_seconds: f32,
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::positive))]
    pub last_enemy_max_seconds: f32,
    #[cfg_attr(feature = "schema", schemars(range(min = 0.0)))]
    pub release_immunity_seconds: f32,
    #[cfg_attr(feature = "schema", schemars(range(min = 0.2, max = 2.0)))]
    pub carrier_speed_multiplier: f32,
    #[cfg_attr(feature = "schema", schemars(range(min = 0.0, max = 0.5)))]
    pub carrier_scale_per_victim: f32,
    pub isolate_comms: bool,
    #[cfg_attr(feature = "schema", schemars(range(min = 0)))]
    pub heal_on_kill: i32,
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    pub heal_cap_hp: i32,
    pub map_layouts: BTreeMap<String, DevourMapLayout>,
}

impl Default for DevourSettings {
    fn default() -> Self {
        Self {
            trigger: DevourTrigger::Both,
            range_units: 72.0,
            cooldown_seconds: 15.0,
            max_held: 2,
            digest_seconds: 10.0,
            last_enemy_max_seconds: 4.0,
            release_immunity_seconds: 2.0,
            carrier_speed_multiplier: 0.85,
            carrier_scale_per_victim: 0.08,
            isolate_comms: true,
            heal_on_kill: 20,
            heal_cap_hp: 150,
            map_layouts: BTreeMap::new(),
        }
    }
}

impl DevourSettings {
    pub fn validate(&self, owner: &str) -> Result<(), String> {
        let valid_point = |point: DevourPoint| point.origin.into_iter().all(f32::is_finite);
        if !self.range_units.is_finite()
            || !(16.0..=256.0).contains(&self.range_units)
            || !self.cooldown_seconds.is_finite()
            || self.cooldown_seconds < 0.0
            || !(1..=8).contains(&self.max_held)
            || !self.digest_seconds.is_finite()
            || self.digest_seconds <= 0.0
            || !self.last_enemy_max_seconds.is_finite()
            || self.last_enemy_max_seconds <= 0.0
            || !self.release_immunity_seconds.is_finite()
            || self.release_immunity_seconds < 0.0
            || !self.carrier_speed_multiplier.is_finite()
            || !(0.2..=2.0).contains(&self.carrier_speed_multiplier)
            || !self.carrier_scale_per_victim.is_finite()
            || !(0.0..=0.5).contains(&self.carrier_scale_per_victim)
            || self.heal_on_kill < 0
            || self.heal_cap_hp < 1
        {
            return Err(format!("{owner}: invalid devour timing, range, capacity, or heal bounds"));
        }
        for (map, layout) in &self.map_layouts {
            if map.trim().is_empty()
                || !layout.isolated_points.iter().copied().all(valid_point)
                || !layout.return_points.iter().copied().all(valid_point)
            {
                return Err(format!("{owner}: invalid devour map_layouts coordinates for '{map}'"));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct NoScopeSettings {
    pub weapons: Vec<String>,
}

impl Default for NoScopeSettings {
    fn default() -> Self {
        Self {
            weapons: ["awp", "ssg08", "scar20", "g3sg1", "aug", "sg556"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct SelfPushSettingsV2 {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub forced: bool,
    #[serde(default = "default_one")]
    #[cfg_attr(feature = "schema", schemars(range(min = 0.0, max = 10.0)))]
    pub impulse_scale: f32,
    #[serde(default = "default_velocity_retention")]
    pub velocity_retention: f32,
    #[serde(default = "default_true")]
    pub suppress_when_crouched_or_walking: bool,
    #[serde(default)]
    pub weapon_impulses: Option<BTreeMap<String, f32>>,
}

impl Default for SelfPushSettingsV2 {
    fn default() -> Self {
        Self {
            enabled: true,
            forced: false,
            impulse_scale: 1.0,
            velocity_retention: 0.3,
            suppress_when_crouched_or_walking: true,
            weapon_impulses: None,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum SelfPushInputV2 {
    Bool(bool),
    Keyword(SelfPushForcedKeyword),
    Settings(SelfPushSettingsV2),
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SelfPushForcedKeyword {
    Forced,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct ChronoTeleportSettings {
    pub max_distance: f32,
    pub freeze_speed_divisor: f32,
}

impl Default for ChronoTeleportSettings {
    fn default() -> Self {
        Self {
            max_distance: 3000.0,
            freeze_speed_divisor: 300.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct ChronoStasisSettings {
    pub max_distance: f32,
    pub min_duration: f64,
    pub max_duration: f64,
    pub caster_speed_multiplier: f32,
    pub equal_health_seconds: f64,
    pub interrupt_freeze_seconds: f64,
}

impl Default for ChronoStasisSettings {
    fn default() -> Self {
        Self {
            max_distance: 3000.0,
            min_duration: 0.5,
            max_duration: 10.0,
            caster_speed_multiplier: 0.35,
            equal_health_seconds: 6.0,
            interrupt_freeze_seconds: 0.5,
        }
    }
}

impl ChronoStasisSettings {
    pub fn duration(self, target_hp: i32, caster_hp: i32) -> Option<f64> {
        (target_hp > 0 && caster_hp > 0)
            .then(|| (self.equal_health_seconds * f64::from(target_hp) / f64::from(caster_hp)).clamp(self.min_duration, self.max_duration))
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct ChronoInput {
    pub teleport: BoolOrStruct<ChronoTeleportSettings>,
    pub mode_switch: Option<bool>,
    pub stasis: OptionalOverride<ChronoStasisSettings>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ChronoSettings {
    pub teleport: Option<ChronoTeleportSettings>,
    pub mode_switch: bool,
    pub stasis: Option<ChronoStasisSettings>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct WoodBuildSettings {
    pub placements_per_round: NonZeroU16,
    #[serde(default = "default_wood_reach")]
    pub reach: f32,
    #[serde(default = "default_stage_health")]
    pub stage_health: [u32; 3],
    #[serde(default = "default_stage_interval")]
    pub stage_interval_seconds: f32,
}

const fn default_wood_reach() -> f32 {
    384.0
}
const fn default_stage_health() -> [u32; 3] {
    [42, 90, 150]
}
const fn default_stage_interval() -> f32 {
    0.40
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PotatoMineSettings {
    #[cfg_attr(feature = "schema", schemars(range(min = 0.0)))]
    pub arm_seconds: f32,
    #[serde(default)]
    pub trigger_teammates: bool,
    #[cfg_attr(feature = "schema", schemars(range(min = 1.0)))]
    pub radius: f32,
    #[cfg_attr(feature = "schema", schemars(range(min = 1.0)))]
    pub damage: f32,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct MoneyIncomeSettings {
    pub interval_seconds: f32,
    pub amount: u32,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct RegenerationInputV2 {
    pub delay_seconds: f32,
    pub interval_seconds: f32,
    pub heal: Option<i32>,
    pub heal_percent: Option<f32>,
}

impl Default for RegenerationInputV2 {
    fn default() -> Self {
        Self {
            delay_seconds: 5.0,
            interval_seconds: 1.0,
            heal: None,
            heal_percent: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct ChickenAuraInputV2 {
    pub radius: f32,
    pub interval_seconds: f32,
    pub heal: Option<i32>,
    pub heal_percent: Option<f32>,
}

impl Default for ChickenAuraInputV2 {
    fn default() -> Self {
        Self {
            radius: 200.0,
            interval_seconds: 1.0,
            heal: None,
            heal_percent: None,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct HealthCurveInputV2 {
    pub damage: bool,
    pub speed: bool,
    pub bands: Vec<HealthBand>,
    pub growth_step_percent: u32,
    pub high_damage: f32,
    pub high_speed: f32,
    pub damage_increment: f32,
    pub speed_increment: f32,
    pub damage_cap: f32,
    pub speed_cap: f32,
}

impl Default for HealthCurveInputV2 {
    fn default() -> Self {
        let d = HealthCurve::default();
        Self {
            damage: true,
            speed: true,
            bands: d.bands,
            growth_step_percent: d.growth_step_percent,
            high_damage: d.high_damage,
            high_speed: d.high_speed,
            damage_increment: d.damage_increment,
            speed_increment: d.speed_increment,
            damage_cap: d.damage_cap,
            speed_cap: d.speed_cap,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct HealthCurvePolicy {
    pub damage: bool,
    pub speed: bool,
    pub curve: HealthCurve,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AssistSmokePolicy {
    #[default]
    Block,
    Ignore,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AssistHiddenTargets {
    #[default]
    RespectVisibility,
    Reveal,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ViewMagnetKind {
    #[default]
    Cone,
    Omnidirectional,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ViewMagnetActivation {
    #[default]
    PrimaryAttack,
    WhileEquipped,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ViewMagnetCameraSync {
    #[default]
    Snap,
    Silent,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ViewMagnetTargetPart {
    Head,
    Chest,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum LosAutoDischargeSource {
    #[default]
    Crosshair,
    Assisted,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum LosAutoDischargeScope {
    #[default]
    Native,
    Require,
    AutoScope,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct ViewMagnetSettings {
    pub kind: ViewMagnetKind,
    pub activation: ViewMagnetActivation,
    pub camera_sync: ViewMagnetCameraSync,
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::positive, range(max = 360.0)))]
    pub fov_degrees: f32,
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::positive, range(max = 36000.0)))]
    pub max_turn_deg_per_second: Option<f32>,
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::positive, range(max = 32768.0)))]
    pub max_distance_u: f32,
    #[cfg_attr(feature = "schema", schemars(length(min = 1, max = 2)))]
    pub target_parts: Vec<ViewMagnetTargetPart>,
    pub recoil_compensation: bool,
    pub movement_fix: bool,
    pub smoke: AssistSmokePolicy,
    pub filter_protected: bool,
    pub hidden_targets: AssistHiddenTargets,
}

impl Default for ViewMagnetSettings {
    fn default() -> Self {
        Self {
            kind: ViewMagnetKind::Cone,
            activation: ViewMagnetActivation::PrimaryAttack,
            camera_sync: ViewMagnetCameraSync::Snap,
            fov_degrees: 20.0,
            max_turn_deg_per_second: None,
            max_distance_u: 8000.0,
            target_parts: vec![ViewMagnetTargetPart::Head, ViewMagnetTargetPart::Chest],
            recoil_compensation: true,
            movement_fix: true,
            smoke: AssistSmokePolicy::Block,
            filter_protected: true,
            hidden_targets: AssistHiddenTargets::RespectVisibility,
        }
    }
}

impl ViewMagnetSettings {
    pub fn validate(&self, owner: &str) -> Result<(), String> {
        let max_fov = match self.kind {
            ViewMagnetKind::Cone => 180.0,
            ViewMagnetKind::Omnidirectional => 360.0,
        };
        if !self.fov_degrees.is_finite() || self.fov_degrees <= 0.0 || self.fov_degrees > max_fov {
            return Err(format!("{owner}.fov_degrees must be in (0, {max_fov}]"));
        }
        if let Some(turn_rate) = self.max_turn_deg_per_second
            && (!turn_rate.is_finite() || turn_rate <= 0.0 || turn_rate > 36000.0)
        {
            return Err(format!("{owner}.max_turn_deg_per_second must be in (0, 36000]"));
        }
        if !self.max_distance_u.is_finite() || self.max_distance_u <= 0.0 || self.max_distance_u > 32768.0 {
            return Err(format!("{owner}.max_distance_u must be in (0, 32768]"));
        }
        if self.target_parts.is_empty() {
            return Err(format!("{owner}.target_parts must not be empty"));
        }
        for (i, part) in self.target_parts.iter().enumerate() {
            if self.target_parts[..i].contains(part) {
                return Err(format!("{owner}.target_parts must not contain duplicate entries"));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct LosAutoDischargeSettings {
    pub source: LosAutoDischargeSource,
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::positive, range(max = 32768.0)))]
    pub max_distance_u: f32,
    pub smoke: AssistSmokePolicy,
    pub scope: LosAutoDischargeScope,
    pub grounded_crouch: bool,
    pub filter_protected: bool,
    pub hidden_targets: AssistHiddenTargets,
}

impl Default for LosAutoDischargeSettings {
    fn default() -> Self {
        Self {
            source: LosAutoDischargeSource::Crosshair,
            max_distance_u: 8000.0,
            smoke: AssistSmokePolicy::Block,
            scope: LosAutoDischargeScope::Native,
            grounded_crouch: false,
            filter_protected: true,
            hidden_targets: AssistHiddenTargets::RespectVisibility,
        }
    }
}

impl LosAutoDischargeSettings {
    pub fn validate(&self, owner: &str) -> Result<(), String> {
        if !self.max_distance_u.is_finite() || self.max_distance_u <= 0.0 || self.max_distance_u > 32768.0 {
            return Err(format!("{owner}.max_distance_u must be in (0, 32768]"));
        }
        Ok(())
    }
}

const fn default_true() -> bool {
    true
}
const fn default_one() -> f32 {
    1.0
}
const fn default_velocity_retention() -> f32 {
    0.3
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct MechanismsPackInput {
    pub autostrafe: Option<bool>,
    pub auto_jump: Option<bool>,
    pub money_income: OptionalOverride<MoneyIncomeSettings>,
    pub medical_smoke: BoolOrStruct<MedicalSmokeInput>,
    pub healthshot: OptionalOverride<HealthshotConfig>,
    pub random_spawn: Option<bool>,
    pub respawn: OptionalOverride<RespawnTimingV2>,
    pub lifesteal: BoolOrStruct<LifestealSettings>,
    pub reflect_damage: OptionalOverride<f32>,
    pub first_hit_invulnerable: Option<bool>,
    pub energy_shield: BoolOrStruct<EnergyShieldSettings>,
    pub delayed_damage: BoolOrStruct<DelayedDamageSettings>,
    pub afterburn: OptionalOverride<AfterburnSettings>,
    pub regeneration: OptionalOverride<RegenerationInputV2>,
    pub chicken_aura: OptionalOverride<ChickenAuraInputV2>,
    pub health_curve: OptionalOverride<HealthCurveInputV2>,
    pub health_decay: OptionalOverride<HealthDecay>,
    pub low_hp_ramp: OptionalOverride<LowHpRampSettings>,
    pub dont_stop: OptionalOverride<DontStopSettings>,
    pub hot_floor: OptionalOverride<HotFloorSettings>,
    pub long_flash: OptionalOverride<LongFlashSettings>,
    pub big_head: OptionalOverride<BigHeadSettings>,
    pub no_scope: BoolOrStruct<NoScopeSettings>,
    pub no_team_flash: Option<bool>,
    pub teamkill_limit: OptionalOverride<u32>,
    pub silent_footsteps: Option<bool>,
    pub explosive_bullets: OptionalOverride<ExplosiveBulletsSettings>,
    pub friendly_fire_heal: OptionalOverride<FriendlyFireHealKind>,
    pub dodgeball: BoolOrStruct<DodgeballInputV2>,
    pub throwing_knives: BoolOrStruct<ThrowingKnivesSettings>,
    pub knife_fan: OptionalOverride<KnifeFanInput>,
    pub knife_bullet_parry: OptionalOverride<KnifeBulletParry>,
    pub weapon_charge: OptionalOverride<WeaponChargeSettings>,
    pub chrono: OptionalOverride<ChronoInput>,
    pub suicide: BoolOrStruct<SuicideSettings>,
    pub grapple: OptionalOverride<GrappleSettings>,
    pub wall_hang: Option<bool>,
    pub self_push: NullableOverride<SelfPushInputV2>,
    pub landing_bounce: OptionalOverride<f32>,
    pub wood_build: OptionalOverride<WoodBuildSettings>,
    pub potato_mine: OptionalOverride<PotatoMineSettings>,
    pub grenade_launcher: OptionalOverride<GrenadeLauncher>,
    pub chicken_pose: BoolOrStruct<ChickenPoseSettings>,
    pub devour: BoolOrStruct<DevourSettings>,
    pub view_magnet: BoolOrStruct<ViewMagnetSettings>,
    pub los_auto_discharge: BoolOrStruct<LosAutoDischargeSettings>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MechanismsLayer {
    pub autostrafe: Option<bool>,
    pub auto_jump: Option<bool>,
    pub money_income: OptionalOverride<MoneyIncomeSettings>,
    pub medical_smoke: OptionalOverride<MedicalSmokeSettings>,
    pub healthshot: OptionalOverride<HealthshotConfig>,
    pub random_spawn: Option<bool>,
    pub respawn: OptionalOverride<crate::RespawnTiming>,
    pub lifesteal: OptionalOverride<LifestealSettings>,
    pub reflect_damage: OptionalOverride<f32>,
    pub first_hit_invulnerable: Option<bool>,
    pub energy_shield: OptionalOverride<EnergyShieldSettings>,
    pub delayed_damage: OptionalOverride<DelayedDamageSettings>,
    pub afterburn: OptionalOverride<AfterburnSettings>,
    pub regeneration: OptionalOverride<RegenerationSettings>,
    pub chicken_aura: OptionalOverride<ChickenAuraSettings>,
    pub health_curve: OptionalOverride<HealthCurvePolicy>,
    pub health_decay: OptionalOverride<HealthDecay>,
    pub low_hp_ramp: OptionalOverride<LowHpRampSettings>,
    pub dont_stop: OptionalOverride<DontStopSettings>,
    pub hot_floor: OptionalOverride<HotFloorSettings>,
    pub long_flash: OptionalOverride<LongFlashSettings>,
    pub big_head: OptionalOverride<BigHeadSettings>,
    pub no_scope: OptionalOverride<NoScopeSettings>,
    pub no_team_flash: Option<bool>,
    pub teamkill_limit: OptionalOverride<u32>,
    pub silent_footsteps: Option<bool>,
    pub explosive_bullets: OptionalOverride<ExplosiveBulletsSettings>,
    pub friendly_fire_heal: OptionalOverride<FriendlyFireHealSettings>,
    pub dodgeball: OptionalOverride<DodgeballSettings>,
    pub throwing_knives: OptionalOverride<ThrowingKnivesSettings>,
    pub knife_fan: OptionalOverride<KnifeFanSettings>,
    pub knife_bullet_parry: OptionalOverride<KnifeBulletParry>,
    pub weapon_charge: OptionalOverride<WeaponChargeSettings>,
    pub chrono: OptionalOverride<ChronoSettings>,
    pub suicide: OptionalOverride<SuicideSettings>,
    pub grapple: OptionalOverride<GrappleSettings>,
    pub wall_hang: Option<bool>,
    pub self_push: OptionalOverride<SelfPushSettingsV2>,
    pub landing_bounce: OptionalOverride<f32>,
    pub wood_build: OptionalOverride<WoodBuildSettings>,
    pub potato_mine: OptionalOverride<PotatoMineSettings>,
    pub grenade_launcher: OptionalOverride<GrenadeLauncher>,
    pub chicken_pose: OptionalOverride<ChickenPoseSettings>,
    pub devour: OptionalOverride<DevourSettings>,
    pub view_magnet: OptionalOverride<ViewMagnetSettings>,
    pub los_auto_discharge: OptionalOverride<LosAutoDischargeSettings>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MechanismsPack {
    pub autostrafe: bool,
    pub auto_jump: bool,
    pub money_income: Option<MoneyIncomeSettings>,
    pub medical_smoke: Option<MedicalSmokeSettings>,
    pub healthshot: Option<HealthshotConfig>,
    pub random_spawn: bool,
    pub respawn: Option<crate::RespawnTiming>,
    pub lifesteal: Option<LifestealSettings>,
    pub reflect_damage: Option<f32>,
    pub first_hit_invulnerable: bool,
    pub energy_shield: Option<EnergyShieldSettings>,
    pub delayed_damage: Option<DelayedDamageSettings>,
    pub afterburn: Option<AfterburnSettings>,
    pub regeneration: Option<RegenerationSettings>,
    pub chicken_aura: Option<ChickenAuraSettings>,
    pub health_curve: Option<HealthCurvePolicy>,
    pub health_decay: Option<HealthDecay>,
    pub low_hp_ramp: Option<LowHpRampSettings>,
    pub dont_stop: Option<DontStopSettings>,
    pub hot_floor: Option<HotFloorSettings>,
    pub long_flash: Option<LongFlashSettings>,
    pub big_head: Option<BigHeadSettings>,
    pub no_scope: Option<NoScopeSettings>,
    pub no_team_flash: bool,
    pub teamkill_limit: Option<u32>,
    pub silent_footsteps: bool,
    pub explosive_bullets: Option<ExplosiveBulletsSettings>,
    pub friendly_fire_heal: Option<FriendlyFireHealSettings>,
    pub dodgeball: Option<DodgeballSettings>,
    pub throwing_knives: Option<ThrowingKnivesSettings>,
    pub knife_fan: Option<KnifeFanSettings>,
    pub knife_bullet_parry: Option<KnifeBulletParry>,
    pub weapon_charge: Option<WeaponChargeSettings>,
    pub chrono: Option<ChronoSettings>,
    pub suicide: Option<SuicideSettings>,
    pub grapple: Option<GrappleSettings>,
    pub wall_hang: bool,
    pub self_push: Option<SelfPushSettingsV2>,
    pub landing_bounce: Option<f32>,
    pub wood_build: Option<WoodBuildSettings>,
    pub potato_mine: Option<PotatoMineSettings>,
    pub grenade_launcher: Option<GrenadeLauncher>,
    pub chicken_pose: Option<ChickenPoseSettings>,
    pub devour: Option<DevourSettings>,
    pub view_magnet: Option<ViewMagnetSettings>,
    pub los_auto_discharge: Option<LosAutoDischargeSettings>,
}

impl MechanismsPackInput {
    pub fn resolve(self, owner: &str) -> Result<MechanismsLayer, String> {
        let money_income = self.money_income.try_map(|m| {
            if !m.interval_seconds.is_finite() || m.interval_seconds <= 0.0 || m.amount == 0 {
                Err(format!("{owner}.mechanisms.money_income requires positive interval_seconds and amount"))
            } else {
                Ok(m)
            }
        })?;
        let medical_smoke = match self.medical_smoke {
            BoolOrStruct::Unset => OptionalOverride::Unset,
            BoolOrStruct::Clear => OptionalOverride::Clear,
            BoolOrStruct::Value(m) => {
                if !m.radius.is_finite() || m.radius <= 0.0 || !m.interval_seconds.is_finite() || m.interval_seconds <= 0.0 {
                    return Err(format!("{owner}.mechanisms.medical_smoke requires positive radius and interval_seconds"));
                }
                let heal = resolve_healing_opt(m.heal, m.heal_percent, crate::HealingAmount::Fixed(crate::regions::MEDICAL_SMOKE_HEAL))
                    .map_err(|e| format!("{owner}.mechanisms.medical_smoke: {e}"))?;
                OptionalOverride::Value(MedicalSmokeSettings {
                    radius: m.radius,
                    interval_seconds: m.interval_seconds,
                    heal,
                    heal_enemies: m.heal_enemies,
                })
            }
        };
        let healthshot = self.healthshot.try_map(|h| {
            h.validate().map_err(|e| format!("{owner}.mechanisms.healthshot: {e}"))?;
            Ok(h)
        })?;
        let respawn = self.respawn.try_map(|r| {
            r.validate(&format!("{owner}.mechanisms.respawn"))?;
            Ok(r.to_v1())
        })?;
        let lifesteal = match self.lifesteal {
            BoolOrStruct::Unset => OptionalOverride::Unset,
            BoolOrStruct::Clear => OptionalOverride::Clear,
            BoolOrStruct::Value(l) => {
                if !l.health_ratio.is_finite()
                    || l.health_ratio < 0.0
                    || !l.armor_ratio.is_finite()
                    || l.armor_ratio < 0.0
                    || l.max_health_cap == Some(0)
                {
                    return Err(format!("{owner}.mechanisms.lifesteal: ratios must be >= 0 and max_health_cap > 0"));
                }
                OptionalOverride::Value(l)
            }
        };
        let reflect_damage = self.reflect_damage.try_map(|v| {
            if !v.is_finite() || v < 0.0 {
                Err(format!("{owner}.mechanisms.reflect_damage must be finite and >= 0"))
            } else {
                Ok(v)
            }
        })?;
        let energy_shield = match self.energy_shield {
            BoolOrStruct::Unset => OptionalOverride::Unset,
            BoolOrStruct::Clear => OptionalOverride::Clear,
            BoolOrStruct::Value(s) => {
                if !s.damage_divisor.is_finite()
                    || s.damage_divisor <= 0.0
                    || !s.recharge_interval_seconds.is_finite()
                    || s.recharge_interval_seconds <= 0.0
                    || s.recharge_amount < 0
                {
                    return Err(format!("{owner}.mechanisms.energy_shield: invalid shield parameters"));
                }
                OptionalOverride::Value(s)
            }
        };
        let delayed_damage = match self.delayed_damage {
            BoolOrStruct::Unset => OptionalOverride::Unset,
            BoolOrStruct::Clear => OptionalOverride::Clear,
            BoolOrStruct::Value(d) => {
                if !d.delay_seconds.is_finite() || d.delay_seconds <= 0.0 {
                    return Err(format!("{owner}.mechanisms.delayed_damage.delay_seconds must be positive"));
                }
                OptionalOverride::Value(d)
            }
        };
        let afterburn = self.afterburn.try_map(|s| {
            s.validate().map_err(|e| format!("{owner}.mechanisms.afterburn: {e}"))?;
            Ok(s)
        })?;
        let regeneration = self.regeneration.try_map(|r| {
            let s = RegenerationSettings {
                delay_seconds: r.delay_seconds,
                interval_seconds: r.interval_seconds,
                heal: resolve_healing_opt(r.heal, r.heal_percent, crate::HealingAmount::Fixed(2))
                    .map_err(|e| format!("{owner}.mechanisms.regeneration: {e}"))?,
            };
            s.validate().map_err(|e| format!("{owner}.mechanisms.regeneration: {e}"))?;
            Ok(s)
        })?;
        let chicken_aura = self.chicken_aura.try_map(|c| {
            let s = ChickenAuraSettings {
                radius: c.radius,
                interval_seconds: c.interval_seconds,
                heal: resolve_healing_opt(c.heal, c.heal_percent, crate::HealingAmount::Fixed(3))
                    .map_err(|e| format!("{owner}.mechanisms.chicken_aura: {e}"))?,
            };
            s.validate().map_err(|e| format!("{owner}.mechanisms.chicken_aura: {e}"))?;
            Ok(s)
        })?;
        let health_curve = self.health_curve.try_map(|hc| {
            let curve = HealthCurve {
                bands: hc.bands,
                growth_step_percent: hc.growth_step_percent,
                high_damage: hc.high_damage,
                high_speed: hc.high_speed,
                damage_increment: hc.damage_increment,
                speed_increment: hc.speed_increment,
                damage_cap: hc.damage_cap,
                speed_cap: hc.speed_cap,
            };
            curve.validate().map_err(|e| format!("{owner}.mechanisms.health_curve: {e}"))?;
            Ok(HealthCurvePolicy {
                damage: hc.damage,
                speed: hc.speed,
                curve,
            })
        })?;
        let health_decay = self.health_decay.try_map(|s| {
            s.validate().map_err(|e| format!("{owner}.mechanisms.health_decay: {e}"))?;
            Ok(s)
        })?;
        let low_hp_ramp = self.low_hp_ramp.try_map(|r| {
            if !r.max_speed.is_finite() || !(1.0..=10.0).contains(&r.max_speed) || !r.max_damage.is_finite() || !(1.0..=100.0).contains(&r.max_damage)
            {
                Err(format!(
                    "{owner}.mechanisms.low_hp_ramp bounds are max_speed in [1, 10], max_damage in [1, 100]"
                ))
            } else {
                Ok(r)
            }
        })?;
        let dont_stop = self.dont_stop.try_map(|s| {
            s.validate().map_err(|e| format!("{owner}.mechanisms.dont_stop: {e}"))?;
            Ok(s)
        })?;
        let hot_floor = self.hot_floor.try_map(|s| {
            s.validate().map_err(|e| format!("{owner}.mechanisms.hot_floor: {e}"))?;
            Ok(s)
        })?;
        let long_flash = self.long_flash.try_map(|s| {
            s.validate().map_err(|e| format!("{owner}.mechanisms.long_flash: {e}"))?;
            Ok(s)
        })?;
        let big_head = self.big_head.try_map(|s| {
            s.validate().map_err(|e| format!("{owner}.mechanisms.big_head: {e}"))?;
            Ok(s)
        })?;
        let no_scope = match self.no_scope {
            BoolOrStruct::Unset => OptionalOverride::Unset,
            BoolOrStruct::Clear => OptionalOverride::Clear,
            BoolOrStruct::Value(ns) => {
                if ns.weapons.is_empty() {
                    return Err(format!("{owner}.mechanisms.no_scope.weapons must not be empty"));
                }
                for item in &ns.weapons {
                    if !matches!(crate::weapon_slot(item), Some(crate::WeaponSlot::Primary | crate::WeaponSlot::Secondary)) {
                        return Err(format!("{owner}.mechanisms.no_scope.weapons: unsupported firearm '{item}'"));
                    }
                }
                OptionalOverride::Value(ns)
            }
        };
        let teamkill_limit = self.teamkill_limit.try_map(|limit| {
            if limit == 0 {
                Err(format!("{owner}.mechanisms.teamkill_limit must be positive"))
            } else {
                Ok(limit)
            }
        })?;
        let explosive_bullets = self.explosive_bullets.try_map(|s| {
            s.validate().map_err(|e| format!("{owner}.mechanisms.explosive_bullets: {e}"))?;
            Ok(s)
        })?;
        let friendly_fire_heal = self.friendly_fire_heal.try_map(|kind| {
            let s = FriendlyFireHealSettings { kind };
            s.validate().map_err(|e| format!("{owner}.mechanisms.friendly_fire_heal: {e}"))?;
            Ok(s)
        })?;
        let dodgeball = match self.dodgeball {
            BoolOrStruct::Unset => OptionalOverride::Unset,
            BoolOrStruct::Clear => OptionalOverride::Clear,
            BoolOrStruct::Value(db) => {
                let damage = match (db.damage_multiplier, db.fixed_damage) {
                    (Some(_), Some(_)) => {
                        return Err(format!(
                            "{owner}.mechanisms.dodgeball: specify either damage_multiplier or fixed_damage, not both"
                        ));
                    }
                    (Some(damage_multiplier), None) => {
                        if !damage_multiplier.is_finite() || damage_multiplier < 0.0 {
                            return Err(format!("{owner}.mechanisms.dodgeball.damage_multiplier must be finite and >= 0"));
                        }
                        DodgeballDamageSpec::Multiplier { damage_multiplier }
                    }
                    (None, Some(fixed_damage)) => {
                        if !fixed_damage.is_finite() || fixed_damage < 0.0 {
                            return Err(format!("{owner}.mechanisms.dodgeball.fixed_damage must be finite and >= 0"));
                        }
                        DodgeballDamageSpec::Fixed { fixed_damage }
                    }
                    (None, None) => DodgeballDamageSpec::default(),
                };
                OptionalOverride::Value(DodgeballSettings {
                    damage,
                    remove_on_world_hit: db.remove_on_world_hit,
                })
            }
        };
        let throwing_knives = match self.throwing_knives {
            BoolOrStruct::Unset => OptionalOverride::Unset,
            BoolOrStruct::Clear => OptionalOverride::Clear,
            BoolOrStruct::Value(tk) => {
                tk.validate(&format!("{owner}.mechanisms.throwing_knives"))?;
                OptionalOverride::Value(tk)
            }
        };
        let knife_fan = self.knife_fan.try_map(|kf| {
            if !(1..=16).contains(&kf.knives) || !kf.cooldown_seconds.is_finite() || kf.cooldown_seconds < 0.0 {
                return Err(format!(
                    "{owner}.mechanisms.knife_fan requires 1..=16 knives and nonnegative cooldown_seconds"
                ));
            }
            if let Some(range) = kf.auto_aim_range
                && (!range.is_finite() || range < 0.0)
            {
                return Err(format!("{owner}.mechanisms.knife_fan.auto_aim_range must be finite and >= 0"));
            }
            let auto_aim_range = kf.auto_aim_range.filter(|&r| r > 0.0);
            let base = ThrowingKnivesSettings::fan_default();
            let knife = match kf.knife {
                None => base,
                Some(p) => {
                    let s = ThrowingKnivesSettings {
                        body_damage: p.body_damage.unwrap_or(base.body_damage),
                        head_damage: p.head_damage.unwrap_or(base.head_damage),
                        speed: p.speed.unwrap_or(base.speed),
                        gravity: p.gravity.unwrap_or(base.gravity),
                        elasticity: p.elasticity.unwrap_or(base.elasticity),
                        lifetime_seconds: p.lifetime_seconds.unwrap_or(base.lifetime_seconds),
                        inherit_velocity: p.inherit_velocity.unwrap_or(base.inherit_velocity),
                        allow_self_hit: p.allow_self_hit.unwrap_or(base.allow_self_hit),
                    };
                    s.validate(&format!("{owner}.mechanisms.knife_fan.knife"))?;
                    s
                }
            };
            Ok(KnifeFanSettings {
                knives: kf.knives,
                cooldown_seconds: kf.cooldown_seconds,
                auto_aim_range,
                knife,
            })
        })?;
        let knife_bullet_parry = self
            .knife_bullet_parry
            .try_map(|p| p.validate().map_err(|error| format!("{owner}.mechanisms.knife_bullet_parry: {error}")))?;
        let weapon_charge = self.weapon_charge.try_map(|s| {
            s.validate().map_err(|e| format!("{owner}.mechanisms.weapon_charge: {e}"))?;
            Ok(s)
        })?;
        let chrono = self.chrono.try_map(|c| {
            let teleport = c.teleport.apply(None);
            if let Some(tp) = teleport
                && (!tp.max_distance.is_finite()
                    || tp.max_distance <= 0.0
                    || tp.max_distance > 32768.0
                    || !tp.freeze_speed_divisor.is_finite()
                    || tp.freeze_speed_divisor <= 0.0)
            {
                return Err(format!(
                    "{owner}.mechanisms.chrono.teleport: invalid max_distance or freeze_speed_divisor"
                ));
            }
            let stasis = c
                .stasis
                .try_map(|st| {
                    if !st.max_distance.is_finite()
                        || st.max_distance <= 0.0
                        || st.max_distance > 32768.0
                        || !st.min_duration.is_finite()
                        || !st.max_duration.is_finite()
                        || st.min_duration <= 0.0
                        || st.min_duration > st.max_duration
                        || !st.caster_speed_multiplier.is_finite()
                        || st.caster_speed_multiplier <= 0.0
                        || st.caster_speed_multiplier > 1.0
                        || !st.equal_health_seconds.is_finite()
                        || st.equal_health_seconds <= 0.0
                        || !st.interrupt_freeze_seconds.is_finite()
                        || st.interrupt_freeze_seconds < 0.0
                    {
                        Err(format!("{owner}.mechanisms.chrono.stasis: invalid parameters"))
                    } else {
                        Ok(st)
                    }
                })?
                .apply(None);
            let mode_switch = c.mode_switch.unwrap_or(teleport.is_some() && stasis.is_some());
            if mode_switch != (teleport.is_some() && stasis.is_some()) {
                return Err(format!("{owner}.mechanisms.chrono.mode_switch must equal `teleport && stasis.is_some()`"));
            }
            Ok(ChronoSettings {
                teleport,
                mode_switch,
                stasis,
            })
        })?;
        let suicide = match self.suicide {
            BoolOrStruct::Unset => OptionalOverride::Unset,
            BoolOrStruct::Clear => OptionalOverride::Clear,
            BoolOrStruct::Value(s) => {
                if !s.t_fuse_seconds.is_finite()
                    || s.t_fuse_seconds < 0.0
                    || !s.ct_fuse_seconds.is_finite()
                    || s.ct_fuse_seconds < 0.0
                    || !s.speed_multiplier.is_finite()
                    || s.speed_multiplier <= 0.0
                    || !s.incoming_damage_multiplier.is_finite()
                    || s.incoming_damage_multiplier < 0.0
                {
                    return Err(format!("{owner}.mechanisms.suicide: invalid timing or multipliers"));
                }
                s.blast.validate(&format!("{owner}.mechanisms.suicide.blast"))?;
                OptionalOverride::Value(s)
            }
        };
        let grapple = self.grapple.try_map(|s| {
            s.validate().map_err(|e| format!("{owner}.mechanisms.grapple: {e}"))?;
            Ok(s)
        })?;
        let self_push = match self.self_push {
            NullableOverride::Unset => OptionalOverride::Unset,
            NullableOverride::Clear => OptionalOverride::Clear,
            NullableOverride::Value(sp) => {
                let s = match sp {
                    SelfPushInputV2::Bool(enabled) => SelfPushSettingsV2 {
                        enabled,
                        ..SelfPushSettingsV2::default()
                    },
                    SelfPushInputV2::Keyword(SelfPushForcedKeyword::Forced) => SelfPushSettingsV2 {
                        enabled: true,
                        forced: true,
                        ..SelfPushSettingsV2::default()
                    },
                    SelfPushInputV2::Settings(s) => s,
                };
                if !s.impulse_scale.is_finite()
                    || !(0.0..=10.0).contains(&s.impulse_scale)
                    || !s.velocity_retention.is_finite()
                    || !(0.0..=1.0).contains(&s.velocity_retention)
                {
                    return Err(format!("{owner}.mechanisms.self_push: invalid impulse_scale or velocity_retention"));
                }
                if let Some(ref map) = s.weapon_impulses {
                    for (id, impulse) in map {
                        if crate::item_classname(id).is_none() || !impulse.is_finite() || *impulse < 0.0 {
                            return Err(format!("{owner}.mechanisms.self_push.weapon_impulses.{id}: invalid weapon or impulse"));
                        }
                    }
                }
                OptionalOverride::Value(s)
            }
        };
        let landing_bounce = self.landing_bounce.try_map(|b| {
            if !b.is_finite() || !(0.0..=4096.0).contains(&b) {
                Err(format!("{owner}.mechanisms.landing_bounce must be in [0, 4096]"))
            } else {
                Ok(b)
            }
        })?;
        let wood_build = self.wood_build.try_map(|w| {
            if !w.reach.is_finite()
                || w.reach <= 0.0
                || w.stage_health.contains(&0)
                || !w.stage_interval_seconds.is_finite()
                || w.stage_interval_seconds <= 0.0
            {
                Err(format!(
                    "{owner}.mechanisms.wood_build: invalid reach, stage_health, or stage_interval_seconds"
                ))
            } else {
                Ok(w)
            }
        })?;
        let potato_mine = self.potato_mine.try_map(|m| {
            if !m.arm_seconds.is_finite() || m.arm_seconds < 0.0 || !m.radius.is_finite() || m.radius < 1.0 || !m.damage.is_finite() || m.damage < 1.0
            {
                Err(format!("{owner}.mechanisms.potato_mine: invalid arm_seconds, radius, or damage"))
            } else {
                Ok(m)
            }
        })?;
        let grenade_launcher = self.grenade_launcher.try_map(|gl| {
            if gl.shots_per_life == 0
                || !gl.cooldown_seconds.is_finite()
                || gl.cooldown_seconds < 0.0
                || !gl.projectile_speed.is_finite()
                || gl.projectile_speed < 1.0
                || gl.payloads.is_empty()
                || gl.payloads.iter().any(|p| !p.validate())
                || gl
                    .weapons
                    .iter()
                    .any(|item| !matches!(crate::weapon_slot(item), Some(crate::WeaponSlot::Primary | crate::WeaponSlot::Secondary)))
            {
                Err(format!("{owner}.mechanisms.grenade_launcher: invalid settings"))
            } else {
                Ok(gl)
            }
        })?;
        let chicken_pose = match self.chicken_pose {
            BoolOrStruct::Unset => OptionalOverride::Unset,
            BoolOrStruct::Clear => OptionalOverride::Clear,
            BoolOrStruct::Value(cp) => {
                if !cp.run_speed.is_finite()
                    || cp.run_speed <= 0.0
                    || !cp.walk_speed.is_finite()
                    || cp.walk_speed <= 0.0
                    || !cp.air_glide_max_fall_speed.is_finite()
                    || cp.air_glide_max_fall_speed < 0.0
                    || !cp.call_cooldown_seconds.is_finite()
                    || cp.call_cooldown_seconds < 0.0
                {
                    return Err(format!("{owner}.mechanisms.chicken_pose: invalid speed or cooldown"));
                }
                OptionalOverride::Value(cp)
            }
        };
        let devour = match self.devour {
            BoolOrStruct::Unset => OptionalOverride::Unset,
            BoolOrStruct::Clear => OptionalOverride::Clear,
            BoolOrStruct::Value(d) => {
                d.validate(&format!("{owner}.mechanisms.devour"))?;
                OptionalOverride::Value(d)
            }
        };
        let view_magnet = match self.view_magnet {
            BoolOrStruct::Unset => OptionalOverride::Unset,
            BoolOrStruct::Clear => OptionalOverride::Clear,
            BoolOrStruct::Value(v) => {
                v.validate(&format!("{owner}.mechanisms.view_magnet"))?;
                OptionalOverride::Value(v)
            }
        };
        let los_auto_discharge = match self.los_auto_discharge {
            BoolOrStruct::Unset => OptionalOverride::Unset,
            BoolOrStruct::Clear => OptionalOverride::Clear,
            BoolOrStruct::Value(l) => {
                l.validate(&format!("{owner}.mechanisms.los_auto_discharge"))?;
                OptionalOverride::Value(l)
            }
        };

        Ok(MechanismsLayer {
            autostrafe: self.autostrafe,
            auto_jump: self.auto_jump,
            money_income,
            medical_smoke,
            healthshot,
            random_spawn: self.random_spawn,
            respawn,
            lifesteal,
            reflect_damage,
            first_hit_invulnerable: self.first_hit_invulnerable,
            energy_shield,
            delayed_damage,
            afterburn,
            regeneration,
            chicken_aura,
            health_curve,
            health_decay,
            low_hp_ramp,
            dont_stop,
            hot_floor,
            long_flash,
            big_head,
            no_scope,
            no_team_flash: self.no_team_flash,
            teamkill_limit,
            silent_footsteps: self.silent_footsteps,
            explosive_bullets,
            friendly_fire_heal,
            dodgeball,
            throwing_knives,
            knife_fan,
            knife_bullet_parry,
            weapon_charge,
            chrono,
            suicide,
            grapple,
            wall_hang: self.wall_hang,
            self_push,
            landing_bounce,
            wood_build,
            potato_mine,
            grenade_launcher,
            chicken_pose,
            devour,
            view_magnet,
            los_auto_discharge,
        })
    }
}

macro_rules! compose_opt {
    ($dst:expr, $src:expr) => {
        if let Some(v) = $src {
            $dst = Some(v);
        }
    };
}

macro_rules! compose_ovr {
    ($dst:expr, $src:expr) => {
        if !$src.is_unset() {
            $dst = $src;
        }
    };
}

impl MechanismsLayer {
    pub fn compose(&mut self, overlay: Self) {
        compose_opt!(self.autostrafe, overlay.autostrafe);
        compose_opt!(self.auto_jump, overlay.auto_jump);
        compose_ovr!(self.money_income, overlay.money_income);
        compose_ovr!(self.medical_smoke, overlay.medical_smoke);
        compose_ovr!(self.healthshot, overlay.healthshot);
        compose_opt!(self.random_spawn, overlay.random_spawn);
        compose_ovr!(self.respawn, overlay.respawn);
        compose_ovr!(self.lifesteal, overlay.lifesteal);
        compose_ovr!(self.reflect_damage, overlay.reflect_damage);
        compose_opt!(self.first_hit_invulnerable, overlay.first_hit_invulnerable);
        compose_ovr!(self.energy_shield, overlay.energy_shield);
        compose_ovr!(self.delayed_damage, overlay.delayed_damage);
        compose_ovr!(self.afterburn, overlay.afterburn);
        compose_ovr!(self.regeneration, overlay.regeneration);
        compose_ovr!(self.chicken_aura, overlay.chicken_aura);
        compose_ovr!(self.health_curve, overlay.health_curve);
        compose_ovr!(self.health_decay, overlay.health_decay);
        compose_ovr!(self.low_hp_ramp, overlay.low_hp_ramp);
        compose_ovr!(self.dont_stop, overlay.dont_stop);
        compose_ovr!(self.hot_floor, overlay.hot_floor);
        compose_ovr!(self.long_flash, overlay.long_flash);
        compose_ovr!(self.big_head, overlay.big_head);
        compose_ovr!(self.no_scope, overlay.no_scope);
        compose_opt!(self.no_team_flash, overlay.no_team_flash);
        compose_ovr!(self.teamkill_limit, overlay.teamkill_limit);
        compose_opt!(self.silent_footsteps, overlay.silent_footsteps);
        compose_ovr!(self.explosive_bullets, overlay.explosive_bullets);
        compose_ovr!(self.friendly_fire_heal, overlay.friendly_fire_heal);
        compose_ovr!(self.dodgeball, overlay.dodgeball);
        compose_ovr!(self.throwing_knives, overlay.throwing_knives);
        compose_ovr!(self.knife_fan, overlay.knife_fan);
        compose_ovr!(self.knife_bullet_parry, overlay.knife_bullet_parry);
        compose_ovr!(self.weapon_charge, overlay.weapon_charge);
        compose_ovr!(self.chrono, overlay.chrono);
        compose_ovr!(self.suicide, overlay.suicide);
        compose_ovr!(self.grapple, overlay.grapple);
        compose_opt!(self.wall_hang, overlay.wall_hang);
        compose_ovr!(self.self_push, overlay.self_push);
        compose_ovr!(self.landing_bounce, overlay.landing_bounce);
        compose_ovr!(self.wood_build, overlay.wood_build);
        compose_ovr!(self.potato_mine, overlay.potato_mine);
        compose_ovr!(self.grenade_launcher, overlay.grenade_launcher);
        compose_ovr!(self.chicken_pose, overlay.chicken_pose);
        compose_ovr!(self.devour, overlay.devour);
        compose_ovr!(self.view_magnet, overlay.view_magnet);
        compose_ovr!(self.los_auto_discharge, overlay.los_auto_discharge);
    }

    pub fn materialize(self) -> MechanismsPack {
        MechanismsPack {
            autostrafe: self.autostrafe.unwrap_or(false),
            auto_jump: self.auto_jump.unwrap_or(false),
            money_income: self.money_income.apply(None),
            medical_smoke: self.medical_smoke.apply(None),
            healthshot: self.healthshot.apply(None),
            random_spawn: self.random_spawn.unwrap_or(false),
            respawn: self.respawn.apply(None),
            lifesteal: self.lifesteal.apply(None),
            reflect_damage: self.reflect_damage.apply(None),
            first_hit_invulnerable: self.first_hit_invulnerable.unwrap_or(false),
            energy_shield: self.energy_shield.apply(None),
            delayed_damage: self.delayed_damage.apply(None),
            afterburn: self.afterburn.apply(None),
            regeneration: self.regeneration.apply(None),
            chicken_aura: self.chicken_aura.apply(None),
            health_curve: self.health_curve.apply(None),
            health_decay: self.health_decay.apply(None),
            low_hp_ramp: self.low_hp_ramp.apply(None),
            dont_stop: self.dont_stop.apply(None),
            hot_floor: self.hot_floor.apply(None),
            long_flash: self.long_flash.apply(None),
            big_head: self.big_head.apply(None),
            no_scope: self.no_scope.apply(None),
            no_team_flash: self.no_team_flash.unwrap_or(false),
            teamkill_limit: self.teamkill_limit.apply(None),
            silent_footsteps: self.silent_footsteps.unwrap_or(false),
            explosive_bullets: self.explosive_bullets.apply(None),
            friendly_fire_heal: self.friendly_fire_heal.apply(None),
            dodgeball: self.dodgeball.apply(None),
            throwing_knives: self.throwing_knives.apply(None),
            knife_fan: self.knife_fan.apply(None),
            knife_bullet_parry: self.knife_bullet_parry.apply(None),
            weapon_charge: self.weapon_charge.apply(None),
            chrono: self.chrono.apply(None),
            suicide: self.suicide.apply(None),
            grapple: self.grapple.apply(None),
            wall_hang: self.wall_hang.unwrap_or(false),
            self_push: self.self_push.apply(None).filter(|s| s.enabled),
            landing_bounce: self.landing_bounce.apply(None),
            wood_build: self.wood_build.apply(None),
            potato_mine: self.potato_mine.apply(None),
            grenade_launcher: self.grenade_launcher.apply(None),
            chicken_pose: self.chicken_pose.apply(None),
            devour: self.devour.apply(None),
            view_magnet: self.view_magnet.apply(None),
            los_auto_discharge: self.los_auto_discharge.apply(None),
        }
    }
}
