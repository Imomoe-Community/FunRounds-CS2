// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::pack::{CapabilityPackInput, OverlayPriority};
use super::primitives::{validate_ascii_id, validate_one_line};
use super::rules::RuleTeam;
use crate::AbilityTone;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Ord, PartialOrd)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum GrantLayer {
    Boss,
    TeamAura,
    SoloMutator,
    SkillPick,
    #[default]
    Role,
}

impl GrantLayer {
    pub fn overlay_priority(self) -> OverlayPriority {
        match self {
            Self::Boss => OverlayPriority::Boss,
            Self::TeamAura => OverlayPriority::TeamAura,
            Self::SoloMutator => OverlayPriority::SoloMutator,
            Self::SkillPick => OverlayPriority::SkillPick,
            Self::Role => OverlayPriority::Role,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GrantSelect {
    AllPlayers {},
    PerTeam {
        count: u32,
    },
    RandomPlayers {
        count: u32,
        #[serde(default = "default_chance")]
        chance: f32,
    },
    PerDrawnEntry {
        count: u32,
        #[serde(default = "default_chance")]
        chance: f32,
    },
    PeriodicLeader {},
    ClutchUnderdog {
        #[serde(default = "default_clutch_max_alive")]
        #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
        max_alive: u32,
        #[serde(default = "default_clutch_min_enemy_alive")]
        #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
        min_enemy_alive: u32,
        #[serde(default)]
        min_enemy_ratio: Option<f32>,
        #[serde(default)]
        min_enemy_hp_ratio: Option<f32>,
        #[serde(default = "default_true")]
        require_casualty: bool,
        #[serde(default)]
        team_filter: Option<RuleTeam>,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GrantDelivery {
    Auto {
        #[serde(default = "default_chance")]
        chance: f32,
    },
    ChoiceCard {
        #[serde(default = "default_offer_count")]
        #[cfg_attr(feature = "schema", schemars(range(min = 2, max = 4)))]
        offer_count: u8,
        #[serde(default = "default_timeout_seconds")]
        #[cfg_attr(feature = "schema", schemars(range(min = 0.1, max = 120.0)))]
        timeout_seconds: f32,
        #[serde(default = "default_true")]
        allow_skip_random: bool,
        #[serde(default)]
        passive: Option<bool>,
    },
}

impl Default for GrantDelivery {
    fn default() -> Self {
        Self::Auto { chance: 1.0 }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum GrantLifecycle {
    #[default]
    Round,
    AliveBound,
    IncumbentHandoff,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct InlinePoolEntryInput {
    pub inline: Box<CapabilityPackInput>,
    #[serde(default = "default_weight")]
    pub weight: u32,
    #[serde(default)]
    pub tone: AbilityTone,
    pub name: Option<String>,
    pub name_key: Option<String>,
    pub description: Option<String>,
    pub description_key: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum PoolEntryInput {
    Ref(String),
    Inline(InlinePoolEntryInput),
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct GrantPayloadInput {
    pub self_pool: Vec<PoolEntryInput>,
    #[serde(default)]
    pub team_aura_pool: Vec<PoolEntryInput>,
    #[serde(default = "default_true")]
    pub aura_include_self: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GrantChannelInput {
    pub id: String,
    #[serde(default)]
    pub layer: GrantLayer,
    pub select: GrantSelect,
    #[serde(default)]
    pub delivery: GrantDelivery,
    pub payload: GrantPayloadInput,
    #[serde(default)]
    pub exclude_presets: Vec<String>,
    #[serde(default)]
    pub exclude_tags: Vec<String>,
    #[serde(default)]
    pub lifecycle: GrantLifecycle,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PoolEntry {
    Preset(String),
    Tag(String),
    Inline {
        pack: Box<super::pack::CapabilityPack>,
        weight: u32,
        tone: AbilityTone,
        name: Option<String>,
        name_key: Option<String>,
        description: Option<String>,
        description_key: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct GrantPayload {
    pub self_pool: Vec<PoolEntry>,
    pub team_aura_pool: Vec<PoolEntry>,
    pub aura_include_self: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GrantChannel {
    pub id: String,
    pub layer: GrantLayer,
    pub select: GrantSelect,
    pub delivery: GrantDelivery,
    pub payload: GrantPayload,
    pub exclude_presets: Vec<String>,
    pub exclude_tags: Vec<String>,
    pub lifecycle: GrantLifecycle,
}

const fn default_chance() -> f32 {
    1.0
}
const fn default_offer_count() -> u8 {
    3
}
const fn default_timeout_seconds() -> f32 {
    25.0
}
const fn default_true() -> bool {
    true
}
const fn default_weight() -> u32 {
    1
}
const fn default_clutch_max_alive() -> u32 {
    1
}
const fn default_clutch_min_enemy_alive() -> u32 {
    3
}

impl GrantChannelInput {
    pub fn validate_shape(&self, owner: &str) -> Result<(), String> {
        validate_ascii_id(&self.id, &format!("{owner}.grants[].id"))?;
        match self.select {
            GrantSelect::PerTeam { count: 0 } => {
                return Err(format!("{owner}.grants.{}.select.count must be >= 1", self.id));
            }
            GrantSelect::RandomPlayers { count, chance } | GrantSelect::PerDrawnEntry { count, chance }
                if count == 0 || !chance.is_finite() || !(0.0..=1.0).contains(&chance) =>
            {
                return Err(format!("{owner}.grants.{}: invalid count or chance", self.id));
            }
            GrantSelect::ClutchUnderdog {
                max_alive,
                min_enemy_alive,
                min_enemy_ratio,
                min_enemy_hp_ratio,
                ..
            } => {
                if max_alive == 0 || min_enemy_alive == 0 {
                    return Err(format!("{owner}.grants.{}.select: max_alive and min_enemy_alive must be >= 1", self.id));
                }
                if min_enemy_ratio.is_some_and(|ratio| !ratio.is_finite() || ratio <= 0.0) {
                    return Err(format!("{owner}.grants.{}.select.min_enemy_ratio must be > 0", self.id));
                }
                if min_enemy_hp_ratio.is_some_and(|ratio| !ratio.is_finite() || ratio <= 0.0) {
                    return Err(format!("{owner}.grants.{}.select.min_enemy_hp_ratio must be > 0", self.id));
                }
            }
            _ => {}
        }
        match self.delivery {
            GrantDelivery::Auto { chance } => {
                if !chance.is_finite() || !(0.0..=1.0).contains(&chance) {
                    return Err(format!("{owner}.grants.{}.delivery.chance must be in [0, 1]", self.id));
                }
            }
            GrantDelivery::ChoiceCard {
                offer_count,
                timeout_seconds,
                ..
            } => {
                if matches!(self.select, GrantSelect::PerDrawnEntry { .. }) {
                    return Err(format!(
                        "{owner}.grants.{}: per_drawn_entry select requires auto delivery; use random_players for choice_card",
                        self.id
                    ));
                }
                if !(2..=4).contains(&offer_count) || !timeout_seconds.is_finite() || !(0.1..=120.0).contains(&timeout_seconds) {
                    return Err(format!(
                        "{owner}.grants.{}.delivery: offer_count must be 2..=4 and timeout_seconds in [0.1, 120]",
                        self.id
                    ));
                }
            }
        }
        if self.payload.self_pool.is_empty() {
            return Err(format!("{owner}.grants.{}.payload.self_pool must not be empty", self.id));
        }
        for entry in self.payload.self_pool.iter().chain(&self.payload.team_aura_pool) {
            if let PoolEntryInput::Inline(inline_entry) = entry {
                if let Some(n) = &inline_entry.name {
                    validate_one_line(n, owner, "grant inline.name")?;
                }
                if let Some(nk) = &inline_entry.name_key {
                    validate_one_line(nk, owner, "grant inline.name_key")?;
                }
                if let Some(d) = &inline_entry.description {
                    validate_one_line(d, owner, "grant inline.description")?;
                }
                if let Some(dk) = &inline_entry.description_key {
                    validate_one_line(dk, owner, "grant inline.description_key")?;
                }
            }
        }
        Ok(())
    }
}
