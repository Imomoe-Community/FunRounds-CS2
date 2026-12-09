// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::loadout::{LoadoutLayer, LoadoutPack, LoadoutPackInput};
use super::mechanisms::{MechanismsLayer, MechanismsPack, MechanismsPackInput};
use super::modifiers::{ModifiersLayer, ModifiersPackInput, ResolvedModifiers};
use super::primitives::{MutatorKey, OptionalOverride, validate_one_line};
use super::rules::{EventRule, EventRuleInput, RulesPolicy, compose_rule_entries, compose_rules};
use super::visual::{VisualLayer, VisualPack, VisualPackInput};
use crate::AbilityTone;
use rand::Rng;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_INCLUDE_DEPTH: usize = 32;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct CapabilityPackInput {
    #[serde(default)]
    pub include: Vec<String>,
    #[serde(default)]
    pub exclude_presets: Vec<String>,
    pub loadout: Option<LoadoutPackInput>,
    pub modifiers: Option<ModifiersPackInput>,
    pub visual: Option<VisualPackInput>,
    pub mechanisms: Option<MechanismsPackInput>,
    #[serde(default)]
    pub rules_policy: Option<RulesPolicy>,
    #[serde(default)]
    pub rules: OptionalOverride<Vec<EventRuleInput>>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct PresetInput {
    #[serde(default)]
    pub tags: Vec<String>,
    pub mutator_key: Option<MutatorKey>,
    pub name: Option<String>,
    pub name_key: Option<String>,
    pub description: Option<String>,
    pub description_key: Option<String>,
    #[serde(default)]
    pub tone: AbilityTone,
    #[serde(default = "default_preset_weight")]
    pub weight: u32,
    #[serde(default)]
    pub include: Vec<String>,
    #[serde(default)]
    pub exclude_presets: Vec<String>,
    pub loadout: Option<LoadoutPackInput>,
    pub modifiers: Option<ModifiersPackInput>,
    pub visual: Option<VisualPackInput>,
    pub mechanisms: Option<MechanismsPackInput>,
    #[serde(default)]
    pub rules_policy: Option<RulesPolicy>,
    #[serde(default)]
    pub rules: OptionalOverride<Vec<EventRuleInput>>,
}

impl Default for PresetInput {
    fn default() -> Self {
        Self {
            tags: Vec::new(),
            mutator_key: None,
            name: None,
            name_key: None,
            description: None,
            description_key: None,
            tone: AbilityTone::Positive,
            weight: 1,
            include: Vec::new(),
            exclude_presets: Vec::new(),
            loadout: None,
            modifiers: None,
            visual: None,
            mechanisms: None,
            rules_policy: None,
            rules: OptionalOverride::Unset,
        }
    }
}

const fn default_preset_weight() -> u32 {
    1
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PackNode {
    pub include: Vec<String>,
    pub exclude_presets: Vec<String>,
    pub loadout: LoadoutLayer,
    pub modifiers: ModifiersLayer,
    pub visual: VisualLayer,
    pub mechanisms: MechanismsLayer,
    pub rules_policy: RulesPolicy,
    pub rules_cleared: bool,
    pub rules: Vec<EventRule>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CapabilityPack {
    pub exclude_presets: Vec<String>,
    pub loadout: LoadoutLayer,
    pub modifier_layers: Vec<ModifiersLayer>,
    pub visual: VisualLayer,
    pub mechanisms: MechanismsLayer,
    pub rules_policy: RulesPolicy,
    pub rules_cleared: bool,
    pub rules: Vec<EventRule>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    pub id: String,
    pub tags: Vec<String>,
    pub mutator_key: Option<MutatorKey>,
    pub name: Option<String>,
    pub name_key: Option<String>,
    pub description: Option<String>,
    pub description_key: Option<String>,
    pub tone: AbilityTone,
    pub weight: u32,
    pub pack: CapabilityPack,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Ord, PartialOrd, Hash)]
pub enum OverlayPriority {
    DefaultsBase = 0,
    ModeBase = 1,
    Team = 2,
    WorldMutator = 3,
    Boss = 4,
    TeamAura = 5,
    SoloMutator = 6,
    SkillPick = 7,
    Role = 8,
    TimedBuff = 9,
}

impl CapabilityPackInput {
    pub fn resolve_node(self, groups: &BTreeMap<String, Vec<String>>, owner: &str) -> Result<PackNode, String> {
        let include = self.include.into_iter().map(|r| normalize_preset_ref(&r).to_owned()).collect();
        let exclude_presets = self.exclude_presets.into_iter().map(|r| normalize_preset_ref(&r).to_owned()).collect();
        let loadout = self.loadout.map(|l| l.resolve(groups, owner)).transpose()?.unwrap_or_default();
        let modifiers = self.modifiers.map(|m| m.resolve(owner)).transpose()?.unwrap_or_default();
        let visual = self.visual.map(|v| v.resolve(owner)).transpose()?.unwrap_or_default();
        let mechanisms = self.mechanisms.map(|m| m.resolve(owner)).transpose()?.unwrap_or_default();
        let rules_policy = self.rules_policy.unwrap_or_default();
        let (rules_cleared, rules) = match self.rules {
            OptionalOverride::Unset => (false, Vec::new()),
            OptionalOverride::Clear => (true, Vec::new()),
            OptionalOverride::Value(list) => (false, list.into_iter().map(|r| r.resolve(groups, owner)).collect::<Result<Vec<_>, _>>()?),
        };
        Ok(PackNode {
            include,
            exclude_presets,
            loadout,
            modifiers,
            visual,
            mechanisms,
            rules_policy,
            rules_cleared,
            rules,
        })
    }
}

pub(crate) fn normalize_preset_ref(raw: &str) -> &str {
    raw.strip_prefix('@').or_else(|| raw.strip_prefix("preset:")).unwrap_or(raw)
}

pub struct PresetNode {
    pub id: String,
    pub tags: Vec<String>,
    pub mutator_key: Option<MutatorKey>,
    pub name: Option<String>,
    pub name_key: Option<String>,
    pub description: Option<String>,
    pub description_key: Option<String>,
    pub tone: AbilityTone,
    pub weight: u32,
    pub node: PackNode,
}

impl PresetInput {
    pub fn resolve_node(self, id: String, groups: &BTreeMap<String, Vec<String>>, owner: &str) -> Result<PresetNode, String> {
        if let Some(ref name) = self.name {
            validate_one_line(name, owner, "preset.name")?;
        }
        if let Some(ref nk) = self.name_key {
            validate_one_line(nk, owner, "preset.name_key")?;
        }
        if let Some(ref d) = self.description {
            validate_one_line(d, owner, "preset.description")?;
        }
        if let Some(ref dk) = self.description_key {
            validate_one_line(dk, owner, "preset.description_key")?;
        }
        if let Some(ref k) = self.mutator_key
            && !matches!(k, MutatorKey::Speed | MutatorKey::Gravity | MutatorKey::BigHead | MutatorKey::SelfPush)
        {
            return Err(format!("{owner}.mutator_key on preset cannot be friction or ground_acceleration"));
        }
        let pack_input = CapabilityPackInput {
            include: self.include,
            exclude_presets: self.exclude_presets,
            loadout: self.loadout,
            modifiers: self.modifiers,
            visual: self.visual,
            mechanisms: self.mechanisms,
            rules_policy: self.rules_policy,
            rules: self.rules,
        };
        let node = pack_input.resolve_node(groups, owner)?;
        Ok(PresetNode {
            id,
            tags: self.tags,
            mutator_key: self.mutator_key,
            name: self.name,
            name_key: self.name_key,
            description: self.description,
            description_key: self.description_key,
            tone: self.tone,
            weight: self.weight,
            node,
        })
    }
}

pub fn expand_all_presets(raw: &BTreeMap<String, PresetNode>) -> Result<BTreeMap<String, Preset>, String> {
    let mut resolved = BTreeMap::new();
    for (id, node) in raw {
        let pack = expand_dag(&node.node, Some(id.as_str()), raw, &[], &format!("presets.{id}"))?;
        resolved.insert(
            id.clone(),
            Preset {
                id: id.clone(),
                tags: node.tags.clone(),
                mutator_key: node.mutator_key,
                name: node.name.clone(),
                name_key: node.name_key.clone(),
                description: node.description.clone(),
                description_key: node.description_key.clone(),
                tone: node.tone,
                weight: node.weight,
                pack,
            },
        );
    }
    Ok(resolved)
}

pub fn resolve_inline_pack(
    input: CapabilityPackInput,
    groups: &BTreeMap<String, Vec<String>>,
    raw_presets: &BTreeMap<String, PresetNode>,
    extra_excludes: &[String],
    owner: &str,
) -> Result<CapabilityPack, String> {
    let node = input.resolve_node(groups, owner)?;
    expand_dag(&node, None, raw_presets, extra_excludes, owner)
}

pub(crate) fn expand_dag<'a>(
    root: &'a PackNode,
    self_id: Option<&'a str>,
    all: &'a BTreeMap<String, PresetNode>,
    extra_excludes: &[String],
    owner: &str,
) -> Result<CapabilityPack, String> {
    struct MemoEntry<'a> {
        max_height: usize,
        reachable: BTreeSet<&'a str>,
    }

    struct DagWalk<'a> {
        all: &'a BTreeMap<String, PresetNode>,
        visiting: BTreeSet<&'a str>,
        memo: BTreeMap<(&'a str, Vec<&'a str>), MemoEntry<'a>>,
        active_children: BTreeMap<&'a str, BTreeSet<&'a str>>,
        owner: &'a str,
    }

    let mut walk = DagWalk {
        all,
        visiting: BTreeSet::new(),
        memo: BTreeMap::new(),
        active_children: BTreeMap::new(),
        owner,
    };
    if let Some(id) = self_id {
        walk.visiting.insert(id);
    }
    let excluded: BTreeSet<&str> = root.exclude_presets.iter().chain(extra_excludes.iter()).map(String::as_str).collect();

    fn dfs<'a>(id: &'a str, depth: usize, excluded: &BTreeSet<&'a str>, walk: &mut DagWalk<'a>) -> Result<(usize, BTreeSet<&'a str>), String> {
        if depth > MAX_INCLUDE_DEPTH {
            return Err(format!("{}: include DAG exceeds maximum depth {MAX_INCLUDE_DEPTH}", walk.owner));
        }
        if walk.visiting.contains(id) {
            return Err(format!("{}: cycle detected involving preset '{id}'", walk.owner));
        }
        let excl_key: Vec<&'a str> = excluded.iter().copied().collect();
        if let Some(cached) = walk.memo.get(&(id, excl_key.clone())) {
            for anc in &walk.visiting {
                if cached.reachable.contains(anc) {
                    return Err(format!("{}: cycle detected involving preset '{anc}'", walk.owner));
                }
            }
            if depth + cached.max_height > MAX_INCLUDE_DEPTH {
                return Err(format!("{}: include DAG exceeds maximum depth {MAX_INCLUDE_DEPTH}", walk.owner));
            }
            return Ok((cached.max_height, cached.reachable.clone()));
        }

        walk.visiting.insert(id);
        let entry = walk
            .all
            .get(id)
            .ok_or_else(|| format!("{}: unknown included preset '{id}'", walk.owner))?;
        let child_excl: BTreeSet<&str> = excluded
            .iter()
            .copied()
            .chain(entry.node.exclude_presets.iter().map(String::as_str))
            .collect();

        let mut max_child_height = 0usize;
        let mut has_active_child = false;
        let mut reachable = BTreeSet::new();
        reachable.insert(id);

        for inc in &entry.node.include {
            if child_excl.contains(inc.as_str()) {
                continue;
            }
            has_active_child = true;
            walk.active_children.entry(id).or_default().insert(inc.as_str());
            let (child_h, child_reach) = dfs(inc, depth + 1, &child_excl, walk)?;
            max_child_height = max_child_height.max(child_h);
            reachable.extend(child_reach);
        }

        let max_height = if has_active_child { 1 + max_child_height } else { 0 };
        walk.memo.insert(
            (id, excl_key),
            MemoEntry {
                max_height,
                reachable: reachable.clone(),
            },
        );
        walk.visiting.remove(id);
        Ok((max_height, reachable))
    }

    let mut root_children: Vec<&str> = Vec::new();
    for inc in &root.include {
        if excluded.contains(inc.as_str()) {
            continue;
        }
        root_children.push(inc.as_str());
        dfs(inc, 1, &excluded, &mut walk)?;
    }

    struct EmitState<'a> {
        emitting: BTreeSet<&'a str>,
        memo_height: BTreeMap<&'a str, usize>,
        ordered: Vec<&'a PackNode>,
    }

    fn emit_post_order<'a>(id: &'a str, depth: usize, walk: &DagWalk<'a>, state: &mut EmitState<'a>) -> Result<usize, String> {
        if depth > MAX_INCLUDE_DEPTH {
            return Err(format!("{}: include DAG exceeds maximum depth {MAX_INCLUDE_DEPTH}", walk.owner));
        }
        if let Some(&cached_h) = state.memo_height.get(id) {
            if depth + cached_h > MAX_INCLUDE_DEPTH {
                return Err(format!("{}: include DAG exceeds maximum depth {MAX_INCLUDE_DEPTH}", walk.owner));
            }
            return Ok(cached_h);
        }
        if !state.emitting.insert(id) {
            return Err(format!("{}: cycle detected in synthesized preset graph involving '{id}'", walk.owner));
        }
        let node = &walk.all[id].node;
        let mut max_child_h = 0usize;
        let mut has_active_child = false;
        if let Some(children) = walk.active_children.get(id) {
            for inc in &node.include {
                if children.contains(inc.as_str()) {
                    let ch = emit_post_order(inc, depth + 1, walk, state)?;
                    max_child_h = max_child_h.max(ch);
                    has_active_child = true;
                }
            }
        }
        let height = if has_active_child { 1 + max_child_h } else { 0 };
        state.emitting.remove(id);
        state.memo_height.insert(id, height);
        state.ordered.push(node);
        Ok(height)
    }

    let mut state = EmitState {
        emitting: BTreeSet::new(),
        memo_height: BTreeMap::new(),
        ordered: Vec::new(),
    };
    for inc in root_children {
        emit_post_order(inc, 1, &walk, &mut state)?;
    }

    Ok(flatten_nodes(&state.ordered, root))
}

