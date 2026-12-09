// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

pub mod grants;
pub mod load;
pub mod loadout;
pub mod mechanisms;
pub mod modifiers;
pub mod pack;
pub mod primitives;
pub mod rounds;
pub mod rules;
pub mod runtime;
#[cfg(feature = "schema")]
pub mod schema;
pub mod validate;
pub mod visual;
pub mod world;

pub use crate::{BossBattleRound, Capabilities, CombatLife};

#[cfg(test)]
mod runtime_tests;
#[cfg(test)]
mod tests;

pub use grants::{GrantChannel, GrantDelivery, GrantLayer, GrantLifecycle, GrantPayload, GrantSelect, InlinePoolEntryInput, PoolEntry};
pub use load::{Config, Mode, TeamsPack, WarmupConfig};
pub use loadout::{CanonicalWeaponsPlan, LoadoutLayer, LoadoutPack, WeaponDrawScope, WeaponPickSpec, WeaponsPlan, WeaponsPolicy};
pub use mechanisms::{
    AssistHiddenTargets, AssistSmokePolicy, ChickenPoseSettings, ChronoSettings, ChronoStasisSettings, ChronoTeleportSettings, DelayedDamageSettings,
    DevourMapLayout, DevourPoint, DevourSettings, DevourTrigger, DodgeballDamageSpec, DodgeballSettings, EnergyShieldSettings, HealthCurvePolicy,
    KnifeFanSettings, LifestealSettings, LosAutoDischargeScope, LosAutoDischargeSettings, LosAutoDischargeSource, MechanismsLayer, MechanismsPack,
    MedicalSmokeSettings, MoneyIncomeSettings, NoScopeSettings, PotatoMineSettings, SelfPushSettingsV2, SuicideSettings, ThrowingKnivesSettings,
    ViewMagnetActivation, ViewMagnetCameraSync, ViewMagnetKind, ViewMagnetSettings, ViewMagnetTargetPart, WoodBuildSettings,
};
pub use modifiers::{HeadshotsMode, HeadshotsSettings, HelmetPolicy, ModifiersLayer, ResolvedModifiers};
pub use pack::{CapabilityPack, OverlayPriority, OverlayStack, Preset, ResolvedPlayerState, RuleSource};
pub use primitives::{
    BlastSettings, BoolOrStruct, DrawOutcome, DrawRange, DrawValue, MutatorKey, NullableOverride, NumericMod, OptionalOverride, WeightedDrawEntry,
};
pub use rules::{
    EnemyOrOtherTarget, EventRule, GrantLoadoutMode, HealCap, HealMaxBasis, HitSource, HurtSourceV2, LimitScope, RuleAction, RuleActionPlan,
    RuleBranch, RuleCondition, RuleTeam, RuleTrigger, RulesPolicy, SelfOrEnemyTarget, StealAmmoTarget, TargetControlEffect,
};
#[cfg(feature = "schema")]
pub use schema::config_schemas;
pub use visual::{
    GhostHopDirection, GhostSettings, GhostTeamFilter, HudPolicy, SilhouetteGlowAudience, SilhouetteGlowColor, SilhouetteGlowHiddenTargets,
    SilhouetteGlowSettings, SilhouetteGlowSpectators, VisualLayer, VisualPack,
};
pub use world::{
    BombBouncePatch, BombBounceSettings, BombMobileBlastSettings, BombSettingsV2, BossBattleSettingsV2, BossEvolutionSettingsV2,
    BossKillGrowthSettings, BunnyhopConvarPolicy, BunnyhopConvarSettings, CarrierChickenPatchV2, CarrierChickenSettingsV2, DeathExplosionV2,
    FootballCarrySettings, FootballSettingsV2, MutatorEntryRef, PeriodicSettingV2, TeamNamesSettings, TrampolineSettings, WorldMutatorsSettings,
    WorldPreset, WorldPresetRefInput, WorldRules, WorldRulesPatch, WorldScaleV2,
};

pub use rounds::{
    ModeEligibility, RoundController, missing_capabilities_for_mode, missing_for_mode, missing_for_warmup, supports_mode, supports_warmup,
};
pub use runtime::{
    ClutchPlayer, ClutchRoundPeaks, GrantAssignment, GrantContext, GrantRecipient, KeyOccupancy, PlannedGrant, ResolvedPoolEntry, RuleContext,
    RuleDecision, RuleEvent, RuleTarget, RuleTracker, SampledWorldMutator, SampledWorldPreset, SharedWeaponDraws, WorldMutatorAdmission,
    WorldMutatorOccupancy, WorldMutatorOutcome, draw_boss_handoff, draw_weighted_without_replacement, draw_world_mutators, expand_pool,
    pick_timeout_fallback, plan_clutch_grant_channel, plan_grant_channel, sample_weapons_plan,
};
