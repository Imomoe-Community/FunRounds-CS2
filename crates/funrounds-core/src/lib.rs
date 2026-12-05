// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

mod abilities;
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
pub use boss::{
    AbilityGroup, BOSS_EVOLUTION_INTERVAL, BossAbilities, BossBattleRound, BossBattleSettings, BossEvolutionSettings, BossThreshold,
    PlayerCapabilities, PostBossOutcome, boss_evolution_growth, boss_evolution_tick,
};
use boss::{AbilityGroupInput, BossModeInput};
mod chicken;
pub use chicken::{
    ChickenBlastConfig, ChickenConfig, ChickenDamageCause, ChickenDamageChainConfig, ChickenDamageRule, ChickenEatError, ChickenEatOutcome,
    ChickenEatingConfig, ChickenEatingState, ChickenHealConfig, ChickenHealthBasis, ChickenPercentRange, ChickenRevengeC4, ChickenRevengeConfig,
    ChickenSpawnConfig, HealthshotConfig, HealthshotOutcome, filters_chicken_damage_chain, use_healthshot,
};
use chicken::{ChickenInput, HealthshotInput};
mod chrono;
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
use weapon_charge::WeaponChargeInput;
pub use weapon_charge::{
    ChargeGate, DEFAULT_CHARGE_PARTICLE, DEFAULT_CHARGE_PARTICLE_INTERVAL, DEFAULT_CHARGE_SOUND_CUE, DEFAULT_FIRE_PARTICLE, DEFAULT_FIRE_SOUND_CUE,
    WeaponCharge, WeaponChargeSettings, chargeable_firearm,
};
mod ghost;
use ghost::GhostInput;
pub use ghost::{GhostFrame, GhostPose, GhostSettings, GhostState, ghost_alpha};
mod afterburn;
use afterburn::AfterburnInput;
pub use afterburn::AfterburnSettings;
mod third_person;
use third_person::ThirdPersonInput;
pub use third_person::ThirdPersonSettings;

mod rounds;
pub use rounds::{Capabilities, ModeEligibility, NextMode, Phase, RoundController, RoundGeneration, RoundKey};
mod players;
pub use players::{PlayerIdentity, PlayerTask, PlayerTracker, TeamkillCounter};
mod rules;
pub use rules::{
    DODGEBALL_DAMAGE_MULTIPLIER, LIFESTEAL_MAX_HEALTH, MovementScale, PeriodicDistribution, PeriodicMovement, PeriodicSetting,
    THROWING_KNIFE_BODY_DAMAGE, THROWING_KNIFE_ELASTICITY, THROWING_KNIFE_GRAVITY, THROWING_KNIFE_HEAD_DAMAGE, THROWING_KNIFE_HEADSHOT_DISTANCE,
    THROWING_KNIFE_LIFETIME, THROWING_KNIFE_SPEED, TeamDeathmatch, TeamResult, dodgeball_damage, lifesteal_recovery, low_health_finish,
    shockwave_impulse,
};
mod health;
pub mod regions;
use health::{HealthCurveInput, HealthDecayInput};
mod text;
pub use text::{TextBundle, TextCatalog, fill_chat_prefixes};
mod combat;
pub use combat::{CombatLife, combat_hit, weapon_damage_scale};
mod random_damage;
pub use random_damage::{RandomDamage, RandomDamageSettings};
mod autostrafe;
mod suicide;
pub use autostrafe::air_strafe_input;
pub use suicide::{DeathExplosion, SuicideSequence, suicide_blast_damage};
mod equipment;
mod football;
mod grenade_fuse;
mod grenade_rain;
mod money;
pub use equipment::{KillLoadout, KnifeAllocation, WeaponLoadout, WeaponSlot, self_push_force, weapon_slot};
pub use equipment::{item_classname, item_id};
use football::FootballInput;
pub use football::{FootballField, FootballGoal, FootballGoals, FootballSettings, FootballSite, football_goal_from_spawns};
pub use grenade_fuse::{GrenadeTerminal, RandomGrenadeFuseChoice, RandomGrenadeFuseKind, RandomGrenadeFuseSettings, resolve_grenade_terminal};
use grenade_rain::GrenadeRainInput;
pub use grenade_rain::{GrenadeRainAttribution, GrenadeRainSettings};
pub use health::{HealthBand, HealthCurve, HealthDecay};
pub use money::{money_floor, money_income_credit, next_money_income_due};

mod config;
pub use config::load::decode_jsonc;
mod mode;
mod mutators;
pub mod player_preferences;
#[cfg(feature = "schema")]
pub use config::config_schemas;
#[cfg(feature = "schema")]
pub(crate) use config::nonnegative_override;
pub use config::{CashPrices, Config, LogLevel, LoggingConfig, NightVisionSettings, WarmupConfig, WorldScale, WorldScalePolicy};
pub(crate) use config::{OptionalOverride, choose_optional, merge_ability, valid_movement_multiplier};
pub use mode::*;
pub use mutators::{Mutator, MutatorDraw, MutatorFailure, MutatorRule, MutatorScope, MutatorSkip, Mutators};
pub const VERSION: &str = "0.7-Beta Test 1";

mod wood_build;
pub use wood_build::{BUILD_CELL, BUILD_RISE, BuildPose, WoodBuild, WoodPiece};
