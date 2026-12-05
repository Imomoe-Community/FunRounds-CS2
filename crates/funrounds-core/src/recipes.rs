// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::Mode;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct TimedAbility {
    /// How long the effect lasts.
    #[cfg_attr(feature = "schema", schemars(range(min = 0.1, max = 10.0)))]
    pub duration_seconds: f32,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SpatialTransfer {
    /// Move behind the target without moving the target.
    BehindTarget {},
    /// Choose a relocation route in each recipe branch.
    Routes {
        #[serde(default)]
        bullet_impact: Option<ImpactLanding>,
        #[serde(default)]
        near_origin: Option<RingLanding>,
        #[serde(default)]
        near_player: Option<RingLanding>,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ImpactLanding {
    /// Maximum distance from the original muzzle to the impact.
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::positive))]
    pub max_distance_units: f32,
    /// How far below the arrival candidate to look for support.
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::positive))]
    pub floor_probe_units: f32,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RingLanding {
    /// Inclusive horizontal radius range in game units, in ascending order.
    #[cfg_attr(feature = "schema", schemars(transform = positive_pair))]
    pub radius_units: [f32; 2],
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::positive))]
    pub floor_probe_units: f32,
    /// Maximum points to check. Each can perform multiple native sweeps and
    /// an occupancy scan in one game tick; 32 bounds that synchronous work.
    #[cfg_attr(feature = "schema", schemars(range(min = 1, max = 32)))]
    pub candidate_count: u8,
}

impl RingLanding {
    fn valid(self) -> bool {
        self.radius_units.into_iter().all(positive)
            && self.radius_units[0] <= self.radius_units[1]
            && positive(self.floor_probe_units)
            && (1..=32).contains(&self.candidate_count)
    }
}

fn positive(value: f32) -> bool {
    value.is_finite() && value > 0.0
}

#[cfg(feature = "schema")]
fn positive_pair(schema: &mut schemars::Schema) {
    schema.insert("items".into(), serde_json::json!({"type":"number","format":"float","exclusiveMinimum":0}));
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct WorldChicken {
    pub placement: RingLanding,
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::positive))]
    pub ttl_seconds: f32,
    /// Maximum owned chickens; cannot exceed max_total_world.
    pub max_owned: NonZeroU32,
    pub max_total_world: NonZeroU32,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct BodyScale {
    /// Inclusive model multiplier range in ascending order; 1.0 is the stock size.
    #[cfg_attr(feature = "schema", schemars(transform = positive_pair))]
    pub scale: [f32; 2],
    /// Duration in game seconds.
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::positive))]
    pub duration_seconds: f32,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ViewTurn {
    /// Inclusive signed yaw delta range in degrees. Pitch is unchanged.
    #[cfg_attr(feature = "schema", schemars(transform = yaw_delta_range))]
    pub yaw_delta_degrees: [f32; 2],
}