fn flatten_nodes(ancestors: &[&PackNode], leaf: &PackNode) -> CapabilityPack {
    let mut loadout = LoadoutLayer::default();
    let mut modifier_layers = Vec::with_capacity(ancestors.len() + 1);
    let mut visual = VisualLayer::default();
    let mut mechanisms = MechanismsLayer::default();
    let mut rule_slices: Vec<(RulesPolicy, &[EventRule], bool)> = Vec::with_capacity(ancestors.len() + 1);
    let mut clears_lower = false;

    for node in ancestors.iter().copied().chain(std::iter::once(leaf)) {
        loadout.compose(node.loadout.clone());
        modifier_layers.push(node.modifiers.clone());
        visual.compose(node.visual);
        mechanisms.compose(node.mechanisms.clone());
        clears_lower |= node.rules_cleared || node.rules_policy == RulesPolicy::Replace;
        rule_slices.push((node.rules_policy, &node.rules, node.rules_cleared));
    }

    let rules = compose_rules(rule_slices);
    let rules_policy = if clears_lower { RulesPolicy::Replace } else { RulesPolicy::Merge };
    let rules_cleared = clears_lower && rules.is_empty();
    CapabilityPack {
        exclude_presets: leaf.exclude_presets.clone(),
        loadout,
        modifier_layers,
        visual,
        mechanisms,
        rules_policy,
        rules_cleared,
        rules,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedPlayerState {
    pub loadout: LoadoutPack,
    pub modifiers: ResolvedModifiers,
    pub visual: VisualPack,
    pub mechanisms: MechanismsPack,
    pub rules: Vec<EventRule>,
}

/// Position of a winning rule in its active source pack.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Ord, PartialOrd, Hash)]
pub struct RuleSource {
    pub priority: OverlayPriority,
    pub layer_order: u64,
    pub rule_index: usize,
}

/// Ordered stack of active capability packs for one player; lower priority entries come first.
#[derive(Clone, Debug, Default)]
pub struct OverlayStack<'a> {
    layers: Vec<(OverlayPriority, u64, &'a CapabilityPack)>,
}

impl<'a> OverlayStack<'a> {
    pub fn team_base(mode: &'a super::Mode, is_t: bool) -> Self {
        let mut stack = Self::default();
        stack.push_ordered(OverlayPriority::DefaultsBase, 0, &mode.defaults_base);
        stack.push_ordered(OverlayPriority::ModeBase, 0, &mode.base);
        let team = if is_t { &mode.teams.t } else { &mode.teams.ct };
        if let Some(pack) = team {
            stack.push_ordered(OverlayPriority::Team, if is_t { 2 } else { 3 }, pack);
        }
        stack
    }

    pub(super) fn modifier_layers(&self) -> impl Iterator<Item = &'a ModifiersLayer> + Clone + '_ {
        self.layers.iter().flat_map(|(_, _, pack)| &pack.modifier_layers)
    }

    pub(super) fn mechanism_layers(&self) -> impl Iterator<Item = &'a MechanismsLayer> + '_ {
        self.layers.iter().map(|(_, _, pack)| &pack.mechanisms)
    }

    pub fn push(&mut self, priority: OverlayPriority, pack: &'a CapabilityPack) {
        self.push_ordered(priority, self.layers.len() as u64, pack);
    }

    /// Supply a stable layer order when the caller tracks layers across recompositions.
    pub fn push_ordered(&mut self, priority: OverlayPriority, order: u64, pack: &'a CapabilityPack) {
        self.layers.push((priority, order, pack));
    }

    pub fn resolve(self, rng: &mut impl Rng) -> ResolvedPlayerState {
        self.resolve_with_rule_sources(rng).0
    }

    /// Return rule sources in the same order as `ResolvedPlayerState::rules`.
    pub fn resolve_with_rule_sources(mut self, rng: &mut impl Rng) -> (ResolvedPlayerState, Vec<RuleSource>) {
        // Stable sort preserves declaration order within identical priority tiers.
        self.layers.sort_by_key(|(prio, seq, _)| (*prio, *seq));

        let mut loadout_acc = LoadoutLayer::default();
        let mut modifier_refs: Vec<&ModifiersLayer> = Vec::new();
        let mut visual_acc = VisualLayer::default();
        let mut mech_acc = MechanismsLayer::default();

        for (_, _, pack) in &self.layers {
            loadout_acc.compose(pack.loadout.clone());
            modifier_refs.extend(pack.modifier_layers.iter());
            visual_acc.compose(pack.visual);
            mech_acc.compose(pack.mechanisms.clone());
        }

        let (rules, sources) = compose_rule_entries(
            self.layers
                .iter()
                .map(|(priority, order, pack)| ((*priority, *order), pack.rules_policy, pack.rules.as_slice(), pack.rules_cleared)),
        )
        .into_iter()
        .map(|((priority, layer_order), rule_index, rule)| {
            (
                rule.clone(),
                RuleSource {
                    priority,
                    layer_order,
                    rule_index,
                },
            )
        })
        .unzip();
        let state = ResolvedPlayerState {
            loadout: loadout_acc.materialize(),
            modifiers: ResolvedModifiers::evaluate(modifier_refs, rng),
            visual: visual_acc.materialize(),
            mechanisms: mech_acc.materialize(),
            rules,
        };
        (state, sources)
    }
}
