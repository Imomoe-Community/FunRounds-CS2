// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

#[cfg(not(feature = "legacy-v1-migrate"))]
use crate::PlayerIdentity;
#[cfg(feature = "legacy-v1-migrate")]
use crate::ability_presets::{AbilityTone, AmmoSettings, ChainDamageSettings, LowHpRampSettings, ReviveOnceSettings, SelfPushSettings, preset_id};
#[cfg(feature = "legacy-v1-migrate")]
use crate::{
    ExplosiveBulletsInput, ExplosiveBulletsSettings, GhostInput, GhostSettings, GrappleInput, GrappleSettings, OptionalOverride, PlayerIdentity,
    RandomDamageSettings, TeamFilter, choose_optional, merge_ability,
};
use rand::Rng;
use rand::seq::SliceRandom;
use serde::Deserialize;
#[cfg(feature = "legacy-v1-migrate")]
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[cfg(feature = "legacy-v1-migrate")]
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum BossModeInput<T> {
    Enabled(bool),
    Settings(T),
}

#[cfg(feature = "legacy-v1-migrate")]
impl<T: Default> BossModeInput<T> {
    pub(crate) fn resolve(self) -> Option<T> {
        match self {
            Self::Enabled(enabled) => enabled.then(T::default),
            Self::Settings(settings) => Some(settings),
        }
    }
}

/// Values supplied by a temporary per-life grant, in addition to round capabilities.
#[cfg(feature = "legacy-v1-migrate")]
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
    pub head_scale: Option<f32>,
    pub body_scale: Option<f32>,
    pub damage_taken_multiplier: Option<f32>,
    pub crouch_damage_taken_multiplier: Option<f32>,
    pub fall_damage_multiplier: Option<f32>,
    pub fixed_outgoing_damage: Option<f32>,
    pub kill_heal_fraction: Option<f32>,
    pub hit_knockback: Option<f32>,
    pub hit_steal_bullet_chance: Option<f32>,
    pub landing_bounce: Option<f32>,
    pub recoil_impulse_scale: Option<f32>,
    pub ammo: Option<AmmoSettings>,
    pub low_hp_ramp: Option<LowHpRampSettings>,
    pub chain_damage: Option<ChainDamageSettings>,
    pub revive_once: Option<ReviveOnceSettings>,
    pub self_push: Option<SelfPushSettings>,
    pub headshots_only: bool,
    pub silent_footsteps: bool,
    pub first_hit_invulnerable: bool,
}

#[cfg(feature = "legacy-v1-migrate")]
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct AbilityPresetInput {
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    name: Option<String>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    name_key: Option<String>,
    weight: u32,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    speed: Option<f32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    gravity: Option<f32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    damage_multiplier: Option<OptionalOverride<f32>>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    grapple: Option<OptionalOverride<GrappleInput>>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    ghost: Option<OptionalOverride<GhostInput>>,
    throwing_knives: bool,
    bunnyhop: bool,
    autostrafe: bool,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    explosive_bullets: Option<OptionalOverride<ExplosiveBulletsInput>>,
    pub(crate) include: Vec<String>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    description: Option<String>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    description_key: Option<String>,
    tone: AbilityTone,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    head_scale: Option<f32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    body_scale: Option<f32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    damage_taken_multiplier: Option<f32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    crouch_damage_taken_multiplier: Option<f32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    fall_damage_multiplier: Option<f32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    fixed_outgoing_damage: Option<f32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    kill_heal_fraction: Option<f32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    hit_knockback: Option<f32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    hit_steal_bullet_chance: Option<f32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    landing_bounce: Option<f32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    recoil_impulse_scale: Option<f32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    ammo: Option<AmmoSettings>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    low_hp_ramp: Option<LowHpRampSettings>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    chain_damage: Option<ChainDamageSettings>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    revive_once: Option<ReviveOnceSettings>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    self_push: Option<SelfPushSettings>,
    headshots_only: bool,
    silent_footsteps: bool,
    first_hit_invulnerable: bool,
}

