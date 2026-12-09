// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::loadout::{WeaponsPlan, WeaponsPlanInput, WeaponsPolicy};
use super::primitives::{validate_ascii_id, validate_one_line};
use crate::{
    BodyScale, Hold, ImpactLanding, InspectWeapon, LethalSource, RingLanding, SpatialRoute, SpatialTarget, TeamRelation, ViewTurn, ViewTurnTarget,
    WorldChicken,
};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum RulesPolicy {
    #[default]
    Merge,
    Replace,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum LimitScope {
    #[default]
    Life,
    RoundConnection,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum RuleTeam {
    Terrorists,
    CounterTerrorists,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct RuleCondition {
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    pub self_min_health: Option<i32>,
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    pub self_max_health: Option<i32>,
    pub self_team: Option<RuleTeam>,
    pub target_present: Option<bool>,
    pub target_alive: Option<bool>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum HitSource {
    DirectFirearm,
    EnemyDamage,
    AnyPlayerDamage,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum HurtSourceV2 {
    DirectFirearm,
    EnemyDamage,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "trigger", rename_all = "snake_case", deny_unknown_fields)]
pub enum RuleTrigger {
    OnSpawn {},
    OnKill {
        #[serde(default)]
        enemy_only: bool,
    },
    OnDeath {},
    OnHurt {
        source: HurtSourceV2,
    },
    OnLethal {
        sources: Vec<LethalSource>,
    },
    OnFire {},
    OnHit {
        source: HitSource,
        #[serde(default)]
        include_lethal: bool,
        #[serde(default = "default_true")]
        require_health_loss: bool,
    },
    OnInspect {
        with: InspectWeapon,
    },
    OnInterval {
        interval_seconds: f32,
        team_relation: TeamRelation,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum TargetControlKind {
    Hold,
    ArmKnifeStrike,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TargetControlEffect {
    Hold(Hold),
    ArmKnifeStrike { strike_window_seconds: f32 },
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum HealMaxBasis {
    #[default]
    BaseHealth,
    NativeMaxHealth,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum HealCap {
    #[default]
    None,
    BaseHealth,
    NativeMaxHealth,
    HealingCap,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum GrantLoadoutMode {
    #[default]
    UpgradeOne,
    ApplyPlan,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum RuleActionInput {
    TemporalRewind {
        #[serde(default)]
        target: SelfOnlyTargetDefault,
        seconds_ago: f64,
        #[serde(default)]
        leave_chicken: bool,
    },
    SpatialTransfer {
        target: SpatialTarget,
        route: SpatialRoute,
        #[serde(default)]
        bullet_impact: Option<ImpactLanding>,
        #[serde(default)]
        near_origin: Option<RingLanding>,
        #[serde(default)]
        near_player: Option<RingLanding>,
    },
    TargetControl {
        #[serde(default)]
        target: EnemyTargetDefault,
        effect: TargetControlKind,
        #[cfg_attr(feature = "schema", schemars(range(min = 0.1, max = 10.0)))]
        duration_seconds: Option<f32>,
        movement: Option<bool>,
        fire: Option<bool>,
        #[cfg_attr(feature = "schema", schemars(range(min = 0.1, max = 10.0)))]
        strike_window_seconds: Option<f32>,
    },
    TemporaryChicken {
        #[serde(default)]
        target: EnemyTargetDefault,
        #[cfg_attr(feature = "schema", schemars(range(min = 0.1, max = 10.0)))]
        duration_seconds: f32,
    },
    WorldChicken {
        target: EnemyOrOtherTarget,
        placement: RingLanding,
        #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::positive))]
        ttl_seconds: f32,
        max_owned: std::num::NonZeroU32,
        max_total_world: std::num::NonZeroU32,
    },
    BodyScale {
        #[serde(default)]
        target: SelfOnlyTargetDefault,
        scale: [f32; 2],
        #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::positive))]
        duration_seconds: f32,
    },
    ViewTurn {
        target: ViewTurnTarget,
        yaw_delta_degrees: [f32; 2],
    },
    TemporaryTeamConversion {
        #[serde(default)]
        target: EnemyTargetDefault,
        #[cfg_attr(feature = "schema", schemars(range(min = 0.1, max = 10.0)))]
        duration_seconds: f32,
    },
    VisualInvisibility {
        #[serde(default)]
        target: SelfOnlyTargetDefault,
        #[cfg_attr(feature = "schema", schemars(range(min = 0.1, max = 10.0)))]
        duration_seconds: f32,
    },
    GrantLoadout {
        #[serde(default)]
        target: SelfOnlyTargetDefault,
        #[serde(default)]
        mode: GrantLoadoutMode,
        weapons: Option<WeaponsPlanInput>,
    },
    Heal {
        #[serde(default)]
        target: SelfOnlyTargetDefault,
        fixed: Option<i32>,
        max_health_fraction: Option<f32>,
        damage_fraction: Option<f32>,
        #[serde(default)]
        max_health_basis: HealMaxBasis,
        #[serde(default)]
        cap: HealCap,
    },
    Invulnerable {
        #[serde(default)]
        target: SelfOnlyTargetDefault,
        duration_seconds: f32,
        #[serde(default)]
        clear_on_attack: bool,
        #[serde(default)]
        real_client_only: bool,
    },
    Revive {
        #[serde(default)]
        target: SelfOnlyTargetDefault,
        #[serde(default)]
        at_death_spot: bool,
        #[serde(default = "default_true")]
        consume_uses_before_chance: bool,
    },
    Knockback {
        #[serde(default)]
        target: EnemyTargetDefault,
        impulse: f32,
    },
    StealAmmo {
        #[serde(default)]
        target: StealAmmoTarget,
        #[serde(default = "default_clip_bullets")]
        clip_bullets: u32,
    },
    ChainDamage {
        #[serde(default)]
        target: EnemyTargetDefault,
        fraction: f32,
        radius: f32,
    },
    DisarmOrSwitchWeapon {
        #[serde(default)]
        target: SelfOnlyTargetDefault,
        switch_weight: u32,
        drop_weight: u32,
    },
    ApplyPreset {
        #[serde(default)]
        target: SelfOrEnemyTarget,
        preset: String,
        duration_seconds: f32,
    },
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SelfOnlyTargetDefault {
    #[default]
    #[serde(rename = "self")]
    Actor,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum EnemyTargetDefault {
    #[default]
    Enemy,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum StealAmmoTarget {
    #[serde(rename = "self")]
    Actor,
    #[default]
    Enemy,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SelfOrEnemyTarget {
    #[default]
    #[serde(rename = "self")]
    Actor,
    Enemy,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum EnemyOrOtherTarget {
    Enemy,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RuleAction {
    TemporalRewind {
        seconds_ago: f64,
        leave_chicken: bool,
    },
    SpatialTransfer {
        target: SpatialTarget,
        route: SpatialRoute,
        bullet_impact: Option<ImpactLanding>,
        near_origin: Option<RingLanding>,
        near_player: Option<RingLanding>,
    },
    TargetControl(TargetControlEffect),
    TemporaryChicken {
        duration_seconds: f32,
    },
    WorldChicken {
        target: EnemyOrOtherTarget,
        settings: WorldChicken,
    },
    BodyScale(BodyScale),
    ViewTurn {
        target: ViewTurnTarget,
        settings: ViewTurn,
    },
    TemporaryTeamConversion {
        duration_seconds: f32,
    },
    VisualInvisibility {
        duration_seconds: f32,
    },
    GrantLoadout {
        mode: GrantLoadoutMode,
        weapons: Option<WeaponsPlan>,
    },
    Heal {
        fixed: Option<i32>,
        max_health_fraction: Option<f32>,
        damage_fraction: Option<f32>,
        max_health_basis: HealMaxBasis,
        cap: HealCap,
    },
    Invulnerable {
        duration_seconds: f32,
        clear_on_attack: bool,
        real_client_only: bool,
    },
    Revive {
        at_death_spot: bool,
        consume_uses_before_chance: bool,
    },
    Knockback {
        impulse: f32,
    },
    StealAmmo {
        target: StealAmmoTarget,
        clip_bullets: u32,
    },
    ChainDamage {
        fraction: f32,
        radius: f32,
    },
    DisarmOrSwitchWeapon {
        switch_weight: u32,
        drop_weight: u32,
    },
    ApplyPreset {
        target: SelfOrEnemyTarget,
        preset: String,
        duration_seconds: f32,
    },
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RuleBranchInput {
    pub id: String,
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    pub weight: u32,
    #[serde(rename = "do")]
    pub actions: Vec<RuleActionInput>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RuleBranch {
    pub id: String,
    pub weight: u32,
    pub actions: Vec<RuleAction>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum RuleActionPlanInput {
    Steps(Vec<RuleActionInput>),
    PickBranch { pick_branch: Vec<RuleBranchInput> },
}

#[derive(Clone, Debug, PartialEq)]
pub enum RuleActionPlan {
    Steps(Vec<RuleAction>),
    PickBranch(Vec<RuleBranch>),
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct EventRuleInput {
    pub id: Option<String>,
    pub slot: Option<String>,
    pub when: RuleTrigger,
    #[serde(rename = "if", default)]
    pub condition: Option<RuleCondition>,
    #[serde(default = "default_chance")]
    #[cfg_attr(feature = "schema", schemars(range(min = 0.0, max = 1.0)))]
    pub chance: f32,
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(range(min = 0.0)))]
    pub cooldown_seconds: f32,
    pub uses_per_life: Option<u32>,
    #[serde(default)]
    pub limit_scope: LimitScope,
    #[serde(rename = "do")]
    pub action_plan: RuleActionPlanInput,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EventRule {
    pub id: Option<String>,
    pub slot: Option<String>,
    pub when: RuleTrigger,
    pub condition: Option<RuleCondition>,
    pub chance: f32,
    pub cooldown_seconds: f32,
    pub uses_per_life: Option<u32>,
    pub limit_scope: LimitScope,
    pub action_plan: RuleActionPlan,
}

const fn default_true() -> bool {
    true
}
const fn default_chance() -> f32 {
    1.0
}
const fn default_clip_bullets() -> u32 {
    1
}

impl EventRuleInput {
    pub fn resolve(self, groups: &BTreeMap<String, Vec<String>>, owner: &str) -> Result<EventRule, String> {
        if let Some(ref id) = self.id {
            validate_ascii_id(id, &format!("{owner}.rules[].id"))?;
        }
        if let Some(ref slot) = self.slot {
            validate_one_line(slot, owner, "rules[].slot")?;
        }
        if !self.chance.is_finite() || !(0.0..=1.0).contains(&self.chance) {
            return Err(format!("{owner}.rules[].chance must be in [0, 1]"));
        }
        if !self.cooldown_seconds.is_finite() || self.cooldown_seconds < 0.0 {
            return Err(format!("{owner}.rules[].cooldown_seconds must be >= 0"));
        }
        if self.uses_per_life == Some(0) {
            return Err(format!("{owner}.rules[].uses_per_life must be >= 1 or null"));
        }
        if let Some(cond) = self.condition {
            if let (Some(lo), Some(hi)) = (cond.self_min_health, cond.self_max_health)
                && lo > hi
            {
                return Err(format!("{owner}.rules[].if: self_min_health > self_max_health"));
            }
            if cond.self_min_health.is_some_and(|h| h < 1) || cond.self_max_health.is_some_and(|h| h < 1) {
                return Err(format!("{owner}.rules[].if: health predicates must be >= 1"));
            }
        }
        match &self.when {
            RuleTrigger::OnLethal { sources } => {
                if sources.is_empty() {
                    return Err(format!("{owner}.rules[].when.sources must not be empty"));
                }
                if sources.iter().enumerate().any(|(index, source)| sources[..index].contains(source)) {
                    return Err(format!("{owner}.rules[].when.sources must not contain duplicates"));
                }
                if self.cooldown_seconds <= 0.0 || self.uses_per_life.is_none() {
                    return Err(format!(
                        "{owner}.rules[] with on_lethal requires positive cooldown_seconds and finite uses_per_life"
                    ));
                }
            }
            RuleTrigger::OnInterval { interval_seconds, .. } if !interval_seconds.is_finite() || *interval_seconds <= 0.0 => {
                return Err(format!("{owner}.rules[].when.interval_seconds must be > 0"));
            }
            _ => {}
        }

        let action_plan = match self.action_plan {
            RuleActionPlanInput::Steps(steps) => {
                if steps.is_empty() {
                    return Err(format!("{owner}.rules[].do must not be empty"));
                }
                let resolved = steps
                    .into_iter()
                    .map(|s| resolve_action(s, groups, owner))
                    .collect::<Result<Vec<_>, _>>()?;
                validate_sequence(&resolved, &self.when, owner)?;
                RuleActionPlan::Steps(resolved)
            }
            RuleActionPlanInput::PickBranch { pick_branch } => {
                if pick_branch.is_empty() {
                    return Err(format!("{owner}.rules[].do.pick_branch must not be empty"));
                }
                let mut seen_ids = BTreeSet::new();
                let mut branches = Vec::with_capacity(pick_branch.len());
                for b in pick_branch {
                    validate_ascii_id(&b.id, &format!("{owner}.rules[].do.pick_branch[].id"))?;
                    if !seen_ids.insert(b.id.clone()) {
                        return Err(format!("{owner}.rules[].do.pick_branch: duplicate branch id {:?}", b.id));
                    }
                    if b.weight == 0 || b.actions.is_empty() {
                        return Err(format!(
                            "{owner}.rules[].do.pick_branch.{}: weight > 0 and non-empty actions required",
                            b.id
                        ));
                    }
                    let actions = b
                        .actions
                        .into_iter()
                        .map(|s| resolve_action(s, groups, owner))
                        .collect::<Result<Vec<_>, _>>()?;
                    validate_sequence(&actions, &self.when, owner)?;
                    branches.push(RuleBranch {
                        id: b.id,
                        weight: b.weight,
                        actions,
                    });
                }
                RuleActionPlan::PickBranch(branches)
            }
        };

        Ok(EventRule {
            id: self.id,
            slot: self.slot,
            when: self.when,
            condition: self.condition,
            chance: self.chance,
            cooldown_seconds: self.cooldown_seconds,
            uses_per_life: self.uses_per_life,
            limit_scope: self.limit_scope,
            action_plan,
        })
    }
}

fn resolve_action(input: RuleActionInput, groups: &BTreeMap<String, Vec<String>>, owner: &str) -> Result<RuleAction, String> {
    Ok(match input {
        RuleActionInput::TemporalRewind {
            seconds_ago, leave_chicken, ..
        } => {
            if !seconds_ago.is_finite() || seconds_ago <= 0.0 || seconds_ago > 10.0 {
                return Err(format!("{owner}.rules[].do.temporal_rewind.seconds_ago must be in (0, 10]"));
            }
            RuleAction::TemporalRewind { seconds_ago, leave_chicken }
        }
        RuleActionInput::SpatialTransfer {
            target,
            route,
            bullet_impact,
            near_origin,
            near_player,
        } => {
            match (route, target) {
                (SpatialRoute::BehindTarget, SpatialTarget::Enemy) => {}
                (SpatialRoute::BulletImpact, SpatialTarget::Actor) => {
                    let imp = bullet_impact.ok_or_else(|| format!("{owner}: spatial_transfer bullet_impact requires bullet_impact config"))?;
                    if !imp.max_distance_units.is_finite()
                        || imp.max_distance_units <= 0.0
                        || !imp.floor_probe_units.is_finite()
                        || imp.floor_probe_units <= 0.0
                    {
                        return Err(format!("{owner}: invalid bullet_impact landing bounds"));
                    }
                }
                (SpatialRoute::NearOrigin, SpatialTarget::Actor) => {
                    let ring = near_origin.ok_or_else(|| format!("{owner}: spatial_transfer near_origin requires near_origin config"))?;
                    validate_ring(ring, owner)?;
                }
                (SpatialRoute::NearPlayer, SpatialTarget::Enemy | SpatialTarget::Other) => {
                    let ring = near_player.ok_or_else(|| format!("{owner}: spatial_transfer near_player requires near_player config"))?;
                    validate_ring(ring, owner)?;
                }
                (SpatialRoute::Swap, SpatialTarget::Enemy) => {}
                _ => return Err(format!("{owner}: incompatible spatial_transfer route/target combination")),
            }
            RuleAction::SpatialTransfer {
                target,
                route,
                bullet_impact,
                near_origin,
                near_player,
            }
        }
        RuleActionInput::TargetControl {
            effect,
            duration_seconds,
            movement,
            fire,
            strike_window_seconds,
            ..
        } => {
            let effect = match effect {
                TargetControlKind::Hold => {
                    if strike_window_seconds.is_some() {
                        return Err(format!("{owner}: target_control.hold forbids strike_window_seconds"));
                    }
                    let duration_seconds = duration_seconds.ok_or_else(|| format!("{owner}: target_control.hold requires duration_seconds"))?;
                    let movement = movement.ok_or_else(|| format!("{owner}: target_control.hold requires movement"))?;
                    let fire = fire.ok_or_else(|| format!("{owner}: target_control.hold requires fire"))?;
                    if !duration_seconds.is_finite() || !(0.1..=10.0).contains(&duration_seconds) || !(movement || fire) {
                        return Err(format!(
                            "{owner}: target_control.hold requires duration in [0.1, 10] and movement or fire"
                        ));
                    }
                    TargetControlEffect::Hold(Hold {
                        duration_seconds,
                        movement,
                        fire,
                    })
                }
                TargetControlKind::ArmKnifeStrike => {
                    if duration_seconds.is_some() || movement.is_some() || fire.is_some() {
                        return Err(format!(
                            "{owner}: target_control.arm_knife_strike forbids duration_seconds, movement, and fire"
                        ));
                    }
                    let strike_window_seconds =
                        strike_window_seconds.ok_or_else(|| format!("{owner}: target_control.arm_knife_strike requires strike_window_seconds"))?;
                    if !strike_window_seconds.is_finite() || !(0.1..=10.0).contains(&strike_window_seconds) {
                        return Err(format!("{owner}: target_control.strike_window_seconds must be in [0.1, 10]"));
                    }
                    TargetControlEffect::ArmKnifeStrike { strike_window_seconds }
                }
            };
            RuleAction::TargetControl(effect)
        }
        RuleActionInput::TemporaryChicken { duration_seconds, .. } => {
            if !duration_seconds.is_finite() || !(0.1..=10.0).contains(&duration_seconds) {
                return Err(format!("{owner}: temporary_chicken.duration_seconds must be in [0.1, 10]"));
            }
            RuleAction::TemporaryChicken { duration_seconds }
        }
        RuleActionInput::WorldChicken {
            target,
            placement,
            ttl_seconds,
            max_owned,
            max_total_world,
        } => {
            let settings = WorldChicken {
                placement,
                ttl_seconds,
                max_owned,
                max_total_world,
            };
            validate_ring(settings.placement, owner)?;
            if !settings.ttl_seconds.is_finite() || settings.ttl_seconds <= 0.0 || settings.max_owned > settings.max_total_world {
                return Err(format!("{owner}: invalid world_chicken ttl or counts"));
            }
            RuleAction::WorldChicken { target, settings }
        }
        RuleActionInput::BodyScale { scale, duration_seconds, .. } => {
            let settings = BodyScale { scale, duration_seconds };
            if settings.scale.into_iter().any(|v| !v.is_finite() || v <= 0.0)
                || settings.scale[0] > settings.scale[1]
                || !settings.duration_seconds.is_finite()
                || settings.duration_seconds <= 0.0
            {
                return Err(format!("{owner}: invalid body_scale action bounds"));
            }
            RuleAction::BodyScale(settings)
        }
        RuleActionInput::ViewTurn { target, yaw_delta_degrees } => {
            let settings = ViewTurn { yaw_delta_degrees };
            if settings
                .yaw_delta_degrees
                .into_iter()
                .any(|v| !v.is_finite() || !(-180.0..=180.0).contains(&v))
                || settings.yaw_delta_degrees[0] > settings.yaw_delta_degrees[1]
            {
                return Err(format!("{owner}: invalid view_turn yaw_delta_degrees"));
            }
            RuleAction::ViewTurn { target, settings }
        }
        RuleActionInput::TemporaryTeamConversion { duration_seconds, .. } => {
            if !duration_seconds.is_finite() || !(0.1..=10.0).contains(&duration_seconds) {
                return Err(format!("{owner}: temporary_team_conversion.duration_seconds must be in [0.1, 10]"));
            }
            RuleAction::TemporaryTeamConversion { duration_seconds }
        }
        RuleActionInput::VisualInvisibility { duration_seconds, .. } => {
            if !duration_seconds.is_finite() || !(0.1..=10.0).contains(&duration_seconds) {
                return Err(format!("{owner}: visual_invisibility.duration_seconds must be in [0.1, 10]"));
            }
            RuleAction::VisualInvisibility { duration_seconds }
        }
        RuleActionInput::GrantLoadout { mode, weapons, .. } => {
            let weapons = weapons.map(|w| w.resolve(WeaponsPolicy::Replace, groups, owner)).transpose()?;
            if let Some(ref plan) = weapons
                && plan.is_empty()
            {
                return Err(format!("{owner}: grant_loadout weapons must contain at least one candidate"));
            }
            if mode == GrantLoadoutMode::ApplyPlan && weapons.is_none() {
                return Err(format!("{owner}: grant_loadout mode='apply_plan' requires weapons"));
            }
            RuleAction::GrantLoadout { mode, weapons }
        }
        RuleActionInput::Heal {
            fixed,
            max_health_fraction,
            damage_fraction,
            max_health_basis,
            cap,
            ..
        } => {
            if fixed.is_none() && max_health_fraction.is_none() && damage_fraction.is_none() {
                return Err(format!("{owner}: heal action requires fixed, max_health_fraction, or damage_fraction"));
            }
            if fixed.is_some_and(|v| v <= 0)
                || max_health_fraction.is_some_and(|v| !v.is_finite() || v <= 0.0 || v > 1.0)
                || damage_fraction.is_some_and(|v| !v.is_finite() || v <= 0.0)
            {
                return Err(format!("{owner}: invalid heal action parameters"));
            }
            RuleAction::Heal {
                fixed,
                max_health_fraction,
                damage_fraction,
                max_health_basis,
                cap,
            }
        }
        RuleActionInput::Invulnerable {
            duration_seconds,
            clear_on_attack,
            real_client_only,
            ..
        } => {
            if !duration_seconds.is_finite() || duration_seconds <= 0.0 {
                return Err(format!("{owner}: invulnerable.duration_seconds must be > 0"));
            }
            RuleAction::Invulnerable {
                duration_seconds,
                clear_on_attack,
                real_client_only,
            }
        }
        RuleActionInput::Revive {
            at_death_spot,
            consume_uses_before_chance,
            ..
        } => RuleAction::Revive {
            at_death_spot,
            consume_uses_before_chance,
        },
        RuleActionInput::Knockback { impulse, .. } => {
            if !impulse.is_finite() || !(0.0..=4096.0).contains(&impulse) {
                return Err(format!("{owner}: knockback.impulse must be in [0, 4096]"));
            }
            RuleAction::Knockback { impulse }
        }
        RuleActionInput::StealAmmo { target, clip_bullets } => {
            if clip_bullets == 0 {
                return Err(format!("{owner}: steal_ammo.clip_bullets must be positive"));
            }
            RuleAction::StealAmmo { target, clip_bullets }
        }
        RuleActionInput::ChainDamage { fraction, radius, .. } => {
            if !fraction.is_finite() || !(0.0..=1.0).contains(&fraction) || !radius.is_finite() || !(1.0..=2048.0).contains(&radius) {
                return Err(format!("{owner}: invalid chain_damage fraction or radius"));
            }
            RuleAction::ChainDamage { fraction, radius }
        }
        RuleActionInput::DisarmOrSwitchWeapon {
            switch_weight, drop_weight, ..
        } => {
            if switch_weight == 0 && drop_weight == 0 {
                return Err(format!("{owner}: disarm_or_switch_weapon needs at least one positive weight"));
            }
            RuleAction::DisarmOrSwitchWeapon { switch_weight, drop_weight }
        }
        RuleActionInput::ApplyPreset {
            target,
            preset,
            duration_seconds,
        } => {
            if preset.trim().is_empty() || !duration_seconds.is_finite() || duration_seconds <= 0.0 {
                return Err(format!("{owner}: apply_preset needs non-empty preset and positive duration_seconds"));
            }
            RuleAction::ApplyPreset {
                target,
                preset,
                duration_seconds,
            }
        }
    })
}

fn validate_ring(ring: RingLanding, owner: &str) -> Result<(), String> {
    if ring.radius_units.into_iter().any(|v| !v.is_finite() || v <= 0.0)
        || ring.radius_units[0] > ring.radius_units[1]
        || !ring.floor_probe_units.is_finite()
        || ring.floor_probe_units <= 0.0
        || !(1..=32).contains(&ring.candidate_count)
    {
        return Err(format!("{owner}: invalid RingLanding parameters"));
    }
    Ok(())
}

fn validate_sequence(actions: &[RuleAction], trigger: &RuleTrigger, owner: &str) -> Result<(), String> {
    let mut kinds = BTreeSet::new();
    let mut relocations = 0usize;
    let mut enemy_outcomes = 0usize;

    let has_enemy = matches!(
        trigger,
        RuleTrigger::OnHurt { .. } | RuleTrigger::OnKill { .. } | RuleTrigger::OnHit { .. } | RuleTrigger::OnInspect { .. }
    ) || matches!(
        trigger,
        RuleTrigger::OnLethal { sources } if sources.contains(&LethalSource::EnemyDamage)
    );
    let has_other = matches!(trigger, RuleTrigger::OnInterval { .. });
    let has_bullet_impact = matches!(trigger, RuleTrigger::OnFire {} | RuleTrigger::OnHurt { .. });
    let on_death = matches!(trigger, RuleTrigger::OnDeath {});

    for (idx, action) in actions.iter().enumerate() {
        let key = action.kind_key();
        if on_death && !matches!(action, RuleAction::Revive { .. }) {
            return Err(format!("{owner}.rules[]: on_death only supports 'revive' action (found '{key}')"));
        }
        if !kinds.insert(key) {
            return Err(format!("{owner}.rules[]: duplicate action '{key}' in sequence"));
        }
        let needs_enemy = matches!(
            action,
            RuleAction::TargetControl(_)
                | RuleAction::TemporaryChicken { .. }
                | RuleAction::TemporaryTeamConversion { .. }
                | RuleAction::Knockback { .. }
                | RuleAction::StealAmmo {
                    target: StealAmmoTarget::Enemy,
                    ..
                }
                | RuleAction::ChainDamage { .. }
                | RuleAction::WorldChicken {
                    target: EnemyOrOtherTarget::Enemy,
                    ..
                }
                | RuleAction::SpatialTransfer {
                    target: SpatialTarget::Enemy,
                    ..
                }
                | RuleAction::ViewTurn {
                    target: ViewTurnTarget::Enemy | ViewTurnTarget::Both,
                    ..
                }
                | RuleAction::ApplyPreset {
                    target: SelfOrEnemyTarget::Enemy,
                    ..
                }
        );
        if needs_enemy && !has_enemy {
            return Err(format!("{owner}.rules[]: action '{key}' requires an enemy target"));
        }
        if matches!(trigger, RuleTrigger::OnKill { .. })
            && matches!(
                action,
                RuleAction::Heal {
                    damage_fraction: Some(_),
                    ..
                }
            )
        {
            return Err(format!("{owner}.rules[]: on_kill does not provide hit damage for heal.damage_fraction"));
        }
        if needs_enemy && matches!(trigger, RuleTrigger::OnKill { .. }) {
            match action {
                RuleAction::WorldChicken { .. } => {}
                RuleAction::ChainDamage { .. } => {
                    return Err(format!(
                        "{owner}.rules[]: on_kill does not provide hit damage for '{key}'; use on_hit with include_lethal: true and if.target_alive: false for kill-only chain damage"
                    ));
                }
                _ => return Err(format!("{owner}.rules[]: action '{key}' requires a living target and cannot use on_kill")),
            }
        }
        let needs_other = matches!(
            action,
            RuleAction::WorldChicken {
                target: EnemyOrOtherTarget::Other,
                ..
            } | RuleAction::SpatialTransfer {
                target: SpatialTarget::Other,
                ..
            }
        );
        if needs_other && !has_other {
            return Err(format!("{owner}.rules[]: action '{key}' targeting 'other' requires on_interval"));
        }
        if matches!(action, RuleAction::Revive { .. }) && !on_death {
            return Err(format!("{owner}.rules[]: action 'revive' requires on_death"));
        }
        match action {
            RuleAction::TemporalRewind { .. } => relocations += 1,
            RuleAction::SpatialTransfer { route, .. } => {
                relocations += 1;
                if *route == SpatialRoute::BulletImpact && !has_bullet_impact {
                    return Err(format!("{owner}.rules[]: bullet_impact route requires on_fire or on_hurt"));
                }
                if *route == SpatialRoute::Swap && idx + 1 != actions.len() {
                    return Err(format!("{owner}.rules[]: spatial_transfer(route='swap') must be the final step"));
                }
            }
            RuleAction::ViewTurn { .. } => {
                if idx + 1 != actions.len() {
                    return Err(format!("{owner}.rules[]: view_turn must be the final step"));
                }
            }
            RuleAction::TargetControl(TargetControlEffect::ArmKnifeStrike { .. })
            | RuleAction::TemporaryChicken { .. }
            | RuleAction::TemporaryTeamConversion { .. } => {
                enemy_outcomes += 1;
            }
            _ => {}
        }
    }
    if relocations > 1 {
        return Err(format!("{owner}.rules[]: at most 1 relocation step per branch"));
    }
    if enemy_outcomes > 1 {
        return Err(format!("{owner}.rules[]: at most 1 enemy outcome step per branch"));
    }
    Ok(())
}

impl RuleAction {
    pub fn kind_key(&self) -> &'static str {
        match self {
            Self::TemporalRewind { .. } => "temporal_rewind",
            Self::SpatialTransfer { .. } => "spatial_transfer",
            Self::TargetControl(TargetControlEffect::Hold(_)) => "target_control.hold",
            Self::TargetControl(TargetControlEffect::ArmKnifeStrike { .. }) => "target_control.arm_knife_strike",
            Self::TemporaryChicken { .. } => "temporary_chicken",
            Self::WorldChicken { .. } => "world_chicken",
            Self::BodyScale(_) => "body_scale",
            Self::ViewTurn { .. } => "view_turn",
            Self::TemporaryTeamConversion { .. } => "temporary_team_conversion",
            Self::VisualInvisibility { .. } => "visual_invisibility",
            Self::GrantLoadout { .. } => "grant_loadout",
            Self::Heal { .. } => "heal",
            Self::Invulnerable { .. } => "invulnerable",
            Self::Revive { .. } => "revive",
            Self::Knockback { .. } => "knockback",
            Self::StealAmmo { .. } => "steal_ammo",
            Self::ChainDamage { .. } => "chain_damage",
            Self::DisarmOrSwitchWeapon { .. } => "disarm_or_switch_weapon",
            Self::ApplyPreset { .. } => "apply_preset",
        }
    }

    pub fn is_warmup_forbidden_recipe_action(&self) -> bool {
        matches!(
            self,
            Self::TemporalRewind { .. }
                | Self::SpatialTransfer { .. }
                | Self::TargetControl(_)
                | Self::TemporaryChicken { .. }
                | Self::WorldChicken { .. }
                | Self::BodyScale(_)
                | Self::ViewTurn { .. }
                | Self::TemporaryTeamConversion { .. }
                | Self::VisualInvisibility { .. }
        )
    }
}

impl EventRule {
    /// Whether the rule can activate for this team before runtime predicates and chance are evaluated.
    pub fn is_active_for_team(&self, is_t: bool) -> bool {
        self.chance > 0.0
            && match self.condition.and_then(|condition| condition.self_team) {
                None => true,
                Some(RuleTeam::Terrorists) => is_t,
                Some(RuleTeam::CounterTerrorists) => !is_t,
            }
    }

    pub fn iter_actions(&self) -> Vec<&RuleAction> {
        match &self.action_plan {
            RuleActionPlan::Steps(steps) => steps.iter().collect(),
            RuleActionPlan::PickBranch(branches) => branches.iter().flat_map(|b| b.actions.iter()).collect(),
        }
    }
}

/// Resolve rules across layers (low -> high priority):
/// - `RulesPolicy::Replace` clears accumulated lower rules before adding the overlay layer's rules.
/// - Within any rule carrying a non-empty `slot`, higher-priority active layer replaces all lower rules sharing that `slot`.
pub fn compose_rules<'a>(layers: impl IntoIterator<Item = (RulesPolicy, &'a [EventRule], bool)>) -> Vec<EventRule> {
    compose_rule_entries(layers.into_iter().map(|(policy, rules, clear)| ((), policy, rules, clear)))
        .into_iter()
        .map(|(_, _, rule)| rule.clone())
        .collect()
}

pub(super) fn compose_rule_entries<'a, K: Copy>(
    layers: impl IntoIterator<Item = (K, RulesPolicy, &'a [EventRule], bool)>,
) -> Vec<(K, usize, &'a EventRule)> {
    let mut active: Vec<(K, usize, &EventRule)> = Vec::new();
    for (source, policy, rules, clear_all) in layers {
        if clear_all || policy == RulesPolicy::Replace {
            active.clear();
        }
        if rules.is_empty() {
            continue;
        }
        let claimed_slots: BTreeSet<&str> = rules.iter().filter_map(|r| r.slot.as_deref()).collect();
        if !claimed_slots.is_empty() {
            active.retain(|(_, _, existing)| existing.slot.as_deref().is_none_or(|s| !claimed_slots.contains(s)));
        }
        active.extend(rules.iter().enumerate().map(|(index, rule)| (source, index, rule)));
    }
    active
}
