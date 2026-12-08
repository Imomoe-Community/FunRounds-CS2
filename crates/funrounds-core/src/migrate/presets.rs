// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{MigrateError, MigrateOptions, MigrateWarning, Object, leaf, mode, put};
use crate::{
    AbilityPresetInput, Capabilities, Config, Mode, Mutator, MutatorRule, PlayerCapabilities,
    ability_presets::{MULTIPLIER_BOUNDS, preset_id},
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const STATS: [&str; 7] = [
    "speed",
    "gravity",
    "damage_multiplier",
    "damage_taken_multiplier",
    "crouch_damage_taken_multiplier",
    "fall_damage_scale",
    "recoil_impulse_scale",
];
const BASE_OVERRIDE_STATS: usize = 3;
fn mutator_caps() -> Capabilities {
    Capabilities {
        speed: true,
        gravity: true,
        friction: true,
        ground_acceleration: true,
        big_head: true,
        self_push: true,
        ..Capabilities::default()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MutatorPool {
    All,
    Solo,
}

pub(super) struct Extracted {
    used: BTreeSet<String>,
    ability_ids: BTreeMap<String, String>,
    boss_ids: Vec<String>,
    standalone_boss: BTreeSet<String>,
    resolved: BTreeMap<String, PlayerCapabilities>,
    generated_mutators: Vec<(Value, String)>,
    pub(super) personal: Object,
    pub(super) world: Object,
}

impl Extracted {
    pub(super) fn new(raw: &Value, config: &Config) -> Self {
        let mut result = Self {
            used: ["$schema", "presets", "world_presets"].into_iter().map(str::to_owned).collect(),
            ability_ids: BTreeMap::new(),
            boss_ids: Vec::new(),
            standalone_boss: BTreeSet::new(),
            resolved: BTreeMap::new(),
            generated_mutators: Vec::new(),
            personal: Object::new(),
            world: Object::new(),
        };
        for key in config.ability_presets.keys() {
            let id = result.allocate(key);
            result.ability_ids.insert(key.clone(), id);
        }
        let mut local = BTreeMap::new();
        for (section, boss) in [("ability_presets", false), ("boss_abilities", true)] {
            for (name, input) in raw[section].as_object().into_iter().flatten() {
                let id = if boss {
                    result.allocate(&format!("boss_{name}"))
                } else {
                    result.ability_ids[name].clone()
                };
                let typed: AbilityPresetInput = serde_json::from_value(input.clone()).expect("validated v1 preset");
                let group = typed.resolve(name).expect("validated v1 preset abilities");
                let mut value = player_pack(group.abilities);
                for key in ["name", "name_key", "description", "description_key", "weight", "tone"] {
                    put(&mut value, key, input.get(key).cloned());
                }
                if group.name.is_none() && group.name_key.is_none() {
                    value["name"] = json!(name);
                }
                if let Some(includes) = input["include"].as_array() {
                    value["include"] = json!(
                        includes
                            .iter()
                            .map(|reference| {
                                let reference = reference.as_str().expect("validated v1 preset reference");
                                &result.ability_ids[preset_id(reference)]
                            })
                            .collect::<Vec<_>>()
                    );
                }
                if boss && group.weight > 0 {
                    result.boss_ids.push(id.clone());
                }
                if boss && typed.include.is_empty() {
                    result.standalone_boss.insert(id.clone());
                }
                local.insert(id.clone(), group.abilities);
                result.personal.insert(id, value);
            }
        }
        result.resolve_clamped_presets(&local);
        result
    }

    fn resolve_clamped_presets(&mut self, local: &BTreeMap<String, PlayerCapabilities>) {
        fn visit<'a>(entries: &'a Object, id: &'a str, seen: &mut BTreeSet<&'a str>, order: &mut Vec<&'a str>) {
            if seen.insert(id) {
                if let Some(includes) = entries[id]["include"].as_array() {
                    for child in includes {
                        visit(entries, child.as_str().expect("rewritten preset reference"), seen, order);
                    }
                }
                order.push(id);
            }
        }
        let mut ancestry = BTreeMap::new();
        let mut saturated = BTreeSet::new();
        for id in local.keys() {
            if self.standalone_boss.contains(id) {
                self.resolved.insert(id.clone(), local[id]);
                continue;
            }
            let mut order = Vec::new();
            visit(&self.personal, id, &mut BTreeSet::new(), &mut order);
            let (capabilities, clamped) = PlayerCapabilities::compose_with_clamp(order.iter().map(|&id| local[id]));
            self.resolved.insert(id.clone(), capabilities);
            if clamped {
                saturated.insert(id.as_str());
            }
            ancestry.insert(id, order);
        }
        // A descendant must resolve from the original atoms, not from an
        // ancestor that was clamped when exposed as a standalone preset.
        let flatten: Vec<_> = ancestry
            .into_iter()
            .filter_map(|(id, order)| order.into_iter().any(|ancestor| saturated.contains(ancestor)).then_some(id))
            .collect();
        for id in flatten {
            let mut pack = player_pack(self.resolved[id]);
            let metadata = self.personal[id].as_object().expect("preset object");
            for key in ["name", "name_key", "description", "description_key", "weight", "tone"] {
                put(&mut pack, key, metadata.get(key).cloned());
            }
            self.personal.insert(id.clone(), pack);
        }
    }

    fn allocate(&mut self, desired: &str) -> String {
        let base: String = desired
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
            .collect();
        if self.used.insert(base.clone()) {
            return base;
        }
        (2..)
            .map(|suffix| format!("{base}_{suffix}"))
            .find(|candidate| self.used.insert(candidate.clone()))
            .expect("available ID")
    }

    fn pool(&self, pool: &crate::PresetPool) -> Vec<String> {
        pool.iter().map(|entry| self.ability_ids[&entry.key].clone()).collect()
    }

    pub(super) fn distribute(
        &mut self,
        mode: &Mode,
        raw: &Value,
        defaults: &Value,
        out: &mut Value,
        options: &MigrateOptions,
        warnings: &mut Vec<MigrateWarning>,
    ) -> Result<(), MigrateError> {
        let mut boss = if mode.boss_battle.is_some() || mode.boss_evolution.is_some() {
            self.boss_ids.clone()
        } else {
            Vec::new()
        };
        let (mut role, mut aura) = mode
            .vip
            .as_ref()
            .map_or_else(|| (Vec::new(), Vec::new()), |vip| (self.pool(&vip.roles), self.pool(&vip.team_buff_pool)));
        let mut skill = mode.skill_pick.as_ref().map_or_else(Vec::new, |skill| self.pool(&skill.pool));
        let solo = mode.mutators.solo.as_ref();
        let mut solo_presets = solo.and_then(|rule| rule.presets.as_ref()).map_or_else(Vec::new, |pool| self.pool(pool));

        let mut set = [false; BASE_OVERRIDE_STATS];
        let mode_base = [mode.speed, mode.gravity, mode.damage.multiplier];
        let active_solo = solo.is_some_and(|rule| rule.chance > 0.0);
        let other_grant = !role.is_empty() || !aura.is_empty() || !skill.is_empty() || (active_solo && !solo_presets.is_empty());
        let vip_includes_self = mode.vip.as_ref().is_some_and(|vip| vip.buff_applies_to_vip);
        for (index, stat) in STATS.into_iter().enumerate() {
            let (min, max) = MULTIPLIER_BOUNDS[index];
            let standalone_outside_bounds = boss.iter().any(|id| {
                self.standalone_boss.contains(id)
                    && self.resolved[id].multipliers()[index].is_some_and(|value| {
                        let value = wire_factor(index, value);
                        value < min || value > max
                    })
            });
            let range = |ids: &[String]| FactorRange::of(ids.iter().filter_map(|id| self.resolved[id].multipliers()[index]));
            let roles = range(&role);
            let auras = range(&aura);
            let (roles, auras) = if vip_includes_self {
                (roles, auras)
            } else {
                (union(roles, auras), None)
            };
            let pools = [
                range(&boss),
                roles,
                auras,
                range(&skill),
                if active_solo { range(&solo_presets) } else { None },
            ];
            let layers = pools.iter().flatten().count();
            let non_unit_base = mode_base.get(index).copied().filter(|&value| value != 1.0);
            let legacy_draw = index < 2 && {
                let kind = if index == 0 { Mutator::Speed } else { Mutator::Gravity };
                [mode.mutators.all.as_ref(), solo.filter(|rule| rule.presets.is_none())]
                    .into_iter()
                    .flatten()
                    .any(|rule| rule.chance > 0.0 && rule.candidates.contains(&kind) && kind.availability(mode, mutator_caps()).is_ok())
            };
            let reason = if standalone_outside_bounds && other_grant {
                Some("standalone boss multiplier outside the v1 clamp coexists with another grant")
            } else if legacy_draw && layers > 0 {
                Some("a legacy world or solo mutator can draw this stat alongside a grant")
            } else if non_unit_base.is_some() && layers > 1 {
                Some("multiple co-reachable grants set this stat over a non-unit mode base")
            } else if let Some(product) = stacked_products(pools)
                && (product.min < min || product.max > max)
            {
                Some("co-reachable grant products exceed the v1 clamp")
            } else {
                None
            };
            if let Some(reason) = reason {
                let warning = MigrateWarning {
                    mode: mode.id.clone(),
                    stat,
                    reason,
                };
                if !options.allow_v2_numeric_stacking {
                    return Err(MigrateError::NumericStacking(warning));
                }
                warnings.push(warning);
            } else if let Some(base) = non_unit_base
                && layers == 1
            {
                set[index] = true;
                out["base"]["modifiers"][stat] = json!({"set": wire_factor(index, base)});
            }
        }
        if set.contains(&true) {
            let mut variants = BTreeMap::new();
            for id in boss
                .iter_mut()
                .chain(&mut role)
                .chain(&mut aura)
                .chain(&mut skill)
                .chain(&mut solo_presets)
            {
                if let Some(variant) = variants.get(id) {
                    *id = String::clone(variant);
                } else {
                    let variant = self.set_variant(id, &mode.id, &set);
                    variants.insert(id.clone(), variant.clone());
                    *id = variant;
                }
            }
        }

        let mut grants = Vec::new();
        if mode.boss_battle.is_some() {
            out["world"]["boss_battle"]["boss_pool"] = json!(boss);
        }
        if mode.boss_evolution.is_some() {
            out["world"]["boss_evolution"]["boss_pool"] = json!(boss);
        }
        if let Some(vip) = &mode.vip {
            // The linked pool uses TeamAura priority and follows the selected VIP's lifecycle.
            grants.push(json!({
                "id": "vip", "layer": "role", "select": {"kind": "per_team", "count": 1},
                "delivery": {"kind": "auto"}, "lifecycle": "alive_bound",
                "payload": {"self_pool": role, "team_aura_pool": aura, "aura_include_self": vip.buff_applies_to_vip},
            }));
        }
        if let Some(s) = &mode.skill_pick {
            grants.push(json!({
                "id": "skill_pick", "layer": "skill_pick", "select": {"kind": "all_players"},
                "delivery": choice(s.offer_count, s.timeout_seconds, s.allow_skip_random), "lifecycle": "round",
                "payload": {"self_pool": skill},
            }));
        }
        if let Some(rule) = &mode.mutators.all {
            let (entries, excludes) = self.mutator_pool(mode, raw, defaults, rule, MutatorPool::All);
            if entries.len() > excludes.len() {
                out["world"]["mutators"] = json!({
                    "entries": entries, "exclude_presets": excludes, "chance": rule.chance, "count": rule.count,
                });
            }
        }
        if let Some(rule) = solo {
            let mut solo_grant = json!({"id": "solo_mutator", "layer": "solo_mutator", "lifecycle": "round"});
            if rule.presets.is_some() {
                solo_grant["select"] = json!({"kind": "random_players", "count": 1, "chance": rule.chance});
                solo_grant["delivery"] = rule
                    .choice_count
                    .map_or(json!({"kind": "auto"}), |count| choice(count, rule.timeout_seconds, true));
                solo_grant["payload"]["self_pool"] = json!(solo_presets);
                grants.push(solo_grant);
            } else {
                let (entries, excludes) = self.mutator_pool(mode, raw, defaults, rule, MutatorPool::Solo);
                if entries.len() > excludes.len() {
                    solo_grant["select"] = json!({"kind": "per_drawn_entry", "count": rule.count, "chance": rule.chance});
                    solo_grant["delivery"] = json!({"kind": "auto"});
                    solo_grant["payload"]["self_pool"] = json!(entries);
                    solo_grant["exclude_presets"] = json!(excludes);
                    grants.push(solo_grant);
                }
            }
        }
        if !grants.is_empty() {
            out["grants"] = json!(grants);
        }
        Ok(())
    }

    fn set_variant(&mut self, id: &str, owner: &str, set: &[bool; BASE_OVERRIDE_STATS]) -> String {
        let ops = self.resolved[id].multipliers();
        if !set.iter().zip(&ops).any(|(&set, value)| set && value.is_some()) {
            return id.to_owned();
        }

        // In v2 a Set does not remove earlier multipliers. Strip the selected
        // stat from every included node, then Set the composed v1 value at the root.
        let mut stripped = BTreeMap::new();
        let stripped_id = self.strip_stats(id, owner, set, &mut stripped);
        for (index, (&strip, stat)) in set.iter().zip(STATS).enumerate() {
            if let (true, Some(value)) = (strip, ops[index]) {
                self.personal[&stripped_id]["modifiers"][stat] = json!({"set": wire_factor(index, value)});
            }
        }
        stripped_id
    }

    fn strip_stats(&mut self, id: &str, owner: &str, set: &[bool; BASE_OVERRIDE_STATS], memo: &mut BTreeMap<String, String>) -> String {
        if let Some(result) = memo.get(id) {
            return result.clone();
        }
        let original = &self.personal[id];
        let mut preset = original.clone();
        if let Some(modifiers) = preset.get_mut("modifiers").and_then(Value::as_object_mut) {
            for (stat, strip) in STATS.into_iter().zip(set) {
                if *strip {
                    modifiers.remove(stat);
                }
            }
        }
        let changed_here = original != &preset;
        let mut changed_include = false;
        if let Some(includes) = preset.get_mut("include").and_then(Value::as_array_mut) {
            for include in includes {
                let original = include.as_str().expect("rewritten preset reference");
                let child = self.strip_stats(original, owner, set, memo);
                changed_include |= child != original;
                *include = json!(child);
            }
        }
        let result = if changed_here || changed_include {
            let result = self.allocate(&format!("{id}_{owner}"));
            self.personal.insert(result.clone(), preset);
            result
        } else {
            id.to_owned()
        };
        memo.insert(id.to_owned(), result.clone());
        result
    }

    fn mutator_pool(&mut self, mode: &Mode, raw: &Value, defaults: &Value, rule: &MutatorRule, scope: MutatorPool) -> (Vec<Value>, Vec<String>) {
        let mut entries = Vec::new();
        let mut excludes = Vec::new();
        let section = if scope == MutatorPool::All { "all" } else { "solo" };
        for &kind in &rule.candidates {
            let key = kind.to_string();
            let draw = || leaf(raw, defaults, &format!("/mutators/{section}/{key}")).expect("validated mutator draw");
            let (mut value, world) = match kind {
                Mutator::GroundAcceleration => (json!({"ground_acceleration": 10.0}), true),
                Mutator::Friction => (json!({"friction": draw()}), true),
                Mutator::Speed | Mutator::Gravity => (json!({"modifiers": {key.as_str(): {"mul": draw()}}}), false),
                Mutator::BigHead if scope == MutatorPool::Solo => (json!({"modifiers": {"head_scale": {"set": 1.5}}}), false),
                Mutator::BigHead => (json!({"mechanisms": {"big_head": {}}}), false),
                Mutator::SelfPush => (json!({"mechanisms": {"self_push": "forced"}}), false),
            };
            value["name"] = json!(key);
            value["mutator_key"] = json!(key);
            let id = if let Some((_, id)) = self.generated_mutators.iter().find(|(preset, _)| preset == &value) {
                id.clone()
            } else {
                let id = self.allocate(&format!("mut_{key}"));
                self.generated_mutators.push((value.clone(), id.clone()));
                let target = if world { &mut self.world } else { &mut self.personal };
                target.insert(id.clone(), value);
                id
            };
            if kind.availability(mode, mutator_caps()).is_err() {
                excludes.push(id.clone());
            }
            entries.push(if world { json!({"world_preset": id}) } else { json!(id) });
        }
        (entries, excludes)
    }
}

#[derive(Clone, Copy)]
struct FactorRange {
    min: f64,
    max: f64,
}

impl FactorRange {
    fn of(factors: impl Iterator<Item = f32>) -> Option<Self> {
        factors.fold(None, |range, value| {
            let value = f64::from(value);
            union(range, Some(Self { min: value, max: value }))
        })
    }

    fn multiply(self, other: Self) -> Self {
        let products = [self.min * other.min, self.min * other.max, self.max * other.min, self.max * other.max];
        Self {
            min: products.into_iter().reduce(f64::min).expect("four endpoint products"),
            max: products.into_iter().reduce(f64::max).expect("four endpoint products"),
        }
    }
}

fn union(left: Option<FactorRange>, right: Option<FactorRange>) -> Option<FactorRange> {
    match (left, right) {
        (Some(a), Some(b)) => Some(FactorRange {
            min: a.min.min(b.min),
            max: a.max.max(b.max),
        }),
        _ => left.or(right),
    }
}

fn stacked_products(pools: [Option<FactorRange>; 5]) -> Option<FactorRange> {
    let (mut single, mut stacked) = (None, None);
    for pool in pools.into_iter().flatten() {
        // One choice per pool; absent layers are represented by retaining
        // the old endpoints. Track products of at least two separately.
        let with_pool = union(single, stacked).map(|range: FactorRange| range.multiply(pool));
        stacked = union(stacked, with_pool);
        single = union(single, Some(pool));
    }
    stacked
}

fn wire_factor(index: usize, value: f32) -> f64 {
    if STATS[index] == "damage_multiplier" && value.abs() == 1.0e30_f32 {
        // The v1 f32 representation of 1e30 is just outside v2's f64 bound.
        f64::from(value.signum()) * 1.0e30
    } else {
        f64::from(value)
    }
}

fn choice(offer_count: u8, timeout_seconds: f32, allow_skip_random: bool) -> Value {
    json!({"kind": "choice_card", "offer_count": offer_count, "timeout_seconds": timeout_seconds, "allow_skip_random": allow_skip_random})
}

fn player_pack(p: PlayerCapabilities) -> Value {
    let mut pack = json!({});
    for (index, (key, value)) in STATS.into_iter().zip(p.multipliers()).enumerate() {
        if let Some(value) = value {
            pack["modifiers"][key] = json!({"mul": wire_factor(index, value)});
        }
    }
    for (key, value) in [("head_scale", p.head_scale), ("body_scale", p.body_scale)] {
        if let Some(value) = value {
            pack["modifiers"][key] = json!({"set": value});
        }
    }
    if let Some(value) = p.fixed_outgoing_damage {
        pack["modifiers"]["fixed_outgoing_damage"] = json!(value);
    }
    if p.headshots_only {
        pack["modifiers"]["headshots"] = json!("only");
    }
    if let Some(ammo) = p.ammo {
        pack["loadout"]["ammo"] = json!(match ammo {
            crate::Ammo::Inherit => "inherit",
            crate::Ammo::Reserve => "reserve",
            crate::Ammo::Clip => "clip",
            crate::Ammo::SingleShot => "single_shot",
        });
    }
    if let Some(ghost) = p.ghost {
        pack["visual"]["ghost"] = mode::ghost(ghost, true);
    }
    let mut mechanisms = json!({});
    for (key, enabled) in [
        ("throwing_knives", p.throwing_knives),
        ("auto_jump", p.bunnyhop),
        ("autostrafe", p.autostrafe),
        ("silent_footsteps", p.silent_footsteps),
        ("first_hit_invulnerable", p.first_hit_invulnerable),
    ] {
        if enabled {
            mechanisms[key] = json!(true);
        }
    }
    if let Some(value) = p.grapple {
        mechanisms["grapple"] = json!({"max_distance": value.max_distance, "max_speed": value.max_speed, "pull_gain": value.pull_gain});
    }
    if let Some(value) = p.explosive_bullets {
        mechanisms["explosive_bullets"] =
            json!({"cooldown_seconds": value.cooldown_seconds, "damage": mode::attribute(value.damage), "radius": mode::attribute(value.radius)});
    }
    if let Some(value) = p.low_hp_ramp {
        mechanisms["low_hp_ramp"] = json!({"max_speed": value.max_speed, "max_damage": value.max_damage});
    }
    if let Some(value) = p.landing_bounce {
        mechanisms["landing_bounce"] = json!(value);
    }
    if let Some(value) = p.self_push {
        mechanisms["self_push"] = json!({"enabled": true, "forced": true, "impulse_scale": value.impulse_scale});
    }
    if mechanisms.as_object().is_some_and(|entries| !entries.is_empty()) {
        pack["mechanisms"] = mechanisms;
    }
    let mut rules = Vec::new();
    if let Some(value) = p.kill_heal_fraction {
        rules.push(json!({
            "slot": "kill_heal_fraction", "when": {"trigger": "on_kill", "enemy_only": true},
            "do": [{"action": "heal", "max_health_fraction": value, "max_health_basis": "native_max_health", "cap": "native_max_health"}],
        }));
    }
    let hit = json!({"trigger": "on_hit", "source": "any_player_damage", "include_lethal": false, "require_health_loss": false});
    if let Some(value) = p.hit_knockback {
        rules.push(json!({"slot": "hit_knockback", "when": hit, "do": [{"action": "knockback", "impulse": value}]}));
    }
    if let Some(value) = p.hit_steal_bullet_chance {
        rules.push(json!({"slot": "hit_steal_bullet_chance", "when": hit, "chance": value, "do": [{"action": "steal_ammo", "clip_bullets": 1}]}));
    }
    if let Some(value) = p.chain_damage {
        rules.push(json!({
            "slot": "chain_damage", "when": {"trigger": "on_hit", "source": "any_player_damage", "include_lethal": true},
            "do": [{"action": "chain_damage", "fraction": value.fraction, "radius": value.radius}],
        }));
    }
    if let Some(value) = p.revive_once {
        rules.push(json!({
            "slot": "revive_once", "when": {"trigger": "on_death"}, "chance": value.chance, "uses_per_life": 1, "limit_scope": "round_connection",
            "do": [{"action": "revive", "at_death_spot": value.at_death_spot, "consume_uses_before_chance": true}],
        }));
    }
    if !rules.is_empty() {
        pack["rules"] = json!(rules);
    }
    pack
}