#[cfg(feature = "legacy-v1-migrate")]
impl Default for AbilityPresetInput {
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
            include: Vec::new(),
            description: None,
            description_key: None,
            tone: AbilityTone::default(),
            head_scale: None,
            body_scale: None,
            damage_taken_multiplier: None,
            crouch_damage_taken_multiplier: None,
            fall_damage_multiplier: None,
            fixed_outgoing_damage: None,
            kill_heal_fraction: None,
            hit_knockback: None,
            hit_steal_bullet_chance: None,
            landing_bounce: None,
            recoil_impulse_scale: None,
            ammo: None,
            low_hp_ramp: None,
            chain_damage: None,
            revive_once: None,
            self_push: None,
            headshots_only: false,
            silent_footsteps: false,
            first_hit_invulnerable: false,
        }
    }
}

#[cfg(feature = "legacy-v1-migrate")]
impl AbilityPresetInput {
    pub(crate) fn resolve(&self, key: &str) -> Result<AbilityGroup, String> {
        for (field, value) in [
            ("name", self.name.as_deref()),
            ("name_key", self.name_key.as_deref()),
            ("description", self.description.as_deref()),
            ("description_key", self.description_key.as_deref()),
        ] {
            if value.is_some_and(|text| text.trim().is_empty() || text.contains(['\r', '\n', '\0'])) {
                return Err(format!("{field} must be nonempty and fit one line"));
            }
        }
        let capabilities = PlayerCapabilities {
            speed: self.speed,
            gravity: self.gravity,
            damage_multiplier: choose_optional(self.damage_multiplier.clone(), None, "damage_multiplier")?,
            grapple: merge_ability(self.grapple.clone(), None, "grapple", GrappleInput::resolve)?,
            ghost: choose_optional(self.ghost.clone(), None, "ghost")?.map(|input| input.resolve(player_ghost())),
            throwing_knives: self.throwing_knives,
            bunnyhop: self.bunnyhop,
            autostrafe: self.autostrafe,
            explosive_bullets: merge_ability(self.explosive_bullets.clone(), None, "explosive_bullets", ExplosiveBulletsInput::resolve)?,
            head_scale: self.head_scale,
            body_scale: self.body_scale,
            damage_taken_multiplier: self.damage_taken_multiplier,
            crouch_damage_taken_multiplier: self.crouch_damage_taken_multiplier,
            fall_damage_multiplier: self.fall_damage_multiplier,
            fixed_outgoing_damage: self.fixed_outgoing_damage,
            kill_heal_fraction: self.kill_heal_fraction,
            hit_knockback: self.hit_knockback,
            hit_steal_bullet_chance: self.hit_steal_bullet_chance,
            landing_bounce: self.landing_bounce,
            recoil_impulse_scale: self.recoil_impulse_scale,
            ammo: self.ammo,
            low_hp_ramp: self.low_hp_ramp,
            chain_damage: self.chain_damage,
            revive_once: self.revive_once,
            self_push: self.self_push,
            headshots_only: self.headshots_only,
            silent_footsteps: self.silent_footsteps,
            first_hit_invulnerable: self.first_hit_invulnerable,
        };
        capabilities.validate_atoms()?;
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
            name: self.name.clone(),
            name_key: self.name_key.clone(),
            description: self.description.clone(),
            description_key: self.description_key.clone(),
            tone: self.tone,
            weight: self.weight,
            abilities: capabilities,
        })
    }
}

#[cfg(feature = "legacy-v1-migrate")]
fn player_ghost() -> GhostSettings {
    GhostSettings {
        team: TeamFilter::All,
        ..GhostSettings::default()
    }
}

#[cfg(feature = "legacy-v1-migrate")]
#[derive(Clone, Debug, PartialEq)]
pub struct AbilityGroup {
    pub key: String,
    pub name: Option<String>,
    pub name_key: Option<String>,
    pub(crate) weight: u32,
    pub description: Option<String>,
    pub description_key: Option<String>,
    pub tone: AbilityTone,
    pub abilities: PlayerCapabilities,
}

#[cfg(feature = "legacy-v1-migrate")]
impl AbilityGroup {
    fn require_abilities(&self) -> Result<(), String> {
        if self.abilities == PlayerCapabilities::default() {
            return Err("a skill group must grant at least one ability".into());
        }
        Ok(())
    }
}

#[cfg(feature = "legacy-v1-migrate")]
pub(crate) struct PresetDefinitions<'a> {
    input: &'a BTreeMap<String, AbilityPresetInput>,
    local: BTreeMap<String, AbilityGroup>,
}

