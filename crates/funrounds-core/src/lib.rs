// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

mod ability_presets;
pub use ability_presets::{AbilityTone, ChoiceCardSettings, LowHpRampSettings, default_capture_triggers};
#[cfg(feature = "legacy-v1-migrate")]
pub use ability_presets::{
    AmmoSettings, ChainDamageSettings, PresetPool, ReviveOnceSettings, SelfPushSettings, SkillPickSettings, VipSettings, choice_timeout,
};
#[cfg(feature = "legacy-v1-migrate")]
use ability_presets::{SkillPickInput, VipInput};
mod abilities;
#[cfg(feature = "legacy-v1-migrate")]
use abilities::{
    BigHeadInput, ChickenAuraInput, DontStopInput, ExplosiveBulletsInput, FriendlyFireHealInput, GrappleInput, GrenadeGuidanceInput,
    HeGrenadeImpulseInput, HotFloorInput, LongFlashInput, ProximityFuseInput, RegenerationInput, WeaponOnFireInput,
};
pub use abilities::{
    BigHeadSettings, BigHeadTarget, ChickenAuraSettings, DontStopSettings, ExplosiveBulletsSettings, FriendlyFireHealKind, FriendlyFireHealSettings,
    GrappleSettings, GrenadeGuidanceSettings, HeGrenadeImpulseSettings, HealingAmount, HotFloorSettings, LongFlashSettings, ProximityFuseSettings,
    RegenerationSettings, WeaponOnFireSettings, big_head_scale, extended_flash_deadline, healing_target, turn_projectile_velocity,
    wall_hang_contact_eligible,
};

mod attributes;
pub use attributes::{
    AttributeRange, AttributeValue, HelmetValue, LifeAttributes, MAX_NATIVE_ARMOR, MAX_SETTLED_HEALTH, RandomHelmet, capped_growth,
};
mod boss;
#[cfg(feature = "legacy-v1-migrate")]
pub use boss::{AbilityGroup, BossAbilities, BossBattleSettings, BossEvolutionSettings, PlayerCapabilities};
#[cfg(feature = "legacy-v1-migrate")]
use boss::{AbilityPresetInput, BossModeInput, PresetDefinitions};
pub use boss::{BOSS_EVOLUTION_INTERVAL, BossBattleRound, BossThreshold, PostBossOutcome};
pub(crate) mod chicken;
#[cfg(feature = "legacy-v1-migrate")]
use chicken::ChickenInput;
#[cfg(feature = "legacy-v1-migrate")]
use chicken::HealthshotInput;
pub use chicken::{
    ChickenBlastConfig, ChickenConfig, ChickenDamageCause, ChickenDamageChainConfig, ChickenDamageRule, ChickenEatError, ChickenEatOutcome,
    ChickenEatingConfig, ChickenEatingState, ChickenHealConfig, ChickenHealthBasis, ChickenPercentRange, ChickenRevengeC4, ChickenRevengeConfig,
    ChickenSpawnConfig, HealthshotConfig, HealthshotOutcome, filters_chicken_damage_chain, sample_ordinary_chicken_scale, use_healthshot,
};
mod chrono;
#[cfg(feature = "legacy-v1-migrate")]
use chrono::TemporalStasisInput;
pub use chrono::{InspectEdge, StasisClock, StasisStep, TemporalStasis, WeaponModeSwitch, ZeusMode};
mod knife_bullet_parry;
pub use knife_bullet_parry::{KnifeBulletParry, ParryFumble};
mod rewind;
pub use rewind::{TemporalFrame, TemporalHistory, TemporalHistoryError, TemporalRewind};
mod recipes;
pub use recipes::{
    AbilityStep, BodyScale, ControlEffect, EnemyTarget, EventLifeLimit, FireTrigger, HitTrigger, Hold, HurtSource, HurtTrigger, ImpactLanding,
    InspectTrigger, InspectWeapon, IntervalTrigger, LethalSource, LethalTrigger, LifeLimit, RecipeBranch, RecipeStep, Recipes, Relocation,
    RingLanding, SelfTarget, SpatialRoute, SpatialTarget, SpatialTransfer, TargetControl, TeamRelation, TimedAbility, Triggers, ViewTurn,
    ViewTurnTarget, WorldChicken,
};

