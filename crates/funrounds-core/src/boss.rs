// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    ExplosiveBulletsInput, ExplosiveBulletsSettings, GhostInput, GhostSettings, GrappleInput, GrappleSettings, OptionalOverride, PlayerIdentity,
    RandomDamageSettings, TeamFilter, choose_optional, merge_ability,
};
use rand::seq::SliceRandom;
use rand::{Rng, RngExt};
use serde::Deserialize;
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Copy, Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub(crate) enum BossModeInput<T> {
    Enabled(bool),
    Settings(T),
}

impl<T: Default> BossModeInput<T> {
    pub(crate) fn resolve(self) -> Option<T> {
        match self {
            Self::Enabled(enabled) => enabled.then(T::default),
            Self::Settings(settings) => Some(settings),
        }
    }
}

/// Values supplied by a temporary per-life grant, in addition to round capabilities.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlayerCapabilities {
    pub speed: Option<f32>,
    pub gravity: Option<f32>,
    pub damage_multiplier: Option<f32>,
    pub grapple: Option<GrappleSettings>,
    pub ghost: Option<GhostSettings>,
    pub throwing_knives: bool,
    pub bunnyhop: bool,
    pub autostrafe: bool,
    pub explosive_bullets: Option<ExplosiveBulletsSettings>,
}

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub(crate) struct AbilityGroupInput {
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    name: Option<String>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    name_key: Option<String>,
    weight: u32,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    speed: Option<f32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    gravity: Option<f32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    damage_multiplier: Option<OptionalOverride<f32>>,
    #[serde(default, deserialize_with = "crate::config::present")]
    grapple: Option<OptionalOverride<GrappleInput>>,
    #[serde(default, deserialize_with = "crate::config::present")]
    ghost: Option<OptionalOverride<GhostInput>>,
    throwing_knives: bool,
    bunnyhop: bool,
    autostrafe: bool,
    #[serde(default, deserialize_with = "crate::config::present")]
    explosive_bullets: Option<OptionalOverride<ExplosiveBulletsInput>>,
}

impl Default for AbilityGroupInput {
    fn default() -> Self {
        Self {
            weight: 1,
            name: None,
            name_key: None,
            speed: None,
            gravity: None,
            damage_multiplier: None,
            grapple: None,
            ghost: None,
            throwing_knives: false,
            bunnyhop: false,
            autostrafe: false,
            explosive_bullets: None,
        }
    }
}

impl AbilityGroupInput {
    fn resolve(self, key: &str) -> Result<AbilityGroup, String> {
        for (field, value) in [("name", self.name.as_deref()), ("name_key", self.name_key.as_deref())] {
            if value.is_some_and(|text| text.trim().is_empty() || text.contains(['\r', '\n', '\0'])) {
                return Err(format!("{field} must be nonempty and fit one line"));
            }
        }
        let capabilities = PlayerCapabilities {
            speed: self.speed,
            gravity: self.gravity,
            damage_multiplier: choose_optional(self.damage_multiplier, None, "damage_multiplier")?,
            grapple: merge_ability(self.grapple, None, "grapple", GrappleInput::resolve)?,
            ghost: choose_optional(self.ghost, None, "ghost")?.map(|input| input.resolve(player_ghost())),
            throwing_knives: self.throwing_knives,
            bunnyhop: self.bunnyhop,
            autostrafe: self.autostrafe,
            explosive_bullets: merge_ability(self.explosive_bullets, None, "explosive_bullets", ExplosiveBulletsInput::resolve)?,
        };
        if capabilities == PlayerCapabilities::default() {
            return Err("a skill group must grant at least one ability".into());
        }
        for (name, value) in [("speed", capabilities.speed), ("gravity", capabilities.gravity)] {
            if value.is_some_and(|value| !crate::valid_movement_multiplier(value)) {
                return Err(format!("{name} must be finite, positive and at most 10"));
            }
        }
        if capabilities.damage_multiplier.is_some_and(|value| !value.is_finite()) {
            return Err("damage_multiplier must be finite".into());
        }
        if let Some(settings) = capabilities.ghost {
            settings.validate()?;
        }
        if let Some(settings) = capabilities.grapple {
            settings.validate()?;
        }
        if let Some(settings) = capabilities.explosive_bullets {
            settings.validate()?;
        }
        Ok(AbilityGroup {
            key: key.to_owned(),
            name: self.name,
            name_key: self.name_key,
            weight: self.weight,
            abilities: capabilities,
        })
    }
}