#[cfg(feature = "legacy-v1-migrate")]
impl<'a> PresetDefinitions<'a> {
    pub(crate) fn new(input: &'a BTreeMap<String, AbilityPresetInput>) -> Result<Self, String> {
        let local = input
            .iter()
            .map(|(key, entry)| {
                if key.is_empty() || !key.bytes().all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c)) {
                    return Err(format!("{key:?}: expected an ability preset ID"));
                }
                entry
                    .resolve(key)
                    .map(|entry| (key.clone(), entry))
                    .map_err(|error| format!("{key}: {error}"))
            })
            .collect::<Result<_, _>>()?;
        let definitions = Self { input, local };
        let mut depths = BTreeMap::new();
        const MAX_INCLUDE_DEPTH: usize = 32;
        for key in input.keys() {
            let depth = definitions.max_depth(key, &mut depths).map_err(|error| format!("{key}: {error}"))?;
            if depth > MAX_INCLUDE_DEPTH {
                return Err(format!("{key}: ability preset include depth exceeds {MAX_INCLUDE_DEPTH} (depth {depth})"));
            }
        }
        Ok(definitions)
    }

    fn max_depth(&self, root: &'a str, depths: &mut BTreeMap<&'a str, usize>) -> Result<usize, String> {
        if let Some(&depth) = depths.get(root) {
            return Ok(depth);
        }

        // Validate the graph before composing abilities. The explicit stack
        // bounds call-stack use even for an invalid, arbitrarily deep graph.
        let mut stack = vec![(root, self.input[root].include.iter(), 1)];
        let mut active = BTreeSet::from([root]);
        while let Some((_, children, depth)) = stack.last_mut() {
            if let Some(reference) = children.next() {
                let child = preset_id(reference);
                if let Some(&child_depth) = depths.get(child) {
                    *depth = (*depth).max(1 + child_depth);
                } else {
                    let entry = self.input.get(child).ok_or_else(|| format!("unknown ability preset {child:?}"))?;
                    if !active.insert(child) {
                        let path = stack.iter().map(|&(key, _, _)| key).collect::<Vec<_>>().join(" -> ");
                        return Err(format!("include cycle: {path} -> {child}"));
                    }
                    stack.push((child, entry.include.iter(), 1));
                }
            } else {
                let (key, _, depth) = stack.pop().expect("completed frame");
                active.remove(key);
                depths.insert(key, depth);
                if let Some((_, _, parent_depth)) = stack.last_mut() {
                    *parent_depth = (*parent_depth).max(1 + depth);
                }
            }
        }
        Ok(depths[root])
    }

    fn visit<'b>(&'b self, key: &'b str, seen: &mut BTreeSet<&'b str>, layers: &mut Vec<PlayerCapabilities>) -> Result<(), String> {
        if !seen.insert(key) {
            return Ok(());
        }
        let entry = self.input.get(key).ok_or_else(|| format!("unknown ability preset {key:?}"))?;
        for reference in &entry.include {
            self.visit(preset_id(reference), seen, layers)?;
        }
        layers.push(self.local[key].abilities);
        Ok(())
    }

    fn layers<'b>(&'b self, roots: impl IntoIterator<Item = &'b str>) -> Result<Vec<PlayerCapabilities>, String> {
        let mut layers = Vec::new();
        let mut seen = BTreeSet::new();
        for root in roots {
            self.visit(preset_id(root), &mut seen, &mut layers)?;
        }
        Ok(layers)
    }

    pub(crate) fn resolve(&self) -> Result<BTreeMap<String, AbilityGroup>, String> {
        self.local
            .iter()
            .map(|(key, entry)| {
                let mut preset = entry.clone();
                preset.abilities = PlayerCapabilities::compose(self.layers([key.as_str()]).map_err(|error| format!("{key}: {error}"))?);
                preset.require_abilities().map_err(|error| format!("{key}: {error}"))?;
                Ok((key.clone(), preset))
            })
            .collect()
    }
}

#[cfg(feature = "legacy-v1-migrate")]
#[derive(Clone, Debug, PartialEq)]
pub struct BossAbilities {
    pub(crate) groups: Arc<[AbilityGroup]>,
}