mod weapon_charge;
#[cfg(feature = "legacy-v1-migrate")]
use weapon_charge::WeaponChargeInput;
pub use weapon_charge::{
    ChargeGate, DEFAULT_CHARGE_PARTICLE, DEFAULT_CHARGE_PARTICLE_INTERVAL, DEFAULT_CHARGE_SOUND_CUE, DEFAULT_FIRE_PARTICLE, DEFAULT_FIRE_SOUND_CUE,
    WeaponCharge, WeaponChargeSettings, chargeable_firearm,
};
mod ghost;
#[cfg(feature = "legacy-v1-migrate")]
use ghost::GhostInput;
pub use ghost::{GhostFrame, GhostHopInput, GhostPose, GhostSettings, GhostState};
mod afterburn;
#[cfg(feature = "legacy-v1-migrate")]
use afterburn::AfterburnInput;
pub use afterburn::AfterburnSettings;
mod third_person;
#[cfg(feature = "legacy-v1-migrate")]
use third_person::ThirdPersonInput;
pub use third_person::ThirdPersonSettings;

mod rounds;
pub use rounds::{Capabilities, NextMode, Phase, RoundGeneration, RoundKey};
mod players;
pub use players::{PlayerIdentity, PlayerTask, PlayerTracker, TeamkillCounter};
mod rules;
pub use rules::{
    DODGEBALL_DAMAGE_MULTIPLIER, LIFESTEAL_MAX_HEALTH, MovementScale, PeriodicDistribution, PeriodicSetting, THROWING_KNIFE_BODY_DAMAGE,
    THROWING_KNIFE_ELASTICITY, THROWING_KNIFE_GRAVITY, THROWING_KNIFE_HEAD_DAMAGE, THROWING_KNIFE_LIFETIME, THROWING_KNIFE_SPEED, TeamDeathmatch,
    TeamResult, dodgeball_damage, low_health_finish, shockwave_impulse,
};
mod health;
pub mod regions;
#[cfg(feature = "legacy-v1-migrate")]
use health::{HealthCurveInput, HealthDecayInput};
mod text;
pub use text::{TextBundle, TextCatalog, fill_chat_prefixes};
mod combat;
pub use combat::CombatLife;
mod random_damage;
pub use random_damage::{RandomDamage, RandomDamageSettings};
mod autostrafe;
mod suicide;
pub use autostrafe::air_strafe_input;
pub use suicide::{DeathExplosion, SuicideSequence};
mod equipment;
mod football;
mod grenade_fuse;
mod grenade_rain;
mod money;
pub use equipment::{KillLoadout, KnifeAllocation, WeaponLoadout, WeaponSlot, self_push_force, weapon_slot};
pub use equipment::{item_classname, item_id};
#[cfg(feature = "legacy-v1-migrate")]
use football::FootballInput;
pub use football::{FootballField, FootballGoal, FootballGoals, FootballSettings, FootballSite, football_goal_from_spawns};
pub use grenade_fuse::{GrenadeTerminal, RandomGrenadeFuseChoice, RandomGrenadeFuseKind, RandomGrenadeFuseSettings, resolve_grenade_terminal};
#[cfg(feature = "legacy-v1-migrate")]
use grenade_rain::GrenadeRainInput;
pub use grenade_rain::{GrenadeRainAttribution, GrenadeRainSettings};
pub use health::{HealthBand, HealthCurve, HealthDecay};
pub use money::{money_floor, money_income_credit, next_money_income_due};

#[cfg(feature = "legacy-v1-migrate")]
mod config;
mod jsonc;
#[cfg(feature = "legacy-v1-migrate")]
pub mod migrate;
mod mode;
#[cfg(feature = "legacy-v1-migrate")]
mod mutators;
pub mod player_preferences;
mod shared_config;
#[cfg(feature = "legacy-v1-migrate")]
pub use config::{Config, WarmupConfig, WorldScale, WorldScalePolicy};
#[cfg(feature = "legacy-v1-migrate")]
pub(crate) use config::{OptionalOverride, choose_optional, merge_ability, valid_movement_multiplier};
pub use jsonc::decode_jsonc;
pub use mode::*;
pub use shared_config::{CashPrices, LogLevel, LoggingConfig, NightVisionSettings, QuickDefuseSettings};
pub mod v2;
#[cfg(all(test, feature = "legacy-v1-migrate"))]
pub(crate) use mutators::MutatorDraw;
#[cfg(feature = "legacy-v1-migrate")]
pub use mutators::{Mutator, MutatorRule, MutatorScope, MutatorSkip, Mutators};
pub const VERSION: &str = "0.8.3-Beta Test 1.1";

mod wood_build;
pub use wood_build::{BUILD_CELL, BUILD_RISE, BuildPose, WoodBuild, WoodPiece};