#[cfg(feature = "schema")]
fn yaw_delta_range(schema: &mut schemars::Schema) {
    schema.insert(
        "items".into(),
        serde_json::json!({"type":"number","format":"float","minimum":-180,"maximum":180}),
    );
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SpatialRoute {
    #[default]
    BehindTarget,
    BulletImpact,
    NearOrigin,
    NearPlayer,
    Swap,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SpatialTarget {
    #[serde(rename = "self")]
    Actor,
    Enemy,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Relocation {
    BehindTarget,
    BulletImpact(ImpactLanding),
    NearOrigin(RingLanding),
    NearPlayer(RingLanding, SpatialTarget),
    Swap,
}

impl SpatialTransfer {
    fn route(self, route: SpatialRoute, target: SpatialTarget) -> Option<Relocation> {
        match (self, route, target) {
            (Self::BehindTarget {}, SpatialRoute::BehindTarget, SpatialTarget::Enemy) => Some(Relocation::BehindTarget),
            (Self::Routes { bullet_impact, .. }, SpatialRoute::BulletImpact, SpatialTarget::Actor) => bullet_impact.map(Relocation::BulletImpact),
            (Self::Routes { near_origin, .. }, SpatialRoute::NearOrigin, SpatialTarget::Actor) => near_origin.map(Relocation::NearOrigin),
            (Self::Routes { near_player, .. }, SpatialRoute::NearPlayer, SpatialTarget::Enemy | SpatialTarget::Other) => {
                near_player.map(|settings| Relocation::NearPlayer(settings, target))
            }
            (Self::Routes { .. }, SpatialRoute::Swap, SpatialTarget::Enemy) => Some(Relocation::Swap),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(transform = crate::config::target_control_requires_effect))]
pub struct TargetControl {
    /// Movement and fire restrictions that a hold step can apply.
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    #[serde(default, deserialize_with = "crate::config::present")]
    pub hold: Option<Hold>,
    /// Time allowed for the actor's next physical knife hit against the target.
    #[cfg_attr(feature = "schema", schemars(range(min = 0.1, max = 10.0), transform = crate::config::non_null))]
    #[serde(default, deserialize_with = "crate::config::present")]
    pub strike_window_seconds: Option<f32>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(transform = crate::config::hold_requires_restriction))]
pub struct Hold {
    /// How long the restrictions last.
    #[cfg_attr(feature = "schema", schemars(range(min = 0.1, max = 10.0)))]
    pub duration_seconds: f32,
    /// Prevent the target from moving.
    pub movement: bool,
    /// Prevent the target from firing.
    pub fire: bool,
}

pub type Recipes = BTreeMap<String, Vec<RecipeBranch>>;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RecipeBranch {
    /// A unique branch ID within this recipe.
    #[cfg_attr(feature = "schema", schemars(regex(pattern = "^[A-Za-z0-9_-]+$")))]
    pub id: String,
    /// Relative selection weight among the branches that can run.
    #[cfg_attr(feature = "schema", schemars(range(min = 1, max = 100)))]
    pub weight: u8,
    /// Steps in execution order.
    #[cfg_attr(feature = "schema", schemars(length(min = 1)))]
    pub steps: Vec<RecipeStep>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "ability", rename_all = "snake_case", deny_unknown_fields)]
pub enum RecipeStep {
    TemporalRewind {
        target: SelfTarget,
    },
    SpatialTransfer {
        target: SpatialTarget,
        #[serde(default)]
        route: SpatialRoute,
    },
    TargetControl {
        target: EnemyTarget,
        effect: ControlEffect,
    },
    TemporaryChicken {
        target: EnemyTarget,
    },
    WorldChicken {
        target: EnemyTarget,
    },
    BodyScale {
        target: SelfTarget,
    },
    ViewTurn {
        target: ViewTurnTarget,
    },
    TemporaryTeamConversion {
        target: EnemyTarget,
    },
    VisualInvisibility {
        target: SelfTarget,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SelfTarget {
    #[serde(rename = "self")]
    Actor,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum EnemyTarget {
    Enemy,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ViewTurnTarget {
    #[serde(rename = "self")]
    Actor,
    Enemy,
    Both,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ControlEffect {
    Hold,
    ArmKnifeStrike,
}

/// A step resolved against this mode's atomic ability settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AbilityStep {
    Rewind(crate::TemporalRewind),
    Transfer(Relocation),
    Hold(Hold),
    ArmKnifeStrike(f32),
    Chicken(f32),
    WorldChicken(WorldChicken),
    BodyScale(BodyScale),
    ViewTurn(ViewTurn, ViewTurnTarget),
    TeamConversion(f32),
    Invisibility(f32),
}

impl RecipeStep {
    pub fn needs_enemy(self) -> bool {
        match self {
            Self::TemporalRewind { .. } | Self::VisualInvisibility { .. } | Self::BodyScale { .. } => false,
            Self::SpatialTransfer { target, .. } => target == SpatialTarget::Enemy,
            Self::ViewTurn { target } => target != ViewTurnTarget::Actor,
            _ => true,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::TemporalRewind { .. } => "temporal_rewind",
            Self::SpatialTransfer { .. } => "spatial_transfer",
            Self::TargetControl {
                effect: ControlEffect::Hold, ..
            } => "target_control.hold",
            Self::TargetControl {
                effect: ControlEffect::ArmKnifeStrike,
                ..
            } => "target_control.strike_window_seconds",
            Self::TemporaryChicken { .. } => "temporary_chicken",
            Self::WorldChicken { .. } => "world_chicken",
            Self::BodyScale { .. } => "body_scale",
            Self::ViewTurn { .. } => "view_turn",
            Self::TemporaryTeamConversion { .. } => "temporary_team_conversion",
            Self::VisualInvisibility { .. } => "visual_invisibility",
        }
    }

    pub fn resolve(self, mode: &Mode) -> Option<AbilityStep> {
        match self {
            Self::TemporalRewind { .. } => mode.temporal_rewind.map(AbilityStep::Rewind),
            Self::SpatialTransfer { target, route } => mode.spatial_transfer?.route(route, target).map(AbilityStep::Transfer),
            Self::TargetControl {
                effect: ControlEffect::Hold, ..
            } => mode.target_control?.hold.map(AbilityStep::Hold),
            Self::TargetControl {
                effect: ControlEffect::ArmKnifeStrike,
                ..
            } => mode.target_control?.strike_window_seconds.map(AbilityStep::ArmKnifeStrike),
            Self::TemporaryChicken { .. } => mode.temporary_chicken.map(|value| AbilityStep::Chicken(value.duration_seconds)),
            Self::WorldChicken { .. } => mode.world_chicken.map(AbilityStep::WorldChicken),
            Self::BodyScale { .. } => mode.body_scale.map(AbilityStep::BodyScale),
            Self::ViewTurn { target } => mode.view_turn.map(|settings| AbilityStep::ViewTurn(settings, target)),
            Self::TemporaryTeamConversion { .. } => mode
                .temporary_team_conversion
                .map(|value| AbilityStep::TeamConversion(value.duration_seconds)),
            Self::VisualInvisibility { .. } => mode.visual_invisibility.map(|value| AbilityStep::Invisibility(value.duration_seconds)),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct Triggers {
    /// Run a recipe when the player presses Inspect with a matching weapon.
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    #[serde(default, deserialize_with = "crate::config::present")]
    pub inspect: Option<InspectTrigger>,
    /// Roll for a recipe after the player loses health and survives.
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    #[serde(default, deserialize_with = "crate::config::present")]
    pub on_hurt: Option<HurtTrigger>,
    /// Save the actor from a lethal hit and run an available recipe.
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    #[serde(default, deserialize_with = "crate::config::present")]
    pub on_lethal: Option<LethalTrigger>,
    /// After one real firearm discharge.
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    #[serde(default, deserialize_with = "crate::config::present")]
    pub on_fire: Option<FireTrigger>,
    /// Roll after actual health loss to an enemy that survives.
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    #[serde(default, deserialize_with = "crate::config::present")]
    pub on_hit: Option<HitTrigger>,
    /// Periodically choose a living pair for a recipe.
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    #[serde(default, deserialize_with = "crate::config::present")]
    pub interval: Option<IntervalTrigger>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FireTrigger {
    pub recipe: String,
    #[cfg_attr(feature = "schema", schemars(range(min = 1, max = 100)))]
    pub chance_percent: u8,
    #[cfg_attr(feature = "schema", schemars(range(min = 0.0)))]
    pub cooldown_seconds: f32,
    pub uses_per_life: EventLifeLimit,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct HitTrigger {
    pub source: HurtSource,
    pub recipe: String,
    #[cfg_attr(feature = "schema", schemars(range(min = 1, max = 100)))]
    pub chance_percent: u8,
    #[cfg_attr(feature = "schema", schemars(range(min = 0.0)))]
    pub cooldown_seconds: f32,
    pub uses_per_life: EventLifeLimit,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct IntervalTrigger {
    pub recipe: String,
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::positive))]
    pub interval_seconds: f32,
    pub team_relation: TeamRelation,
    #[cfg_attr(feature = "schema", schemars(range(min = 0.0)))]
    pub cooldown_seconds: f32,
    pub uses_per_life: EventLifeLimit,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum TeamRelation {
    Any,
    Ally,
    Enemy,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct InspectTrigger {
    /// Which equipped weapon can activate the trigger.
    pub with: InspectWeapon,
    /// The recipe to run.
    pub recipe: String,
    /// Time after a successful recipe before this trigger can run again.
    #[cfg_attr(feature = "schema", schemars(range(min = 0.0, max = 300.0)))]
    pub cooldown_seconds: f32,
    /// Successful uses allowed per life. Null means unlimited.
    pub uses_per_life: LifeLimit,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct HurtTrigger {
    /// Which enemy damage can activate the trigger.
    pub source: HurtSource,
    /// Probability of activating the recipe after a qualifying hit.
    #[cfg_attr(feature = "schema", schemars(range(min = 1, max = 100)))]
    pub chance_percent: u8,
    /// The recipe to run.
    pub recipe: String,
    /// Time after a successful recipe before this trigger can run again.
    #[cfg_attr(feature = "schema", schemars(range(min = 0.0, max = 300.0)))]
    pub cooldown_seconds: f32,
    /// Successful uses allowed per life. Null means unlimited.
    pub uses_per_life: LifeLimit,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum InspectWeapon {
    Knife,
    AnyWeapon,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum HurtSource {
    DirectFirearm,
    EnemyDamage,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LethalTrigger {
    pub recipe: String,
    #[cfg_attr(feature = "schema", schemars(schema_with = "lethal_sources_schema"))]
    pub sources: Vec<LethalSource>,
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::positive))]
    pub cooldown_seconds: f32,
    pub uses_per_life: NonZeroU32,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum LethalSource {
    EnemyDamage,
    Fall,
    Burn,
}

#[cfg(feature = "schema")]
fn lethal_sources_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type":"array","minItems":1,"uniqueItems":true,"items":generator.subschema_for::<LethalSource>()})
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum LifeLimit {
    Limited(#[cfg_attr(feature = "schema", schemars(range(min = 1, max = 100)))] u8),
    Unlimited(()),
}

impl LifeLimit {
    pub fn allows(self, used: u8) -> bool {
        match self {
            Self::Limited(limit) => used < limit,
            Self::Unlimited(()) => true,
        }
    }

    pub fn maximum(self) -> Option<u32> {
        match self {
            Self::Limited(limit) => Some(u32::from(limit)),
            Self::Unlimited(()) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum EventLifeLimit {
    Limited(NonZeroU32),
    Unlimited(()),
}

impl EventLifeLimit {
    pub fn maximum(self) -> Option<u32> {
        match self {
            Self::Limited(limit) => Some(limit.get()),
            Self::Unlimited(()) => None,
        }
    }
}

impl Triggers {
    pub fn recipe_ids(&self) -> impl Iterator<Item = &str> {
        self.recipe_refs().map(|(_, recipe)| recipe)
    }

    fn recipe_refs(&self) -> impl Iterator<Item = (&'static str, &str)> {
        self.inspect
            .iter()
            .map(|v| ("inspect", v.recipe.as_str()))
            .chain(self.on_hurt.iter().map(|v| ("on_hurt", v.recipe.as_str())))
            .chain(self.on_lethal.iter().map(|v| ("on_lethal", v.recipe.as_str())))
            .chain(self.on_fire.iter().map(|v| ("on_fire", v.recipe.as_str())))
            .chain(self.on_hit.iter().map(|v| ("on_hit", v.recipe.as_str())))
            .chain(self.interval.iter().map(|v| ("interval", v.recipe.as_str())))
    }
}

pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

pub(crate) fn validate(mode: &Mode) -> Result<(), String> {
    if let Some(SpatialTransfer::Routes {
        bullet_impact,
        near_origin,
        near_player,
    }) = mode.spatial_transfer
        && (bullet_impact.is_some_and(|v| !positive(v.max_distance_units) || !positive(v.floor_probe_units))
            || near_origin.is_some_and(|v| !v.valid())
            || near_player.is_some_and(|v| !v.valid()))
    {
        return Err("spatial_transfer requires valid routes, finite ordered ranges and a bounded candidate_count".into());
    }
    if mode
        .world_chicken
        .is_some_and(|v| !v.placement.valid() || !positive(v.ttl_seconds) || v.max_owned > v.max_total_world)
    {
        return Err("world_chicken needs valid placement, a positive finite TTL and max_owned <= max_total_world".into());
    }
    if mode.temporal_rewind.is_some_and(|v| !(0.0 < v.seconds_ago && v.seconds_ago <= 10.0)) {
        return Err("temporal_rewind.seconds_ago must be finite and in (0, 10]".into());
    }
    let duration = |v: f32| (0.1..=10.0).contains(&v);
    for (key, settings) in [
        ("temporary_chicken", mode.temporary_chicken),
        ("temporary_team_conversion", mode.temporary_team_conversion),
        ("visual_invisibility", mode.visual_invisibility),
    ] {
        if settings.is_some_and(|v| !duration(v.duration_seconds)) {
            return Err(format!("{key}.duration_seconds must be finite and in [0.1, 10]"));
        }
    }
    if let Some(control) = mode.target_control {
        if control.hold.is_none() && control.strike_window_seconds.is_none() {
            return Err("target_control requires hold or strike_window_seconds".into());
        }
        if control.hold.is_some_and(|v| !duration(v.duration_seconds) || !(v.movement || v.fire)) {
            return Err("target_control.hold requires a duration in [0.1, 10] and movement or fire".into());
        }
        if control.strike_window_seconds.is_some_and(|v| !duration(v)) {
            return Err("target_control.strike_window_seconds must be finite and in [0.1, 10]".into());
        }
    }
    if mode
        .body_scale
        .is_some_and(|v| !v.scale.into_iter().all(positive) || v.scale[0] > v.scale[1] || !positive(v.duration_seconds))
    {
        return Err("body_scale requires positive finite multipliers in ascending order and a positive finite duration".into());
    }
    if let Some(ViewTurn {
        yaw_delta_degrees: [min, max],
    }) = mode.view_turn
        && (!(-180.0..=180.0).contains(&min) || !(-180.0..=180.0).contains(&max) || min > max || (min == 0.0 && max == 0.0))
    {
        return Err("view_turn.yaw_delta_degrees requires an ordered range in [-180, 180] with a nonzero angle".into());
    }
    for (id, branches) in &mode.recipes {
        if !valid_id(id) || branches.is_empty() {
            return Err(format!("recipe {id:?} needs an ASCII ID and at least one branch"));
        }
        let mut ids = BTreeSet::new();
        for branch in branches {
            if !valid_id(&branch.id) || !ids.insert(&branch.id) || !(1..=100).contains(&branch.weight) || branch.steps.is_empty() {
                return Err(format!(
                    "recipe {id:?}: branch {:?} needs a unique ASCII ID, a weight in [1, 100] and at least one step",
                    branch.id
                ));
            }
            let mut abilities = BTreeSet::new();
            let mut relocation = false;
            let mut enemy_outcome = false;
            for (index, &step) in branch.steps.iter().enumerate() {
                let key = step.key();
                let Some(resolved) = step.resolve(mode) else {
                    return Err(format!("recipe {id:?}, branch {:?}: missing ability {key}", branch.id));
                };
                if matches!(resolved, AbilityStep::Transfer(Relocation::Swap)) && index + 1 != branch.steps.len() {
                    return Err(format!("recipe {id:?}, branch {:?}: swap must be the last step", branch.id));
                }
                if matches!(resolved, AbilityStep::ViewTurn(..)) && index + 1 != branch.steps.len() {
                    return Err(format!("recipe {id:?}, branch {:?}: view_turn must be the last step", branch.id));
                }
                if !abilities.insert(key)
                    || (matches!(resolved, AbilityStep::Rewind(_) | AbilityStep::Transfer(_)) && std::mem::replace(&mut relocation, true))
                    || (matches!(
                        resolved,
                        AbilityStep::ArmKnifeStrike(_) | AbilityStep::Chicken(_) | AbilityStep::TeamConversion(_)
                    ) && std::mem::replace(&mut enemy_outcome, true))
                {
                    return Err(format!("recipe {id:?}, branch {:?}: conflicting step {key}", branch.id));
                }
            }
        }
    }
    let triggers = &mode.triggers;
    for (key, id) in triggers.recipe_refs() {
        if !mode.recipes.contains_key(id) {
            return Err(format!("triggers.{key}: unknown recipe {id:?}"));
        }
    }
    for (key, cooldown, limit) in triggers
        .inspect
        .iter()
        .map(|v| ("inspect", v.cooldown_seconds, v.uses_per_life))
        .chain(triggers.on_hurt.iter().map(|v| ("on_hurt", v.cooldown_seconds, v.uses_per_life)))
    {
        if !(0.0..=300.0).contains(&cooldown) || matches!(limit, LifeLimit::Limited(0 | 101..=u8::MAX)) {
            return Err(format!(
                "triggers.{key}: cooldown_seconds must be in [0, 300] and uses_per_life must be null or in [1, 100]"
            ));
        }
    }
    for (id, cooldown) in [
        ("on_fire", triggers.on_fire.as_ref().map(|v| v.cooldown_seconds)),
        ("on_hit", triggers.on_hit.as_ref().map(|v| v.cooldown_seconds)),
        ("interval", triggers.interval.as_ref().map(|v| v.cooldown_seconds)),
    ] {
        if cooldown.is_some_and(|v| !v.is_finite() || v < 0.0) {
            return Err(format!("triggers.{id}.cooldown_seconds must be finite and nonnegative"));
        }
    }
    for (id, chance) in [
        ("on_hurt", triggers.on_hurt.as_ref().map(|v| v.chance_percent)),
        ("on_hit", triggers.on_hit.as_ref().map(|v| v.chance_percent)),
        ("on_fire", triggers.on_fire.as_ref().map(|v| v.chance_percent)),
    ] {
        if chance.is_some_and(|v| !(1..=100).contains(&v)) {
            return Err(format!("triggers.{id}.chance_percent must be in [1, 100]"));
        }
    }
    if let Some(v) = &triggers.on_lethal {
        if !positive(v.cooldown_seconds) {
            return Err("triggers.on_lethal.cooldown_seconds must be positive and finite".into());
        }
        if v.sources.is_empty() || v.sources.iter().enumerate().any(|(index, source)| v.sources[..index].contains(source)) {
            return Err("triggers.on_lethal.sources must be nonempty and contain no duplicates".into());
        }
    }
    if let Some(fire) = &triggers.on_fire
        && mode.recipes[&fire.recipe].iter().flat_map(|branch| &branch.steps).any(|step| {
            step.needs_enemy()
                || matches!(
                    step,
                    RecipeStep::SpatialTransfer {
                        target: SpatialTarget::Other,
                        ..
                    }
                )
        })
    {
        return Err("triggers.on_fire has no target player; use a self-targeted recipe".into());
    }
    for id in triggers
        .inspect
        .iter()
        .map(|v| &v.recipe)
        .chain(triggers.on_hurt.iter().map(|v| &v.recipe))
        .chain(triggers.on_lethal.iter().map(|v| &v.recipe))
        .chain(triggers.on_hit.iter().map(|v| &v.recipe))
    {
        if mode.recipes[id].iter().flat_map(|branch| &branch.steps).any(|step| {
            matches!(
                step,
                RecipeStep::SpatialTransfer {
                    route: SpatialRoute::BulletImpact,
                    ..
                } | RecipeStep::SpatialTransfer {
                    target: SpatialTarget::Other,
                    ..
                }
            )
        }) {
            return Err(format!(
                "recipe {id:?} requires a shot impact or interval target that this trigger does not provide"
            ));
        }
    }
    if let Some(interval) = &triggers.interval {
        if !positive(interval.interval_seconds) {
            return Err("triggers.interval.interval_seconds must be positive and finite".into());
        }
        if mode.recipes[&interval.recipe].iter().flat_map(|branch| &branch.steps).any(|step| {
            step.needs_enemy()
                || matches!(
                    step,
                    RecipeStep::SpatialTransfer {
                        route: SpatialRoute::BulletImpact,
                        ..
                    }
                )
        }) {
            return Err("triggers.interval provides an other player, not an enemy or shot impact".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::{Capabilities, Config, Mode};
    use serde_json::{Value, json};

    fn fixture() -> Value {
        json!({
            "defaults": {
                "abilities": {
                    "temporal_rewind": {"seconds_ago": 2, "leave_chicken": true},
                    "visual_invisibility": {"duration_seconds": 1}
                },
                "recipes": {"escape": [
                    {"id":"rewind", "weight": 2, "steps": [{"ability":"temporal_rewind","target":"self"}]},
                    {"id":"cloak", "weight": 1, "steps": [{"ability":"visual_invisibility","target":"self"}]}
                ]},
                "triggers": {"inspect":{"recipe":"escape","with":"knife","cooldown_seconds":0,"uses_per_life":null}}
            },
            "modes": [{"id":"test", "enabled":true, "name":"Test", "description":"Trigger test"}]
        })
    }

    fn parse(value: &Value) -> Result<Mode, String> {
        Ok(Config::parse(&value.to_string())?.modes.remove(0))
    }

    #[test]
    fn lethal_trigger_requires_named_sources_and_a_finite_opportunity() {
        let mut config = fixture();
        let valid = json!({"recipe":"escape","sources":["enemy_damage","fall","burn"],"cooldown_seconds":8,"uses_per_life":1});
        config["defaults"]["triggers"]["on_lethal"] = valid.clone();
        let mode = parse(&config).unwrap();
        assert!(Capabilities::default().missing_for(&mode).contains(&"triggers.on_lethal"));
        for (key, value) in [
            ("sources", json!([])),
            ("sources", json!(["fall", "fall"])),
            ("recipe", json!("missing")),
            ("uses_per_life", json!(null)),
            ("cooldown_seconds", json!(0)),
            ("chance_percent", json!(50)),
        ] {
            let mut trigger = valid.clone();
            trigger[key] = value;
            config["defaults"]["triggers"]["on_lethal"] = trigger;
            assert!(parse(&config).is_err(), "{key}");
        }
    }

    #[test]
    fn shot_and_interval_routes_require_their_actual_trigger_context() {
        let mut config = fixture();
        config["modes"][0]["abilities"] = json!({"spatial_transfer":{
            "kind":"routes","bullet_impact":{"max_distance_units":300,"floor_probe_units":48},
            "near_player":{"radius_units":[48,96],"floor_probe_units":32,"candidate_count":8}
        }});
        config["modes"][0]["recipes"] = json!({"move":[
            {"id":"impact","weight":1,"steps":[{"ability":"spatial_transfer","route":"bullet_impact","target":"self"}]}
        ]});
        config["modes"][0]["triggers"] = json!({"on_fire":{
            "recipe":"move","chance_percent":100,"cooldown_seconds":0,"uses_per_life":1
        }});
        assert!(parse(&config).is_ok());
        config["modes"][0]["triggers"] = json!({"interval":{
            "recipe":"move","interval_seconds":1,"team_relation":"enemy","cooldown_seconds":0,"uses_per_life":null
        }});
        assert!(parse(&config).unwrap_err().contains("not an enemy or shot impact"));
        config["modes"][0]["recipes"]["move"][0]["steps"][0] = json!({"ability":"spatial_transfer","route":"near_player","target":"other"});
        assert!(parse(&config).is_ok());
        config["modes"][0]["abilities"]["spatial_transfer"]["near_player"]["radius_units"] = json!([96, 48]);
        assert!(parse(&config).is_err());
    }

    #[test]
    fn swap_uses_a_living_enemy_context_and_finishes_the_branch() {
        let mut config = fixture();
        config["modes"][0]["abilities"] = json!({"spatial_transfer":{"kind":"routes"}});
        let swap = json!({"ability":"spatial_transfer","route":"swap","target":"enemy"});
        config["modes"][0]["recipes"] = json!({"switch":[
            {"id":"swap","weight":1,"steps":[{"ability":"visual_invisibility","target":"self"}, swap.clone()]}
        ]});
        config["modes"][0]["triggers"] = json!({"on_hit":{
            "recipe":"switch","source":"enemy_damage","chance_percent":100,"cooldown_seconds":0,"uses_per_life":1
        }});
        assert!(
            parse(&config)
                .unwrap()
                .recipe_abilities()
                .any(|step| matches!(step, super::AbilityStep::Transfer(super::Relocation::Swap)))
        );
        let steps = config["modes"][0]["recipes"]["switch"][0]["steps"].as_array_mut().unwrap();
        steps.swap(0, 1);
        assert!(parse(&config).unwrap_err().contains("swap must be the last step"));
        config["modes"][0]["recipes"]["switch"][0]["steps"] = json!([swap]);
        config["modes"][0]["triggers"] = json!({"on_fire":{
            "recipe":"switch","chance_percent":100,"cooldown_seconds":0,"uses_per_life":null
        }});
        assert!(parse(&config).is_err());
    }

    #[test]
    fn view_turn_targets_follow_trigger_context_and_yaw_is_configurable() {
        let mut config = fixture();
        config["modes"][0]["abilities"] = json!({"view_turn":{"yaw_delta_degrees":[-135,-60]}});
        config["modes"][0]["recipes"] = json!({"turn":[
            {"id":"turn","weight":1,"steps":[{"ability":"view_turn","target":"both"}]}
        ]});
        config["modes"][0]["triggers"] = json!({"on_hit":{
            "recipe":"turn","source":"enemy_damage","chance_percent":100,"cooldown_seconds":0,"uses_per_life":null
        }});
        assert!(parse(&config).unwrap().recipe_abilities().any(|step| matches!(
            step,
            super::AbilityStep::ViewTurn(
                super::ViewTurn {
                    yaw_delta_degrees: [-135.0, -60.0]
                },
                super::ViewTurnTarget::Both
            )
        )));
        config["modes"][0]["triggers"] = json!({"on_fire":{
            "recipe":"turn","chance_percent":100,"cooldown_seconds":0,"uses_per_life":null
        }});
        assert!(parse(&config).is_err());
        config["modes"][0]["recipes"]["turn"][0]["steps"][0]["target"] = json!("self");
        assert!(parse(&config).is_ok());
        for invalid in [json!([0, 0]), json!([90, -90]), json!([-181, -45])] {
            config["modes"][0]["abilities"]["view_turn"]["yaw_delta_degrees"] = invalid;
            assert!(parse(&config).unwrap_err().contains("view_turn.yaw_delta_degrees"));
        }
    }

    #[test]
    fn new_gameplay_values_have_no_extra_cap_but_keep_ordering_and_query_budget() {
        let mut config = fixture();
        config["modes"][0]["abilities"] = json!({
            "world_chicken":{"placement":{"radius_units":[10000,12000],"floor_probe_units":1000,"candidate_count":32},
                "ttl_seconds":121,"max_owned":300,"max_total_world":500}
        });
        config["modes"][0]["recipes"] = json!({"call":[
            {"id":"chicken","weight":1,"steps":[{"ability":"world_chicken","target":"enemy"}]}
        ]});
        config["modes"][0]["triggers"] = json!({"on_hit":{
            "recipe":"call","source":"enemy_damage","chance_percent":100,"cooldown_seconds":500,"uses_per_life":300
        }});
        assert!(parse(&config).is_ok());
        let world = &mut config["modes"][0]["abilities"]["world_chicken"];
        world["max_owned"] = json!(501);
        assert!(parse(&config).unwrap_err().contains("max_owned <= max_total_world"));
        config["modes"][0]["abilities"]["world_chicken"]["max_owned"] = json!(300);
        config["modes"][0]["abilities"]["world_chicken"]["placement"]["candidate_count"] = json!(33);
        assert!(parse(&config).is_err());
    }

    #[test]
    fn hurt_body_scale_resolves_only_a_valid_self_multiplier_range() {
        let mut value = fixture();
        value["modes"][0]["abilities"] = json!({"body_scale":{"scale":[0.9,1.1],"duration_seconds":5}});
        value["modes"][0]["recipes"] = json!({"resize":[
            {"id":"resize","weight":1,"steps":[{"ability":"body_scale","target":"self"}]}
        ]});
        value["modes"][0]["triggers"] = json!({"on_hurt":{
            "recipe":"resize","source":"enemy_damage","chance_percent":100,"cooldown_seconds":0,"uses_per_life":null
        }});
        let mode = parse(&value).unwrap();
        assert!(matches!(
            mode.recipes["resize"][0].steps[0].resolve(&mode),
            Some(super::AbilityStep::BodyScale(super::BodyScale {
                scale: [0.9, 1.1],
                duration_seconds: 5.0
            }))
        ));
        for scale in [json!([1.1, 0.9]), json!([0, 1.0]), json!([0.9, -1.0])] {
            value["modes"][0]["abilities"]["body_scale"]["scale"] = scale;
            assert!(parse(&value).unwrap_err().contains("body_scale"));
        }
        value["modes"][0]["abilities"]["body_scale"]["scale"] = json!([0.9, 0.9]);
        value["modes"][0]["abilities"]["body_scale"]["duration_seconds"] = json!(0);
        assert!(parse(&value).unwrap_err().contains("body_scale"));
        value["modes"][0]["abilities"]["body_scale"]["duration_seconds"] = json!(5);
        assert!(parse(&value).is_ok());
        value["modes"][0]["recipes"]["resize"][0]["steps"][0]["target"] = json!("enemy");
        assert!(parse(&value).is_err());
    }

    #[test]
    fn recipe_blocks_and_ability_leaves_replace_or_clear() {
        let mut config = fixture();
        let mode = parse(&config).unwrap();
        assert!(mode.temporal_rewind.unwrap().leave_chicken);
        assert_eq!(mode.recipes["escape"].len(), 2);
        assert!(mode.triggers.inspect.is_some());
        config["modes"][0]["abilities"] = json!({
            "temporal_rewind":{"seconds_ago": 3},
            "visual_invisibility":null
        });
        config["modes"][0]["recipes"] = json!({"new":[
            {"id":"rewind","weight":1,"steps":[{"ability":"temporal_rewind","target":"self"}]}
        ]});
        config["modes"][0]["triggers"] = json!({"on_hurt":{
            "recipe":"new","source":"enemy_damage","chance_percent":100,"cooldown_seconds":300,"uses_per_life":1
        }});
        let mode = parse(&config).unwrap();
        assert!(!mode.temporal_rewind.unwrap().leave_chicken);
        assert_eq!(mode.temporal_rewind.unwrap().seconds_ago, 3.0);
        assert!(mode.visual_invisibility.is_none() && mode.triggers.inspect.is_none());
        assert!(!mode.recipes.contains_key("escape"));
        config["modes"][0]["recipes"] = json!(false);
        config["modes"][0]["triggers"] = Value::Null;
        assert!(parse(&config).unwrap().recipes.is_empty());
    }

    #[test]
    fn rejects_unsupported_inputs_and_unresolvable_steps() {
        for (path, value) in [
            ("/defaults/triggers/inspect/recipe", json!("absent")),
            ("/defaults/triggers/inspect/uses_per_life", json!(0)),
            ("/defaults/triggers/inspect/cooldown_seconds", json!(301)),
            ("/defaults/recipes/escape", json!([])),
            ("/defaults/recipes/escape/0/steps", json!([])),
            ("/defaults/recipes/escape/0/weight", json!(101)),
            ("/defaults/recipes/escape/0/steps/0/target", json!("enemy")),
            ("/defaults/recipes/escape/1/id", json!("rewind")),
            ("/defaults/abilities/temporal_rewind", json!(false)),
            ("/defaults/abilities/temporal_rewind/seconds_ago", json!(0)),
        ] {
            let mut config = fixture();
            *config.pointer_mut(path).unwrap() = value;
            assert!(parse(&config).is_err(), "{path} must fail");
        }
        let mut config = fixture();
        config["defaults"]["triggers"]["on_lethal"] = json!({});
        assert!(parse(&config).is_err());
        let mut config = fixture();
        config["warmup"] = json!({"recipes":{"escape":[]}});
        assert!(parse(&config).is_err());
        let mut config = fixture();
        config["defaults"]["abilities"]["spatial_transfer"] = json!({"kind":"behind_target"});
        config["defaults"]["recipes"]["escape"][0]["steps"]
            .as_array_mut()
            .unwrap()
            .push(json!({"ability":"spatial_transfer","target":"enemy"}));
        assert!(parse(&config).unwrap_err().contains("conflicting step"));
        let mut config = fixture();
        config["defaults"]["abilities"]["hurt_transfer"] = json!(true);
        assert!(parse(&config).is_err());
    }

    #[test]
    fn enemy_inspect_requires_aim_capability_without_spatial_transfer() {
        let mut config = fixture();
        config["modes"][0]["abilities"]["target_control"] = json!({"hold":{"duration_seconds":1,"movement":true,"fire":false}});
        config["defaults"]["recipes"]["escape"] = json!([
            {"id":"hold","weight":1,"steps":[{"ability":"target_control","target":"enemy","effect":"hold"}]}
        ]);
        let mode = parse(&config).unwrap();
        let caps = Capabilities::default();
        assert!(caps.missing_for(&mode).contains(&"triggers.inspect.enemy_target"));
        assert!(!caps.missing_for(&mode).contains(&"spatial_transfer"));
        config["defaults"]["triggers"] = json!({"on_hurt":{
            "recipe":"escape","source":"enemy_damage","chance_percent":100,"cooldown_seconds":0,"uses_per_life":null
        }});
        assert!(!caps.missing_for(&parse(&config).unwrap()).contains(&"triggers.inspect.enemy_target"));
    }

    #[test]
    fn capability_probe_only_accounts_for_reachable_steps() {
        let mut config = fixture();
        config["modes"][0]["triggers"] = json!({"on_hurt":{
            "recipe":"cloak","source":"enemy_damage","chance_percent":100,"cooldown_seconds":0,"uses_per_life":null
        }});
        config["modes"][0]["recipes"] = json!({"cloak":[
            {"id":"cloak","weight":1,"steps":[{"ability":"visual_invisibility","target":"self"}]}
        ]});
        let mode = parse(&config).unwrap();
        let caps = Capabilities::default();
        let missing = caps.missing_for(&mode);
        for needed in ["triggers.on_hurt", "visual_invisibility"] {
            assert!(missing.contains(&needed), "{missing:?}");
        }
        for unused in ["triggers.inspect", "temporal_rewind", "leave_chicken", "direct_firearm_contact"] {
            assert!(!missing.contains(&unused), "{missing:?}");
        }
    }
}