#[cfg(feature = "legacy-v1-migrate")]
impl BossAbilities {
    pub(crate) fn resolve(input: BTreeMap<String, AbilityPresetInput>, presets: &PresetDefinitions<'_>) -> Result<Self, String> {
        let mut groups = Vec::new();
        for (key, input) in input {
            let group = (|| {
                let mut group = input.resolve(&key)?;
                let layers = presets.layers(input.include.iter().map(String::as_str))?;
                if !layers.is_empty() {
                    group.abilities = PlayerCapabilities::compose(layers.into_iter().chain([group.abilities]));
                }
                group.require_abilities()?;
                Ok::<_, String>(group)
            })()
            .map_err(|error| format!("boss_abilities.{key}: {error}"))?;
            if group.weight != 0 {
                groups.push(group);
            }
        }
        if groups.is_empty() {
            return Err("boss_abilities needs at least one group with positive weight".into());
        }
        Ok(Self { groups: groups.into() })
    }

    #[cfg(test)]
    fn select(&self, mut roll: u64) -> &AbilityGroup {
        for group in self.groups.iter() {
            let weight = u64::from(group.weight);
            if roll < weight {
                return group;
            }
            roll -= weight;
        }
        unreachable!("select expects roll below total group weights");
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

#[cfg(feature = "legacy-v1-migrate")]
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct BossEvolutionSettings {
    pub threshold_hp: BossThreshold,
    pub random_damage: Option<RandomDamageSettings>,
}

pub const BOSS_EVOLUTION_INTERVAL: f32 = 5.0;

/// Heal before comparing, and use lowest slot on a tie as in the original mode.
#[cfg(all(test, feature = "legacy-v1-migrate"))]
pub(crate) fn boss_evolution_tick(
    players: &mut [(PlayerIdentity, i32)],
    incumbent: Option<PlayerIdentity>,
    threshold: BossThreshold,
) -> (Option<PlayerIdentity>, bool) {
    boss_evolution_tick_with_healing(players, incumbent, threshold, 75, 50)
}

pub(crate) fn boss_evolution_tick_with_healing(
    players: &mut [(PlayerIdentity, i32)],
    incumbent: Option<PlayerIdentity>,
    threshold: BossThreshold,
    incumbent_heal: i32,
    challenger_heal: i32,
) -> (Option<PlayerIdentity>, bool) {
    for (player, hp) in players.iter_mut() {
        let heal = i64::from(if Some(*player) == incumbent { incumbent_heal } else { challenger_heal });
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

#[cfg(feature = "legacy-v1-migrate")]
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct BossBattleSettings {
    pub count: usize,
    pub post_boss_outcome: PostBossOutcome,
}

#[cfg(feature = "legacy-v1-migrate")]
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
    pub fn select_roles(count: usize, outcome: PostBossOutcome, playing_pawns: &[u32], rng: &mut impl Rng) -> Option<Self> {
        if playing_pawns.len() < 2 || count == 0 {
            return None;
        }
        let mut pool = playing_pawns.to_vec();
        pool.shuffle(rng);
        pool.truncate(count.min(pool.len() - 1));
        Some(Self {
            outcome,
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

#[cfg(all(test, feature = "legacy-v1-migrate"))]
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
    }

    #[test]
    fn last_boss_selects_exactly_one_outcome_for_each_policy() {
        use rand::SeedableRng;
        let mut rng = rand::rngs::StdRng::seed_from_u64(82);
        let pawns = [26, 27, 28];
        for outcome in [PostBossOutcome::Ffa, PostBossOutcome::CtWin] {
            let mut battle = BossBattleRound::select_roles(2, outcome, &pawns, &mut rng).unwrap();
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
    fn boss_modes_require_a_weighted_pool_and_accept_random_damage_tiers() {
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
        Config::parse(&source).unwrap();
        let with_random = crate::config::tests::setting(
            &source,
            "/modes/0/abilities/boss_evolution/random_damage",
            serde_json::json!({"tiers":[{"weight":1,"kind":"multiplier","min":1,"max":2}]}),
        );
        let config = Config::parse(&with_random).unwrap();
        assert!(config.modes[0].boss_evolution.as_ref().unwrap().random_damage.is_some());
    }
}