fn player_ghost() -> GhostSettings {
    GhostSettings {
        team: TeamFilter::All,
        ..GhostSettings::default()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AbilityGroup {
    pub key: String,
    pub name: Option<String>,
    pub name_key: Option<String>,
    weight: u32,
    pub abilities: PlayerCapabilities,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BossAbilities {
    groups: Arc<[AbilityGroup]>,
}

impl BossAbilities {
    pub(crate) fn resolve(input: BTreeMap<String, AbilityGroupInput>) -> Result<Self, String> {
        let mut groups = Vec::new();
        for (key, input) in input {
            let group = input.resolve(&key).map_err(|error| format!("boss_abilities.{key}: {error}"))?;
            if group.weight != 0 {
                groups.push(group);
            }
        }
        if groups.is_empty() {
            return Err("boss_abilities needs at least one group with positive weight".into());
        }
        Ok(Self { groups: groups.into() })
    }

    pub fn groups(&self) -> impl Iterator<Item = PlayerCapabilities> + '_ {
        self.groups.iter().map(|group| group.abilities)
    }

    pub fn draw(&self, rng: &mut impl Rng) -> &AbilityGroup {
        let total = self.groups.iter().map(|g| u64::from(g.weight)).sum();
        self.select(rng.random_range(0..total))
    }

    fn select(&self, mut roll: u64) -> &AbilityGroup {
        for group in self.groups.iter() {
            let weight = u64::from(group.weight);
            if roll < weight {
                return group;
            }
            roll -= weight;
        }
        unreachable!("draw uses the sum of the group weights");
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged, deny_unknown_fields)]
pub enum BossThreshold {
    Fixed(u32),
    Scaled { per_alive_player: u32 },
}

impl Default for BossThreshold {
    fn default() -> Self {
        Self::Fixed(3000)
    }
}

impl BossThreshold {
    pub fn exceeded(self, health: i32, alive: usize) -> bool {
        let threshold = match self {
            Self::Fixed(value) => u64::from(value),
            Self::Scaled { per_alive_player } => u64::from(per_alive_player).saturating_mul(alive as u64),
        };
        u64::try_from(health).is_ok_and(|health| health > threshold)
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct BossEvolutionSettings {
    pub threshold_hp: BossThreshold,
    pub random_damage: Option<RandomDamageSettings>,
}

pub const BOSS_EVOLUTION_INTERVAL: f32 = 5.0;

pub fn boss_evolution_growth(health: i32, armor: i32) -> (i32, i32) {
    let next_health = if health < 150 { 300 } else { (i64::from(health) + 100) * 2 };
    let next_armor = if armor < 100 { 200 } else { i64::from(armor) * 2 };
    (
        crate::capped_growth(health, next_health, crate::MAX_SETTLED_HEALTH),
        crate::capped_growth(armor, next_armor, crate::MAX_NATIVE_ARMOR),
    )
}

/// Heal before comparing, and use lowest slot on a tie as in the original mode.
pub fn boss_evolution_tick(
    players: &mut [(PlayerIdentity, i32)],
    incumbent: Option<PlayerIdentity>,
    threshold: BossThreshold,
) -> (Option<PlayerIdentity>, bool) {
    for (player, hp) in players.iter_mut() {
        let heal = if Some(*player) == incumbent { 75 } else { 50 };
        *hp = crate::capped_growth(*hp, i64::from(*hp) + heal, crate::MAX_SETTLED_HEALTH);
    }
    players
        .iter()
        .max_by_key(|(player, hp)| (*hp, std::cmp::Reverse(player.slot)))
        .map_or((None, false), |(boss, hp)| (Some(*boss), threshold.exceeded(*hp, players.len())))
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum PostBossOutcome {
    #[default]
    Ffa,
    CtWin,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct BossBattleSettings {
    pub count: usize,
    pub post_boss_outcome: PostBossOutcome,
}

impl Default for BossBattleSettings {
    fn default() -> Self {
        Self {
            count: 1,
            post_boss_outcome: PostBossOutcome::Ffa,
        }
    }
}

/// The assignment is frozen for the fight; eliminating a role consumes it once.
#[derive(Debug)]
pub struct BossBattleRound {
    outcome: PostBossOutcome,
    surviving_bosses: Vec<u32>,
}

impl BossBattleRound {
    pub fn select(settings: BossBattleSettings, playing_pawns: &[u32], rng: &mut impl Rng) -> Option<Self> {
        if playing_pawns.len() < 2 || settings.count == 0 {
            return None;
        }
        let mut pool = playing_pawns.to_vec();
        pool.shuffle(rng);
        pool.truncate(settings.count.min(pool.len() - 1));
        Some(Self {
            outcome: settings.post_boss_outcome,
            surviving_bosses: pool,
        })
    }

    pub fn is_boss(&self, pawn: u32) -> bool {
        self.surviving_bosses.contains(&pawn)
    }

    pub fn fight_active(&self) -> bool {
        !self.surviving_bosses.is_empty()
    }

    pub fn surviving_count(&self) -> usize {
        self.surviving_bosses.len()
    }

    pub fn eliminate(&mut self, pawn: u32) -> Option<PostBossOutcome> {
        let index = self.surviving_bosses.iter().position(|&boss| boss == pawn)?;
        self.surviving_bosses.swap_remove(index);
        self.surviving_bosses.is_empty().then_some(self.outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Config;

    fn identity(slot: i32) -> PlayerIdentity {
        let mut tracker = crate::PlayerTracker::default();
        assert!(tracker.connect(slot));
        tracker.spawn(slot, 1, (slot + 20) as u32).unwrap()
    }

    #[test]
    fn explicit_pool_uses_weights_and_capability_parameters() {
        let config = Config::parse(
            r#"{
    "boss_abilities": {
        "damage": {
            "weight": 3,
            "damage_multiplier": -3,
            "name": "Power",
            "name_key": "boss.custom.power"
        },
        "ghost": {
            "weight": 2,
            "ghost": {
                "normal_alpha": 9
            },
            "throwing_knives": false,
            "autostrafe": true
        },
        "jump": {
            "weight": 0,
            "bunnyhop": true,
            "gravity": 0.5
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "boss_evolution": {}
            }
        }
    ]
}"#,
        )
        .unwrap();
        let group = config.modes[0].boss_abilities.as_ref().unwrap();
        let picks = (0..5).map(|roll| group.select(roll).key.as_str()).collect::<Vec<_>>();
        assert_eq!(picks, ["damage", "damage", "damage", "ghost", "ghost"]);
        assert_eq!(group.select(0).abilities.damage_multiplier, Some(-3.0));
        assert_eq!(group.select(0).name.as_deref(), Some("Power"));
        assert_eq!(group.select(0).name_key.as_deref(), Some("boss.custom.power"));
        let ghost = group.select(3).abilities;
        assert_eq!(ghost.ghost.unwrap().normal_alpha, 9);
        assert!(!ghost.throwing_knives && ghost.autostrafe && !ghost.bunnyhop);
    }

    #[test]
    fn evolution_heals_before_handoff_and_applies_strict_fixed_and_scaled_thresholds() {
        let a = identity(1);
        let b = identity(2);
        let mut players = [(b, 2950), (a, 2925)];
        assert_eq!(boss_evolution_tick(&mut players, Some(a), BossThreshold::default()), (Some(a), false));
        assert_eq!(players, [(b, 3000), (a, 3000)]);
        let mut players = [(b, 2951), (a, 2925)];
        assert_eq!(boss_evolution_tick(&mut players, Some(a), BossThreshold::default()), (Some(b), true));
        let scaled = BossThreshold::Scaled { per_alive_player: 1500 };
        assert!(scaled.exceeded(3001, 2));
        assert!(!scaled.exceeded(3000, 2));
        assert!(!scaled.exceeded(3001, 3));
        assert_eq!(boss_evolution_growth(149, 99), (300, 200));
        assert_eq!(boss_evolution_growth(150, 100), (500, 200));
        assert_eq!(boss_evolution_growth(200, 140), (600, 280));
        let (hp, ap) = (crate::MAX_SETTLED_HEALTH, crate::MAX_NATIVE_ARMOR);
        assert_eq!(boss_evolution_growth(hp - 20, ap - 50), (hp, ap));
        assert_eq!(boss_evolution_growth(hp + 1, ap + 1), (hp + 1, ap + 1));
    }

    #[test]
    fn last_boss_selects_exactly_one_outcome_for_each_policy() {
        use rand::SeedableRng;
        let mut rng = rand::rngs::StdRng::seed_from_u64(82);
        let pawns = [26, 27, 28];
        for outcome in [PostBossOutcome::Ffa, PostBossOutcome::CtWin] {
            let settings = BossBattleSettings {
                count: 2,
                post_boss_outcome: outcome,
            };
            let mut battle = BossBattleRound::select(settings, &pawns, &mut rng).unwrap();
            let bosses = pawns.into_iter().filter(|&pawn| battle.is_boss(pawn)).collect::<Vec<_>>();
            assert_eq!(bosses.len(), 2);
            assert_eq!(battle.eliminate(999), None);
            assert_eq!(battle.eliminate(bosses[0]), None);
            assert_eq!(battle.eliminate(bosses[0]), None);
            assert!(battle.fight_active());
            assert_eq!(battle.eliminate(bosses[1]), Some(outcome));
            assert_eq!(battle.eliminate(bosses[1]), None);
            assert!(!battle.fight_active());
        }
    }

    #[test]
    fn threshold_and_battle_respawn_use_the_same_parsed_settings_as_the_round() {
        assert!(
            Config::parse(
                r#"{
    "boss_abilities": {"speed":{"speed":2}},
    "defaults": {
        "combat": {
            "damage": {"random": {"tiers":[{"weight":1,"kind":"multiplier","min":1,"max":1}]}}
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "boss_evolution": {"random_damage": {"tiers":[{"weight":1,"kind":"multiplier","min":1,"max":1}]}}
            }
        }
    ]
}"#
            )
            .unwrap_err()
            .contains("boss_evolution controls random_damage through threshold_hp")
        );
        assert!(
            Config::parse(
                r#"{
    "boss_abilities": {"speed":{"speed":2}},
    "defaults": {
        "rules": {
            "round_respawn": "all"
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "boss_battle": true
            }
        }
    ]
}"#
            )
            .unwrap_err()
            .contains("boss_battle requires round_respawn to be disabled")
        );
        let config = Config::parse(
            r#"{
    "boss_abilities": {"speed":{"speed":2}},
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "boss_evolution": {
                    "threshold_hp": {
                        "per_alive_player": 1000
                    }
                }
            }
        }
    ]
}"#,
        )
        .unwrap();
        assert_eq!(
            config.modes[0].boss_evolution.as_ref().unwrap().threshold_hp,
            BossThreshold::Scaled { per_alive_player: 1000 }
        );
        let config = Config::parse(
            r#"{
    "boss_abilities": {"speed":{"speed":2}},
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "boss_battle": {
                    "post_boss_outcome": "ct_win"
                }
            }
        }
    ]
}"#,
        )
        .unwrap();
        let mode = &config.modes[0];
        assert_eq!(mode.boss_battle.unwrap().post_boss_outcome, PostBossOutcome::CtWin);
        assert_eq!(
            mode.respawn,
            Some(crate::RespawnSettings {
                team: TeamFilter::CounterTerrorists,
                timing: crate::RespawnTiming::Delay(5.0),
            })
        );
        let config = Config::parse(
            r#"{
    "boss_abilities": {"speed":{"speed":2}},
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "boss_battle": true
            },
            "rules": {
                "respawn": false
            }
        }
    ]
}"#,
        )
        .unwrap();
        assert_eq!(config.modes[0].respawn, None);
    }

    #[test]
    fn boss_modes_require_a_weighted_pool_and_only_request_random_capability_with_tiers() {
        let source = r#"{"modes":[{"id":"boss","enabled":true,"name":"Boss","description":"Boss",
            "abilities":{"boss_evolution":{}}}]}"#;
        assert!(Config::parse(source).unwrap_err().contains("require boss_abilities"));
        let config = |pool| crate::config::tests::setting(source, "/boss_abilities", pool);
        for pool in [
            serde_json::json!({"damage":{"weight":0,"damage_multiplier":1}}),
            serde_json::json!({"damage":{"name":"","damage_multiplier":1}}),
            serde_json::json!({"damage":{"name_key":"bad\nkey","damage_multiplier":1}}),
        ] {
            assert!(Config::parse(&config(pool)).is_err());
        }
        let source = config(serde_json::json!({"damage":{"damage_multiplier": -1}}));
        let config = Config::parse(&source).unwrap();
        let capabilities = crate::Capabilities::default();
        assert!(!capabilities.missing_for(&config.modes[0]).contains(&"random_damage"));
        let with_random = crate::config::tests::setting(
            &source,
            "/modes/0/abilities/boss_evolution/random_damage",
            serde_json::json!({"tiers":[{"weight":1,"kind":"multiplier","min":1,"max":2}]}),
        );
        let config = Config::parse(&with_random).unwrap();
        assert!(capabilities.missing_for(&config.modes[0]).contains(&"random_damage"));
    }
}
