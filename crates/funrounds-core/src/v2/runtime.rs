// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Round-local draws and grant planning. The adapter supplies RNG and live eligibility.

mod event_rules;

#[cfg(test)]
pub(super) use event_rules::select_executable_actions;
pub use event_rules::{RuleContext, RuleDecision, RuleEvent, RuleTarget, RuleTracker};

use super::loadout::CanonicalWeaponsPlan;
use super::modifiers::{BODY_HEAD_SCALE_BOUNDS, HelmetPolicy, HelmetPolicyKeyword, MOVEMENT_BOUNDS, ModifiersLayer};
use super::primitives::{DrawPiece, NullableOverride, NumericBounds, evaluate_sampled_numeric};
use super::rules::RuleTeam;
use super::{
    BossEvolutionSettingsV2, CapabilityPack, Config, DrawValue, GrantChannel, GrantDelivery, GrantLayer, GrantSelect, Mode, MutatorEntryRef,
    MutatorKey, NumericMod, OptionalOverride, OverlayStack, PoolEntry, Preset, SelfPushSettingsV2, WeaponsPlan, WorldMutatorsSettings, WorldPreset,
};
use crate::{AbilityTone, BigHeadSettings, BigHeadTarget};
use rand::{
    Rng, RngExt,
    seq::{IndexedRandom, SliceRandom},
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// A named preset or a single inline pool entry, with the metadata needed for offers and audit.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedPoolEntry {
    /// Preset ID, or `inline[index]` within this pool.
    pub id: String,
    pub name: Option<String>,
    pub name_key: Option<String>,
    pub description: Option<String>,
    pub description_key: Option<String>,
    pub tone: AbilityTone,
    pub weight: u32,
    pub mutator_key: Option<MutatorKey>,
    pub pack: Box<CapabilityPack>,
}

/// Runtime and static reachability use the same rules for expanding a pool.
#[derive(Clone, Copy)]
pub(super) enum PoolCandidate<'a> {
    Preset(&'a Preset),
    Inline(usize, &'a PoolEntry),
}

impl<'a> PoolCandidate<'a> {
    pub(super) fn pack(self) -> &'a CapabilityPack {
        match self {
            Self::Preset(preset) => &preset.pack,
            Self::Inline(_, PoolEntry::Inline { pack, .. }) => pack,
            Self::Inline(..) => unreachable!("only inline candidates carry an index"),
        }
    }

    pub(super) fn id(self) -> String {
        match self {
            Self::Preset(preset) => preset.id.clone(),
            Self::Inline(index, _) => format!("inline[{index}]"),
        }
    }

    pub(super) fn mutator_key(self) -> Option<MutatorKey> {
        match self {
            Self::Preset(preset) => preset.mutator_key,
            Self::Inline(..) => None,
        }
    }

    fn resolve(self) -> ResolvedPoolEntry {
        match self {
            Self::Preset(preset) => ResolvedPoolEntry {
                id: preset.id.clone(),
                name: preset.name.clone(),
                name_key: preset.name_key.clone(),
                description: preset.description.clone(),
                description_key: preset.description_key.clone(),
                tone: preset.tone,
                weight: preset.weight,
                mutator_key: preset.mutator_key,
                pack: Box::new(preset.pack.clone()),
            },
            Self::Inline(
                index,
                PoolEntry::Inline {
                    pack,
                    weight,
                    tone,
                    name,
                    name_key,
                    description,
                    description_key,
                },
            ) => ResolvedPoolEntry {
                id: format!("inline[{index}]"),
                name: name.clone(),
                name_key: name_key.clone(),
                description: description.clone(),
                description_key: description_key.clone(),
                tone: *tone,
                weight: *weight,
                mutator_key: None,
                pack: pack.clone(),
            },
            Self::Inline(..) => unreachable!("only inline candidates carry an index"),
        }
    }
}

fn included(id: &str, tags: &[String], weight: u32, exclude_presets: &[String], exclude_tags: &[String]) -> bool {
    weight > 0 && !exclude_presets.iter().any(|excluded| excluded == id) && !tags.iter().any(|tag| exclude_tags.contains(tag))
}

pub(super) fn pool_candidates<'a>(
    entries: &'a [PoolEntry],
    presets: &'a BTreeMap<String, Preset>,
    exclude_presets: &[String],
    exclude_tags: &[String],
) -> Vec<PoolCandidate<'a>> {
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let mut add = |preset: &'a Preset| {
            if included(&preset.id, &preset.tags, preset.weight, exclude_presets, exclude_tags) && seen.insert(&preset.id) {
                result.push(PoolCandidate::Preset(preset));
            }
        };
        match entry {
            PoolEntry::Preset(id) => presets.get(id).into_iter().for_each(&mut add),
            PoolEntry::Tag(tag) => presets.values().filter(|preset| preset.tags.contains(tag)).for_each(&mut add),
            PoolEntry::Inline { weight, .. } if *weight > 0 => result.push(PoolCandidate::Inline(index, entry)),
            PoolEntry::Inline { .. } => {}
        }
    }
    result
}

/// Expand references in declaration order. Tag matches use the preset map's ID order.
pub fn expand_pool(
    entries: &[PoolEntry],
    presets: &BTreeMap<String, Preset>,
    exclude_presets: &[String],
    exclude_tags: &[String],
) -> Vec<ResolvedPoolEntry> {
    pool_candidates(entries, presets, exclude_presets, exclude_tags)
        .into_iter()
        .map(PoolCandidate::resolve)
        .collect()
}

fn weighted_index<T>(entries: &[T], weight: impl Fn(&T) -> u32, rng: &mut impl Rng) -> Option<usize> {
    let total: u64 = entries.iter().map(|entry| u64::from(weight(entry))).sum();
    if total == 0 {
        return None;
    }
    let mut roll = rng.random_range(0..total);
    entries.iter().position(|entry| {
        let current = u64::from(weight(entry));
        if roll < current {
            true
        } else {
            roll -= current;
            false
        }
    })
}

fn roll_chance(chance: f32, rng: &mut impl Rng) -> bool {
    chance >= 1.0 || (chance > 0.0 && rng.random_bool(f64::from(chance)))
}

/// Draw at most `count` distinct positive-weight entries.
pub fn draw_weighted_without_replacement<'a>(entries: &'a [ResolvedPoolEntry], count: usize, rng: &mut impl Rng) -> Vec<&'a ResolvedPoolEntry> {
    draw_entries(entries.iter().filter(|entry| entry.weight > 0).collect(), count, rng)
}

fn draw_entries<'a>(mut candidates: Vec<&'a ResolvedPoolEntry>, count: usize, rng: &mut impl Rng) -> Vec<&'a ResolvedPoolEntry> {
    let mut drawn = Vec::with_capacity(count.min(candidates.len()));
    for _ in 0..count {
        let Some(index) = weighted_index(&candidates, |entry| entry.weight, rng) else {
            break;
        };
        drawn.push(candidates.swap_remove(index));
    }
    drawn
}

/// Pick uniformly from the offered cards, regardless of their original draw weights.
pub fn pick_timeout_fallback<'a>(offers: &'a [ResolvedPoolEntry], rng: &mut impl Rng) -> Option<&'a ResolvedPoolEntry> {
    offers.choose(rng)
}

impl CapabilityPack {
    /// Freeze draws for this activation while retaining their cross-layer operations.
    /// Event action parameters keep their own execution-time sampling semantics.
    pub fn sample_fixed(&self, rng: &mut impl Rng) -> Self {
        let mut pack = self.clone();
        pack.freeze_draws(rng);
        pack
    }

    fn freeze_draws(&mut self, rng: &mut impl Rng) {
        fn freeze<T: Copy, R: Rng>(modifier: &mut Option<NumericMod<T>>, rng: &mut R, sample_set: impl FnOnce(&DrawValue<T>, &mut R) -> T) {
            if let Some(modifier) = modifier {
                if let Some(draw) = &mut modifier.set {
                    *draw = DrawValue::Fixed(sample_set(draw, rng));
                }
                if let Some(draw) = &mut modifier.mul {
                    *draw = DrawValue::Fixed(draw.sample(rng));
                }
            }
        }

        for layer in &mut self.modifier_layers {
            if layer.helmet == NullableOverride::Value(HelmetPolicy::Keyword(HelmetPolicyKeyword::Random)) {
                layer.helmet = NullableOverride::Value(HelmetPolicy::Fixed(rng.random()));
            }
            freeze(&mut layer.health, rng, DrawValue::<i32>::sample);
            freeze(&mut layer.armor, rng, DrawValue::<i32>::sample);
            for modifier in [
                &mut layer.speed,
                &mut layer.gravity,
                &mut layer.damage_multiplier,
                &mut layer.damage_taken_multiplier,
                &mut layer.crouch_damage_taken_multiplier,
                &mut layer.fall_damage_scale,
                &mut layer.fire_rate,
                &mut layer.recoil_view_scale,
                &mut layer.recoil_impulse_scale,
                &mut layer.body_scale,
                &mut layer.head_scale,
                &mut layer.healing_cap_base_multiple,
            ] {
                freeze(modifier, rng, DrawValue::<f64>::sample);
            }
        }
    }
}

impl ResolvedPoolEntry {
    pub fn sample_fixed(&self, rng: &mut impl Rng) -> Self {
        let mut sampled = self.clone();
        sampled.pack.freeze_draws(rng);
        sampled
    }
}

#[derive(Clone, Copy)]
pub(super) enum WorldCandidate<'a> {
    World(&'a WorldPreset),
    Player(&'a Preset),
}

impl WorldCandidate<'_> {
    fn weight(self) -> u32 {
        match self {
            Self::World(preset) => preset.weight,
            Self::Player(preset) => preset.weight,
        }
    }

    fn mutator_key(self) -> Option<MutatorKey> {
        match self {
            Self::World(preset) => preset.mutator_key,
            Self::Player(preset) => preset.mutator_key,
        }
    }
}

pub(super) fn world_candidates<'a>(settings: &WorldMutatorsSettings, config: &'a Config) -> Vec<WorldCandidate<'a>> {
    let mut seen = BTreeSet::new();
    let mut candidates = Vec::new();
    for entry in &settings.entries {
        let mut add = |candidate: WorldCandidate<'a>| {
            let (world, id, tags) = match candidate {
                WorldCandidate::World(preset) => (true, &preset.id, &preset.tags),
                WorldCandidate::Player(preset) => (false, &preset.id, &preset.tags),
            };
            if included(id, tags, candidate.weight(), &settings.exclude_presets, &settings.exclude_tags) && seen.insert((world, id)) {
                candidates.push(candidate);
            }
        };
        match entry {
            MutatorEntryRef::WorldPreset(id) => config.world_presets.get(id).map(WorldCandidate::World).into_iter().for_each(&mut add),
            MutatorEntryRef::Preset(id) => config.presets.get(id).map(WorldCandidate::Player).into_iter().for_each(&mut add),
            MutatorEntryRef::Tag(tag) => {
                config
                    .presets
                    .values()
                    .filter(|p| p.tags.contains(tag))
                    .map(WorldCandidate::Player)
                    .for_each(&mut add);
                config
                    .world_presets
                    .values()
                    .filter(|p| p.tags.contains(tag))
                    .map(WorldCandidate::World)
                    .for_each(&mut add);
            }
        }
    }
    candidates
}

/// Values sampled once from a global WorldPreset.
#[derive(Clone, Debug, PartialEq)]
pub struct SampledWorldPreset {
    pub id: String,
    pub mutator_key: Option<MutatorKey>,
    pub friction: Option<f32>,
    pub ground_acceleration: Option<f32>,
    pub time_scale: Option<f32>,
    pub bounce: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SampledWorldMutator {
    World(SampledWorldPreset),
    Player(ResolvedPoolEntry),
}

/// Whether a sampled mutator changes its key relative to the mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyOccupancy {
    Unchanged,
    Occupied(MutatorKey),
    Indeterminate(MutatorKey),
}

impl SampledWorldMutator {
    /// Analyze the key before any world mutator is applied, without guessing on search exhaustion.
    pub fn key_occupancy_for_mode(&self, mode: &Mode) -> KeyOccupancy {
        let (key, status) = match self {
            Self::World(preset) => {
                let Some(key) = preset.mutator_key else {
                    return KeyOccupancy::Unchanged;
                };
                let changed = match key {
                    MutatorKey::Friction => preset.friction.is_some_and(|v| v != mode.world.friction.unwrap_or(5.2)),
                    MutatorKey::GroundAcceleration => preset
                        .ground_acceleration
                        .is_some_and(|v| v != mode.world.ground_acceleration.unwrap_or(5.5)),
                    _ => false,
                };
                (key, ChangeStatus::from_changed(changed))
            }
            Self::Player(entry) => {
                let Some(key) = entry.mutator_key else {
                    return KeyOccupancy::Unchanged;
                };
                let status = ChangeStatus::any([true, false].into_iter().map(|is_t| {
                    let stack = OverlayStack::team_base(mode, is_t);
                    match key {
                        MutatorKey::Speed | MutatorKey::Gravity => {
                            let field: fn(&ModifiersLayer) -> Option<&NumericMod<f64>> = if key == MutatorKey::Speed {
                                |layer| layer.speed.as_ref()
                            } else {
                                |layer| layer.gravity.as_ref()
                            };
                            modifier_changes_over_base(&stack, &entry.pack, field, MOVEMENT_BOUNDS)
                        }
                        MutatorKey::BigHead => {
                            let before = stack.mechanism_layers().fold(None, |previous, layer| layer.big_head.apply(previous));
                            let after = entry.pack.mechanisms.big_head.apply(before);
                            if stack.modifier_layers().any(|layer| layer.head_scale.is_some()) {
                                modifier_changes_over_base(&stack, &entry.pack, |layer| layer.head_scale.as_ref(), BODY_HEAD_SCALE_BOUNDS)
                            } else {
                                let head_scale = entry.pack.modifier_layers.iter().filter_map(|layer| layer.head_scale.as_ref());
                                let changed = if head_scale.clone().next().is_some() {
                                    // Only the sampled pack supplies an explicit scale, so it is constant.
                                    let scale = evaluate_sampled_numeric(head_scale.map(fixed_ops), BODY_HEAD_SCALE_BOUNDS);
                                    constant_all_player_head_scale(before) != Some(scale as f32)
                                } else {
                                    effective_big_head(before) != effective_big_head(after)
                                };
                                ChangeStatus::from_changed(changed)
                            }
                        }
                        MutatorKey::SelfPush => {
                            let before = stack
                                .mechanism_layers()
                                .fold(None, |previous, layer| layer.self_push.as_ref().apply(previous));
                            let after = entry.pack.mechanisms.self_push.as_ref().apply(before);
                            ChangeStatus::from_changed((is_effective_self_push(before) || is_effective_self_push(after)) && after != before)
                        }
                        _ => ChangeStatus::Unchanged,
                    }
                }));
                (key, status)
            }
        };
        match status {
            ChangeStatus::Changed => KeyOccupancy::Occupied(key),
            ChangeStatus::Indeterminate => KeyOccupancy::Indeterminate(key),
            ChangeStatus::Unchanged => KeyOccupancy::Unchanged,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum EffectiveBigHead {
    All { chance: f32, min_scale: f32, max_scale: f32 },
    Solo { chance: f32, scale: f32 },
}

fn effective_big_head(settings: Option<BigHeadSettings>) -> Option<EffectiveBigHead> {
    let settings = settings.filter(|settings| settings.chance > 0.0)?;
    let chance = settings.chance.min(1.0);
    match settings.target {
        BigHeadTarget::All {} if settings.min_scale != 1.0 || settings.max_scale != 1.0 => Some(EffectiveBigHead::All {
            chance,
            min_scale: settings.min_scale,
            max_scale: settings.max_scale,
        }),
        BigHeadTarget::Solo { scale } if scale != 1.0 => Some(EffectiveBigHead::Solo { chance, scale }),
        _ => None,
    }
}

fn is_effective_self_push(settings: Option<&SelfPushSettingsV2>) -> bool {
    settings.is_some_and(|settings| settings.enabled && settings.impulse_scale > 0.0)
}

fn constant_all_player_head_scale(before: Option<BigHeadSettings>) -> Option<f32> {
    match effective_big_head(before) {
        Some(EffectiveBigHead::All {
            chance,
            min_scale,
            max_scale,
        }) if chance == 1.0 && min_scale == max_scale => Some(min_scale),
        Some(_) => None,
        None => Some(1.0),
    }
}

fn fixed_ops(modifier: &NumericMod<f64>) -> (Option<f64>, Option<f64>, Option<f64>, Option<f64>) {
    let fixed = |draw: &DrawValue<f64>| draw.as_fixed().expect("world mutator draws were frozen");
    (
        modifier.set.as_ref().map(fixed),
        modifier.add,
        modifier.add_pct,
        modifier.mul.as_ref().map(fixed),
    )
}

impl DrawPiece {
    fn endpoints(self) -> (f64, f64) {
        match self {
            Self::Point(value) => (value, value),
            Self::Continuous(lo, hi) => (lo, hi),
            Self::IntegerRange(lo, hi) => (lo as f64, hi as f64),
        }
    }
}

const MAX_MUL_PIECES: usize = 256;
const MAX_MUL_SEARCH_NODES: usize = 4096;

fn normalize_mul_pieces(pieces: Vec<DrawPiece>) -> Vec<DrawPiece> {
    let positive_zero = |value: f64| if value == 0.0 { 0.0 } else { value };
    let mut points = Vec::new();
    let mut intervals = Vec::new();
    let mut integers = Vec::new();
    for piece in pieces {
        match piece {
            DrawPiece::Point(value) => points.push(positive_zero(value)),
            DrawPiece::Continuous(lo, hi) => {
                if let Some(values) = small_nonneg_float_range(lo, hi).filter(|values| values.len() <= 16) {
                    points.extend(values);
                } else {
                    intervals.push((positive_zero(lo), positive_zero(hi)));
                }
            }
            DrawPiece::IntegerRange(lo, hi) if hi.saturating_sub(lo) <= 16 => {
                points.extend((lo..=hi).map(|value| value as f64));
            }
            DrawPiece::IntegerRange(lo, hi) => integers.push((lo, hi)),
        }
    }

    intervals.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (lo, hi) in intervals {
        if let Some(last) = merged.last_mut()
            && lo <= last.1
        {
            last.1 = last.1.max(hi);
        } else {
            merged.push((lo, hi));
        }
    }

    points.sort_unstable_by(f64::total_cmp);
    points.dedup();
    points.retain(|&value| {
        let interval = merged.partition_point(|&(_, hi)| hi < value);
        let covered_by_interval = merged.get(interval).is_some_and(|&(lo, _)| lo <= value);
        let covered_by_integer = value.fract() == 0.0 && integers.iter().any(|&(lo, hi)| lo as f64 <= value && value <= hi as f64);
        !covered_by_interval && !covered_by_integer
    });

    let mut normalized: Vec<_> = points
        .into_iter()
        .map(DrawPiece::Point)
        .chain(merged.into_iter().map(|(lo, hi)| DrawPiece::Continuous(lo, hi)))
        .chain(integers.into_iter().map(|(lo, hi)| DrawPiece::IntegerRange(lo, hi)))
        .collect();
    normalized.sort_unstable_by(|a, b| {
        let (a_lo, a_hi) = a.endpoints();
        let (b_lo, b_hi) = b.endpoints();
        a_lo.total_cmp(&b_lo).then_with(|| a_hi.total_cmp(&b_hi))
    });
    normalized
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ChangeStatus {
    Unchanged,
    Indeterminate,
    Changed,
}

impl ChangeStatus {
    fn from_changed(changed: bool) -> Self {
        if changed { Self::Changed } else { Self::Unchanged }
    }

    fn any(statuses: impl IntoIterator<Item = Self>) -> Self {
        let mut status = Self::Unchanged;
        for next in statuses {
            if next == Self::Changed {
                return Self::Changed;
            }
            status = status.max(next);
        }
        status
    }
}

// Failed arithmetic is not evidence that a crossing is outside the domain.
fn breakpoint_quotient(numerator: f64, denominator: f64) -> Result<f64, ()> {
    let quotient = numerator / denominator;
    if !numerator.is_finite() || !denominator.is_finite() || !quotient.is_finite() || (numerator != 0.0 && quotient == 0.0) {
        Err(())
    } else {
        Ok(quotient)
    }
}

fn fold_world_muls(mul: f64, world_muls: &[f64]) -> f64 {
    world_muls.iter().fold(mul, |acc, &value| acc * value)
}

fn set_crossing(bound: f64, pct: f64, mul: f64, add: f64) -> Option<Result<f64, ()>> {
    if !pct.is_finite() || !mul.is_finite() || !add.is_finite() {
        return Some(Err(()));
    }
    if pct == 0.0 || mul == 0.0 {
        return None;
    }
    let slope = pct * mul;
    let unshifted = if slope.is_finite() && slope != 0.0 {
        breakpoint_quotient(bound, slope)
    } else {
        breakpoint_quotient(bound, pct).and_then(|value| breakpoint_quotient(value, mul))
    };
    Some(unshifted.and_then(|value| {
        let root = value - add;
        if root.is_finite() { Ok(root) } else { Err(()) }
    }))
}

const MAX_FLOAT_ENUM: u64 = 4096;

fn small_nonneg_float_range(lo: f64, hi: f64) -> Option<impl ExactSizeIterator<Item = f64>> {
    if !lo.is_finite() || !hi.is_finite() || lo < 0.0 || lo > hi {
        return None;
    }
    let lo_bits = if lo == 0.0 { 0 } else { lo.to_bits() };
    let hi_bits = if hi == 0.0 { 0 } else { hi.to_bits() };
    let span = hi_bits - lo_bits;
    (span <= MAX_FLOAT_ENUM).then(|| (0..=span as u16).map(move |offset| f64::from_bits(lo_bits + u64::from(offset))))
}

fn affine_clamped_differs(
    piece: DrawPiece,
    crossings: impl Iterator<Item = Result<f64, ()>>,
    mut overflowed: bool,
    bounds: NumericBounds,
    project_interior: Option<&dyn Fn(f64) -> Option<f64>>,
    eval_at: impl Fn(f64) -> (f32, f32),
) -> ChangeStatus {
    let (lo, hi) = piece.endpoints();
    let differs_at = |x| {
        let (before, after) = eval_at(x);
        before != after
    };
    if project_interior.is_none()
        && matches!(piece, DrawPiece::Continuous(..))
        && let Some(mut values) = small_nonneg_float_range(lo, hi)
    {
        return ChangeStatus::from_changed(values.any(differs_at));
    }

    let (before_lo, after_lo) = eval_at(lo);
    if before_lo != after_lo {
        return ChangeStatus::Changed;
    }
    if lo == hi {
        return ChangeStatus::Unchanged;
    }
    let (before_hi, after_hi) = eval_at(hi);
    if before_hi != after_hi {
        return ChangeStatus::Changed;
    }

    // Equal endpoint results at a common clamp boundary can prove saturation.
    // Inside the clamp, real-affine equality does not rule out IEEE-754 rounding differences.
    if matches!(piece, DrawPiece::Continuous(..)) {
        let same_boundary_clamped = before_lo == before_hi && [bounds.min, bounds.max].into_iter().flatten().any(|bound| before_lo == bound as f32);
        overflowed |= !same_boundary_clamped;
    }

    // In real arithmetic both expressions are affine between clamp crossings.
    for crossing in crossings {
        match crossing {
            Ok(x) if lo < x && x < hi => {
                let differs = match piece {
                    DrawPiece::IntegerRange(..) => differs_at(x.floor().clamp(lo, hi)) || differs_at(x.ceil().clamp(lo, hi)),
                    _ => differs_at(x),
                };
                if differs {
                    if let Some(project) = project_interior {
                        // A crossing inside an envelope is only a hint. Verify it
                        // against an actual left-to-right product before claiming a change.
                        if project(x).is_some_and(differs_at) {
                            return ChangeStatus::Changed;
                        }
                        overflowed = true;
                    } else {
                        return ChangeStatus::Changed;
                    }
                }
            }
            Err(()) => overflowed = true,
            Ok(_) => {}
        }
    }
    if overflowed {
        ChangeStatus::Indeterminate
    } else {
        ChangeStatus::Unchanged
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "both modifier forms and the runtime point evaluator are passed explicitly"
)]
fn pair_changes_over_base(
    b: DrawPiece,
    m: DrawPiece,
    base_add: f64,
    before_pct: f64,
    w_set: Option<f64>,
    after_add: f64,
    after_pct: f64,
    world_muls: &[f64],
    bounds: NumericBounds,
    mul_box: Option<&[&[DrawPiece]]>,
    eval_pair: &impl Fn(f64, f64) -> (f32, f32),
) -> ChangeStatus {
    let clamp_bounds = || [bounds.min, bounds.max].into_iter().flatten();
    let differs_for_fixed_mul = |mul| {
        let after_mul = fold_world_muls(mul, world_muls);
        let crossings = clamp_bounds().flat_map(|bound| {
            [
                set_crossing(bound, before_pct, mul, base_add),
                w_set.is_none().then(|| set_crossing(bound, after_pct, after_mul, after_add)).flatten(),
            ]
            .into_iter()
            .flatten()
        });
        let (lo_b, hi_b) = b.endpoints();
        let overflowed = !after_mul.is_finite()
            || [lo_b, hi_b]
                .into_iter()
                .any(|set| !((set + base_add) * before_pct).is_finite() || !((w_set.unwrap_or(set) + after_add) * after_pct).is_finite());
        affine_clamped_differs(b, crossings, overflowed, bounds, None, |set| eval_pair(set, mul))
    };
    let differs_for_fixed_set = |set| {
        let c_before = (set + base_add) * before_pct;
        let c_after = (w_set.unwrap_or(set) + after_add) * after_pct;
        let after_has_zero = world_muls.contains(&0.0);
        let crossings = clamp_bounds().flat_map(|bound| {
            let before = (c_before.is_finite() && c_before != 0.0).then(|| breakpoint_quotient(bound, c_before));
            let after = (c_after.is_finite() && c_after != 0.0 && !after_has_zero).then(|| {
                // Invert each world multiplication without forming an overflowing combined slope.
                world_muls
                    .iter()
                    .rev()
                    .try_fold(breakpoint_quotient(bound, c_after)?, |value, &wm| breakpoint_quotient(value, wm))
            });
            [before, after].into_iter().flatten()
        });
        let (lo_m, hi_m) = m.endpoints();
        let mut overflowed = !c_before.is_finite() || !c_after.is_finite() || !fold_world_muls(hi_m, world_muls).is_finite();
        if matches!(m, DrawPiece::Continuous(..)) && lo_m < hi_m && (mul_box.is_some() || small_nonneg_float_range(lo_m, hi_m).is_none()) {
            // A subnormal intermediate multiplier can round away from zero, even if
            // both endpoint speeds round to the same lower clamp boundary.
            let mut sub_hi = f64::MIN_POSITIVE;
            let mut prefix = 1.0;
            for &wm in world_muls {
                if wm == 0.0 {
                    break;
                }
                prefix *= wm;
                if !prefix.is_finite() || prefix == 0.0 {
                    overflowed = true;
                    break;
                }
                sub_hi = sub_hi.max(f64::MIN_POSITIVE / prefix);
            }
            if lo_m < sub_hi && (c_before != 0.0 || c_after != 0.0) {
                let sub_cap = sub_hi.min(hi_m);
                let saturated_below_min =
                    |c: f64, max_mul: f64, min: f64| c.is_finite() && ((c <= 0.0 && min >= 0.0) || (c > 0.0 && c * max_mul < min));
                let after_sub_cap = fold_world_muls(sub_cap, world_muls);
                let below_min = bounds
                    .min
                    .is_some_and(|min| saturated_below_min(c_before, sub_cap, min) && saturated_below_min(c_after, after_sub_cap, min));
                overflowed |= !below_min;
            }
        }
        let project = |x| project_mul(mul_box?, x);
        let project_interior = mul_box.map(|_| &project as &dyn Fn(f64) -> Option<f64>);
        affine_clamped_differs(m, crossings, overflowed, bounds, project_interior, |mul| eval_pair(set, mul))
    };

    match (b, m) {
        (_, DrawPiece::Point(mul)) => return differs_for_fixed_mul(mul),
        (DrawPiece::Point(set), _) => return differs_for_fixed_set(set),
        (_, DrawPiece::IntegerRange(lo, hi)) if hi.saturating_sub(lo) <= 1024 => {
            return ChangeStatus::any((lo..=hi).map(|mul| differs_for_fixed_mul(mul as f64)));
        }
        (DrawPiece::IntegerRange(lo, hi), _) if hi.saturating_sub(lo) <= 1024 => {
            return ChangeStatus::any((lo..=hi).map(|set| differs_for_fixed_set(set as f64)));
        }
        _ => {}
    }

    // The order of slopes and their clamp crossings can only switch at these set values.
    let (lo_b, hi_b) = b.endpoints();
    let (lo_m, hi_m) = m.endpoints();
    let mut critical = vec![lo_b, hi_b];
    let mut overflowed = false;
    let mut add_root = |root: Result<f64, ()>| match root {
        Ok(root) if root.is_finite() => {
            if (lo_b..=hi_b).contains(&root) {
                critical.push(root);
            }
        }
        _ => overflowed = true,
    };

    // Roots for signs and equality of the two coefficients of the base multiplier.
    // If equality cannot be isolated, the clamp crossings can still yield a witness.
    let k1 = before_pct;
    let d1 = base_add * k1;
    let after_offset = w_set.unwrap_or(0.0) + after_add;
    let k2 = w_set.map_or_else(|| fold_world_muls(after_pct, world_muls), |_| 0.0);
    let d2 = fold_world_muls(after_offset * after_pct, world_muls);
    // Losing a nonzero coefficient to underflow also makes the equality root unreliable.
    if after_pct != 0.0 && !world_muls.contains(&0.0) && ((w_set.is_none() && k2 == 0.0) || (after_offset != 0.0 && d2 == 0.0)) {
        add_root(Err(()));
    }
    if k1 != 0.0 {
        add_root(Ok(-base_add));
    }
    if w_set.is_none() && k2 != 0.0 {
        add_root(Ok(-after_add));
    }
    let crossing_slope = k1 - k2;
    let crossing_offset = d2 - d1;
    if crossing_slope != 0.0 || !crossing_offset.is_finite() {
        add_root(breakpoint_quotient(crossing_offset, crossing_slope));
    }
    for end in [lo_m, hi_m] {
        let after_mul = fold_world_muls(end, world_muls);
        for bound in clamp_bounds() {
            if let Some(root) = set_crossing(bound, before_pct, end, base_add) {
                add_root(root);
            }
            if w_set.is_none()
                && let Some(root) = set_crossing(bound, after_pct, after_mul, after_add)
            {
                add_root(root);
            }
        }
    }
    critical.sort_unstable_by(f64::total_cmp);
    critical.dedup();

    let status = if let DrawPiece::IntegerRange(lo, hi) = b {
        let mut candidates: Vec<_> = critical
            .into_iter()
            .flat_map(|root| [root.floor() as i64, root.ceil() as i64])
            .map(|set| set.clamp(lo, hi))
            .collect();
        candidates.sort_unstable();
        candidates.dedup();
        ChangeStatus::any(
            candidates
                .iter()
                .copied()
                .chain(candidates.windows(2).map(|pair| pair[0].midpoint(pair[1])))
                .map(|set| differs_for_fixed_set(set as f64)),
        )
    } else {
        ChangeStatus::any(
            critical
                .iter()
                .copied()
                .chain(critical.windows(2).map(|pair| pair[0].midpoint(pair[1])))
                .map(differs_for_fixed_set),
        )
    };
    if overflowed { status.max(ChangeStatus::Indeterminate) } else { status }
}

fn mul_endpoints(layer: &[DrawPiece]) -> (f64, f64) {
    layer
        .iter()
        .map(|piece| piece.endpoints())
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), (min, max)| (lo.min(min), hi.max(max)))
}

fn mul_envelope(lo: f64, hi: f64) -> DrawPiece {
    if lo == hi { DrawPiece::Point(lo) } else { DrawPiece::Continuous(lo, hi) }
}

fn fold_box_envelope(slices: &[&[DrawPiece]]) -> DrawPiece {
    // Bounds must use runtime multiplication order, including subnormal rounding.
    let (mut lo, mut hi) = (1.0, 1.0);
    for slice in slices {
        let (slice_lo, slice_hi) = mul_endpoints(slice);
        lo *= slice_lo;
        hi *= slice_hi;
    }
    mul_envelope(lo, hi)
}

fn project_mul(slices: &[&[DrawPiece]], crossing: f64) -> Option<f64> {
    if slices.iter().any(|slice| slice.len() != 1) {
        return None;
    }

    // Choose one source interval to solve for; keep other factors at legal values.
    let (axis, lo, hi) = slices
        .iter()
        .enumerate()
        .filter_map(|(i, slice)| match slice[0] {
            DrawPiece::Continuous(lo, hi) => Some((i, lo, hi)),
            _ => None,
        })
        .max_by(|a, b| (a.2 - a.1).total_cmp(&(b.2 - b.1)))?;
    let representative = |slice: &[DrawPiece]| match slice[0] {
        DrawPiece::Point(value) => value,
        DrawPiece::Continuous(lo, hi) => lo.midpoint(hi),
        DrawPiece::IntegerRange(lo, hi) => lo.midpoint(hi) as f64,
    };
    let fold = |start, factors: &[&[DrawPiece]]| factors.iter().fold(start, |acc, slice| acc * representative(slice));
    let left = fold(1.0, &slices[..axis]);
    let right = fold(1.0, &slices[axis + 1..]);
    if left == 0.0 || right == 0.0 || !left.is_finite() || !right.is_finite() {
        return None;
    }
    let factor = (crossing / right / left).clamp(lo, hi);
    Some(fold(left * factor, &slices[axis + 1..]))
}

fn largest_mul_gap(slices: &[&[DrawPiece]]) -> (usize, usize) {
    let mut best_gap = 1.0;
    let mut best_split = None;
    for (layer, slice) in slices.iter().enumerate() {
        let mut running_max_hi = 0.0_f64;
        for (index, adjacent) in slice.windows(2).enumerate() {
            running_max_hi = running_max_hi.max(adjacent[0].endpoints().1);
            let next_lo = adjacent[1].endpoints().0;
            if next_lo > running_max_hi && running_max_hi > 0.0 {
                let gap = next_lo / running_max_hi;
                if gap > best_gap {
                    best_gap = gap;
                    best_split = Some((layer, index + 1));
                }
            }
        }
    }
    best_split.unwrap_or_else(|| {
        let (layer, slice) = slices
            .iter()
            .enumerate()
            .max_by_key(|(_, slice)| slice.len())
            .expect("a non-singleton box has a slice to split");
        (layer, slice.len() / 2)
    })
}

fn search_mul_boxes(
    initial_slices: Vec<&[DrawPiece]>,
    mut budget: usize,
    check_mul: &impl Fn(DrawPiece, Option<&[&[DrawPiece]]>) -> ChangeStatus,
) -> ChangeStatus {
    let mut queue = VecDeque::from([initial_slices]);
    let mut status = ChangeStatus::Unchanged;
    while let Some(slices) = queue.pop_front() {
        let singleton = slices.iter().all(|slice| slice.len() == 1);
        let env_status = if singleton && slices.len() == 1 {
            check_mul(slices[0][0], None)
        } else {
            check_mul(fold_box_envelope(&slices), Some(&slices))
        };
        if env_status == ChangeStatus::Unchanged {
            continue;
        }
        if singleton {
            status = status.max(env_status);
            if status == ChangeStatus::Changed {
                return status;
            }
            continue;
        }

        // Walk corners from all minima to all maxima, preserving runtime order
        // for every reachable product.
        let endpoints: Vec<_> = slices.iter().map(|slice| mul_endpoints(slice)).collect();
        let mut max_prefix = 1.0;
        for r in 0..=endpoints.len() {
            let product = endpoints[r..].iter().fold(max_prefix, |product, &(min, _)| product * min);
            status = status.max(check_mul(DrawPiece::Point(product), None));
            if status == ChangeStatus::Changed {
                return status;
            }
            if let Some(&(_, max)) = endpoints.get(r) {
                max_prefix *= max;
            }
        }

        if budget == 0 {
            return ChangeStatus::Indeterminate;
        }
        budget -= 1;
        let (layer, split) = largest_mul_gap(&slices);
        let (lo, hi) = slices[layer].split_at(split);
        let mut left = slices.clone();
        let mut right = slices;
        left[layer] = lo;
        right[layer] = hi;
        queue.push_back(left);
        queue.push_back(right);
    }
    status
}

fn reachable_mul_changes(mut layers: Vec<Vec<DrawPiece>>, check_mul: impl Fn(DrawPiece, Option<&[&[DrawPiece]]>) -> ChangeStatus) -> ChangeStatus {
    let mut has_zero = false;
    for layer in &mut layers {
        layer.retain_mut(|piece| match piece {
            DrawPiece::Point(0.0) => {
                has_zero = true;
                false
            }
            DrawPiece::IntegerRange(lo @ 0, hi) if *hi >= 1 => {
                has_zero = true;
                *lo = 1;
                true
            }
            _ => true,
        });
        if layer.is_empty() {
            return check_mul(DrawPiece::Point(0.0), None);
        }
    }
    let zero_status = if has_zero {
        check_mul(DrawPiece::Point(0.0), None)
    } else {
        ChangeStatus::Unchanged
    };
    if zero_status == ChangeStatus::Changed {
        return zero_status;
    }
    if layers.is_empty() {
        return check_mul(DrawPiece::Point(1.0), None);
    }

    let all_slices: Vec<_> = layers.iter().map(Vec::as_slice).collect();
    if check_mul(fold_box_envelope(&all_slices), Some(&all_slices)) == ChangeStatus::Unchanged {
        return zero_status;
    }

    let mut exact = vec![DrawPiece::Point(1.0)];
    let mut split_idx = 0;
    'prefix: for layer in &layers {
        // Only compact exact discrete products. Keep continuous source slices
        // separate so we can project envelope crossings back onto real draws.
        if layer.iter().any(|piece| !matches!(piece, DrawPiece::Point(_))) {
            break;
        }
        let mut products = Vec::new();
        for &left in &exact {
            for &right in layer {
                products.push(DrawPiece::Point(left.endpoints().0 * right.endpoints().0));
                if products.len() > MAX_MUL_PIECES * 4 {
                    break 'prefix;
                }
            }
        }
        let normalized = normalize_mul_pieces(products);
        if normalized.len() > MAX_MUL_PIECES {
            break;
        }
        exact = normalized;
        split_idx += 1;
    }

    let tail = &all_slices[split_idx..];
    if tail.is_empty() {
        return zero_status.max(ChangeStatus::any(exact.into_iter().map(|point| check_mul(point, None))));
    }

    let mut initial_slices = Vec::with_capacity(tail.len() + usize::from(split_idx > 0));
    if split_idx > 0 {
        initial_slices.push(exact.as_slice());
    }
    initial_slices.extend_from_slice(tail);
    zero_status.max(search_mul_boxes(initial_slices, MAX_MUL_SEARCH_NODES, &check_mul))
}

fn modifier_changes_over_base(
    base: &OverlayStack<'_>,
    sampled: &CapabilityPack,
    field: fn(&ModifiersLayer) -> Option<&NumericMod<f64>>,
    bounds: NumericBounds,
) -> ChangeStatus {
    let sampled = sampled.modifier_layers.iter().filter_map(field);
    if sampled.clone().next().is_none() {
        return ChangeStatus::Unchanged;
    }

    let mut base_set = None;
    let (mut base_add, mut base_add_pct) = (0.0, 0.0);
    let mut base_mul_layers = Vec::new();
    for modifier in base.modifier_layers().filter_map(field) {
        base_set = modifier.set.as_ref().or(base_set);
        base_add += modifier.add.unwrap_or(0.0);
        base_add_pct += modifier.add_pct.unwrap_or(0.0);
        if let Some(mul) = &modifier.mul {
            let layer = normalize_mul_pieces(mul.pieces());
            if layer != [DrawPiece::Point(1.0)] {
                base_mul_layers.push(layer);
            }
        }
    }

    let mut w_set = None;
    let (mut after_add, mut after_add_pct) = (base_add, base_add_pct);
    let mut world_muls = Vec::new();
    for (set, add, add_pct, mul) in sampled.map(fixed_ops) {
        w_set = set.or(w_set);
        if let Some(add) = add {
            after_add += add;
        }
        if let Some(add_pct) = add_pct {
            after_add_pct += add_pct;
        }
        world_muls.extend(mul);
    }

    let is_bitwise_noop = w_set.is_none() && after_add == base_add && after_add_pct == base_add_pct && world_muls.iter().all(|&wm| wm == 1.0);
    if is_bitwise_noop {
        return ChangeStatus::Unchanged;
    }

    let base_sets = base_set.map_or_else(|| vec![DrawPiece::Point(bounds.default_base)], DrawValue::<f64>::pieces);
    let (before_pct, after_pct) = (1.0 + base_add_pct, 1.0 + after_add_pct);
    // Affine coefficients locate candidates; evaluate each one with the runtime's
    // parenthesization and multiplication order, not its rearranged affine form.
    let eval_pair = |set, mul| {
        let before = bounds.clamp((set + base_add) * before_pct * mul) as f32;
        let after_mul = fold_world_muls(mul, &world_muls);
        let after = bounds.clamp((w_set.unwrap_or(set) + after_add) * after_pct * after_mul) as f32;
        (before, after)
    };
    let check_mul = |mul, mul_box: Option<&[&[DrawPiece]]>| {
        ChangeStatus::any(base_sets.iter().copied().map(|set| {
            pair_changes_over_base(
                set,
                mul,
                base_add,
                before_pct,
                w_set,
                after_add,
                after_pct,
                &world_muls,
                bounds,
                mul_box,
                &eval_pair,
            )
        }))
    };
    reachable_mul_changes(base_mul_layers, check_mul)
}

/// Whether an admitted entry is known to change its key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldMutatorOccupancy {
    Unchanged,
    Occupied,
    Indeterminate,
}

/// Whether to select the sampled entry and whether its key should suppress a solo draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldMutatorAdmission {
    Reject,
    Admit { occupancy: WorldMutatorOccupancy },
}

impl WorldMutatorAdmission {
    pub fn admit_for_mode(mode: &Mode, entry: &SampledWorldMutator) -> Self {
        Self::Admit {
            occupancy: match entry.key_occupancy_for_mode(mode) {
                KeyOccupancy::Occupied(_) => WorldMutatorOccupancy::Occupied,
                KeyOccupancy::Indeterminate(_) => WorldMutatorOccupancy::Indeterminate,
                KeyOccupancy::Unchanged => WorldMutatorOccupancy::Unchanged,
            },
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorldMutatorOutcome {
    pub selected: Vec<SampledWorldMutator>,
    /// Keys proven to cause a non-no-op change for at least one reachable draw.
    pub occupied_keys: BTreeSet<MutatorKey>,
    /// Keys whose bounded analysis could neither witness a change nor prove a no-op.
    pub indeterminate_keys: BTreeSet<MutatorKey>,
}

/// Draw one joint world/player pool. The caller admits compatible sampled entries;
/// rejected entries do not spend quota or reserve a key. Every admitted key
/// prevents a duplicate world pick, but only occupied keys suppress solo draws.
pub fn draw_world_mutators(
    settings: &WorldMutatorsSettings,
    config: &Config,
    mut admit: impl FnMut(&SampledWorldMutator) -> WorldMutatorAdmission,
    rng: &mut impl Rng,
) -> WorldMutatorOutcome {
    let mut outcome = WorldMutatorOutcome::default();
    if !roll_chance(settings.chance, rng) {
        return outcome;
    }
    let mut drawn_world_keys = BTreeSet::new();
    let mut candidates = world_candidates(settings, config);
    while outcome.selected.len() < settings.count as usize {
        let Some(index) = weighted_index(&candidates, |candidate| candidate.weight(), rng) else {
            break;
        };
        let candidate = candidates.swap_remove(index);
        let key = candidate.mutator_key();
        if key.is_some_and(|key| drawn_world_keys.contains(&key)) {
            continue;
        }
        let entry = match candidate {
            WorldCandidate::World(preset) => {
                let mut sample = |draw: &Option<DrawValue<f32>>| draw.as_ref().map(|draw| draw.sample(rng));
                SampledWorldMutator::World(SampledWorldPreset {
                    id: preset.id.clone(),
                    mutator_key: preset.mutator_key,
                    friction: sample(&preset.friction),
                    ground_acceleration: sample(&preset.ground_acceleration),
                    time_scale: sample(&preset.time_scale),
                    bounce: sample(&preset.bounce),
                })
            }
            WorldCandidate::Player(preset) => {
                let mut entry = PoolCandidate::Preset(preset).resolve();
                entry.pack.freeze_draws(rng);
                if let OptionalOverride::Value(mut settings) = entry.pack.mechanisms.big_head {
                    entry.pack.mechanisms.big_head = if roll_chance(settings.chance, rng) {
                        settings.chance = 1.0;
                        OptionalOverride::Value(settings)
                    } else {
                        OptionalOverride::Unset
                    };
                }
                SampledWorldMutator::Player(entry)
            }
        };
        if let WorldMutatorAdmission::Admit { occupancy } = admit(&entry) {
            drawn_world_keys.extend(key);
            match occupancy {
                WorldMutatorOccupancy::Occupied => outcome.occupied_keys.extend(key),
                WorldMutatorOccupancy::Indeterminate => outcome.indeterminate_keys.extend(key),
                WorldMutatorOccupancy::Unchanged => {}
            }
            outcome.selected.push(entry);
        }
    }
    outcome
}

/// A player admitted by the caller to the channel's selection population.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GrantRecipient {
    pub player: i32,
    pub team: RuleTeam,
}

pub struct GrantContext<'a> {
    pub recipients: &'a [GrantRecipient],
    /// Set only when an incumbent handoff should draw.
    pub leader: Option<GrantRecipient>,
    pub occupied_world_keys: &'a BTreeSet<MutatorKey>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClutchPlayer {
    pub recipient: GrantRecipient,
    pub health: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClutchRoundPeaks {
    pub peak_alive_t: u32,
    pub peak_alive_ct: u32,
}

impl ClutchRoundPeaks {
    pub fn observe(&mut self, players: &[ClutchPlayer]) {
        let t = players
            .iter()
            .filter(|p| p.recipient.team == RuleTeam::Terrorists && p.health > 0)
            .count() as u32;
        let ct = players
            .iter()
            .filter(|p| p.recipient.team == RuleTeam::CounterTerrorists && p.health > 0)
            .count() as u32;
        self.peak_alive_t = self.peak_alive_t.max(t);
        self.peak_alive_ct = self.peak_alive_ct.max(ct);
    }

    pub const fn peak(self, team: RuleTeam) -> u32 {
        match team {
            RuleTeam::Terrorists => self.peak_alive_t,
            RuleTeam::CounterTerrorists => self.peak_alive_ct,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum GrantAssignment {
    Auto(ResolvedPoolEntry),
    ChoiceOffer {
        offers: Vec<ResolvedPoolEntry>,
        timeout_seconds: f32,
        allow_skip_random: bool,
        passive: Option<bool>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlannedGrant {
    pub recipient: GrantRecipient,
    pub assignment: GrantAssignment,
    pub team_aura: Option<ResolvedPoolEntry>,
    pub aura_include_self: bool,
}

/// A tied highest-HP incumbent is resolved by the smallest player slot before calling this helper.
pub(super) fn periodic_leader_handoff(previous: Option<GrantRecipient>, current: Option<GrantRecipient>) -> Option<GrantRecipient> {
    current.filter(|leader| previous.is_none_or(|previous| previous.player != leader.player))
}

/// Draw the boss evolution pool only when the incumbent changes.
pub fn draw_boss_handoff(
    settings: &BossEvolutionSettingsV2,
    config: &Config,
    previous: Option<GrantRecipient>,
    current: Option<GrantRecipient>,
    can_apply: impl Fn(GrantRecipient, &ResolvedPoolEntry) -> bool,
    rng: &mut impl Rng,
) -> Option<PlannedGrant> {
    let recipient = periodic_leader_handoff(previous, current)?;
    let pool = expand_pool(&settings.boss_pool, &config.presets, &[], &[]);
    let eligible: Vec<_> = pool.iter().filter(|entry| can_apply(recipient, entry)).collect();
    let picked = weighted_index(&eligible, |entry| entry.weight, rng)?;
    Some(PlannedGrant {
        recipient,
        assignment: GrantAssignment::Auto(eligible[picked].sample_fixed(rng)),
        team_aura: None,
        aura_include_self: false,
    })
}

pub(super) fn grant_is_active(channel: &GrantChannel) -> bool {
    !matches!(channel.select, GrantSelect::RandomPlayers { chance, .. } | GrantSelect::PerDrawnEntry { chance, .. } if chance == 0.0)
        && !matches!(channel.delivery, GrantDelivery::Auto { chance } if chance == 0.0)
}

/// Plan grants for a selection event. Auras are sampled once per successful assignment and
/// remain team-scoped; the adapter activates them with the recipient's grant.
pub fn plan_grant_channel(
    channel: &GrantChannel,
    config: &Config,
    context: GrantContext<'_>,
    can_apply: impl Fn(GrantRecipient, &ResolvedPoolEntry) -> bool,
    rng: &mut impl Rng,
) -> Vec<PlannedGrant> {
    if !grant_is_active(channel) {
        return Vec::new();
    }
    let mut pool = expand_pool(
        &channel.payload.self_pool,
        &config.presets,
        &channel.exclude_presets,
        &channel.exclude_tags,
    );
    let aura_pool = expand_pool(
        &channel.payload.team_aura_pool,
        &config.presets,
        &channel.exclude_presets,
        &channel.exclude_tags,
    );
    if channel.layer == GrantLayer::SoloMutator || matches!(channel.select, GrantSelect::PerDrawnEntry { .. }) {
        pool.retain(|entry| entry.mutator_key.is_none_or(|key| !context.occupied_world_keys.contains(&key)));
    }
    let finish = |recipient, assignment, rng: &mut _| {
        let team_aura = weighted_index(&aura_pool, |entry| entry.weight, rng).map(|idx| aura_pool[idx].sample_fixed(rng));
        PlannedGrant {
            recipient,
            assignment,
            team_aura,
            aura_include_self: channel.payload.aura_include_self,
        }
    };

    if let GrantSelect::PerDrawnEntry { count, chance } = channel.select {
        let GrantDelivery::Auto { chance: delivery_chance } = channel.delivery else {
            return Vec::new();
        };
        if !roll_chance(chance, rng) {
            return Vec::new();
        }
        let mut candidates: Vec<_> = pool
            .iter()
            .filter_map(|entry| {
                let eligible: Vec<_> = context.recipients.iter().copied().filter(|&player| can_apply(player, entry)).collect();
                (!eligible.is_empty()).then_some((entry, eligible))
            })
            .collect();
        let mut pairs = Vec::new();
        for _ in 0..count {
            let Some(index) = weighted_index(&candidates, |(entry, _)| entry.weight, rng) else {
                break;
            };
            let (entry, eligible) = candidates.swap_remove(index);
            if let Some(&recipient) = eligible.choose(rng) {
                pairs.push((recipient, entry));
            }
        }
        return pairs
            .into_iter()
            .filter_map(|(recipient, entry)| {
                if !roll_chance(delivery_chance, rng) {
                    return None;
                }
                let assignment = GrantAssignment::Auto(entry.sample_fixed(rng));
                Some(finish(recipient, assignment, rng))
            })
            .collect();
    }

    let mut eligible: Vec<_> = context
        .recipients
        .iter()
        .copied()
        .filter_map(|recipient| {
            let candidates: Vec<_> = pool.iter().filter(|entry| can_apply(recipient, entry)).collect();
            (!candidates.is_empty()).then_some((recipient, candidates))
        })
        .collect();
    let selected = match channel.select {
        GrantSelect::AllPlayers {} => eligible,
        GrantSelect::PerTeam { count } => {
            eligible.shuffle(rng);
            let mut counts = [0, 0];
            eligible
                .into_iter()
                .filter(|(player, _)| {
                    let team = usize::from(player.team == RuleTeam::CounterTerrorists);
                    if counts[team] == count {
                        return false;
                    }
                    counts[team] += 1;
                    true
                })
                .collect()
        }
        GrantSelect::RandomPlayers { count, chance } if roll_chance(chance, rng) => {
            eligible.shuffle(rng);
            eligible.truncate(count as usize);
            eligible
        }
        GrantSelect::PeriodicLeader {} => eligible.into_iter().filter(|(player, _)| Some(*player) == context.leader).collect(),
        // Clutch selection is reserved by the v2 schema for a later milestone.
        GrantSelect::ClutchUnderdog { .. } | GrantSelect::RandomPlayers { .. } => Vec::new(),
        GrantSelect::PerDrawnEntry { .. } => unreachable!(),
    };
    selected
        .into_iter()
        .filter_map(|(recipient, candidates)| build_planned_assignment(channel, recipient, candidates, &aura_pool, rng))
        .collect()
}

fn build_planned_assignment(
    channel: &GrantChannel,
    recipient: GrantRecipient,
    candidates: Vec<&ResolvedPoolEntry>,
    aura_pool: &[ResolvedPoolEntry],
    rng: &mut impl Rng,
) -> Option<PlannedGrant> {
    let assignment = match channel.delivery {
        GrantDelivery::Auto { chance } => {
            let picked = weighted_index(&candidates, |entry| entry.weight, rng)?;
            if !roll_chance(chance, rng) {
                return None;
            }
            GrantAssignment::Auto(candidates[picked].sample_fixed(rng))
        }
        GrantDelivery::ChoiceCard {
            offer_count,
            timeout_seconds,
            allow_skip_random,
            passive,
        } => {
            let mut offers: Vec<_> = draw_entries(candidates, usize::from(offer_count), rng)
                .into_iter()
                .map(|entry| entry.sample_fixed(rng))
                .collect();
            if offers.len() <= 1 {
                GrantAssignment::Auto(offers.pop()?)
            } else {
                GrantAssignment::ChoiceOffer {
                    offers,
                    timeout_seconds,
                    allow_skip_random,
                    passive,
                }
            }
        }
    };
    let team_aura = weighted_index(aura_pool, |entry| entry.weight, rng).map(|idx| aura_pool[idx].sample_fixed(rng));
    Some(PlannedGrant {
        recipient,
        assignment,
        team_aura,
        aura_include_self: channel.payload.aura_include_self,
    })
}

/// Plan one `clutch_underdog` grant channel during an active round when a team meets all disparity thresholds.
pub fn plan_clutch_grant_channel(
    channel: &GrantChannel,
    config: &Config,
    players: &[ClutchPlayer],
    peaks: ClutchRoundPeaks,
    occupied_world_keys: &BTreeSet<MutatorKey>,
    can_apply: impl Fn(GrantRecipient, &ResolvedPoolEntry) -> bool,
    rng: &mut impl Rng,
) -> Vec<PlannedGrant> {
    if !grant_is_active(channel) {
        return Vec::new();
    }
    let GrantSelect::ClutchUnderdog {
        max_alive,
        min_enemy_alive,
        min_enemy_ratio,
        min_enemy_hp_ratio,
        require_casualty,
        team_filter,
    } = channel.select
    else {
        return Vec::new();
    };
    let team_stats = |team: RuleTeam| {
        players
            .iter()
            .filter(|player| player.recipient.team == team && player.health > 0)
            .fold((0_u32, 0_i64), |(count, hp), player| {
                (count + 1, hp.saturating_add(i64::from(player.health)))
            })
    };
    let t_stats = team_stats(RuleTeam::Terrorists);
    let ct_stats = team_stats(RuleTeam::CounterTerrorists);
    let qualifies = |team: RuleTeam| {
        if team_filter.is_some_and(|allowed| allowed != team) {
            return false;
        }
        let ((ally_alive, ally_hp), (enemy_alive, enemy_hp)) = match team {
            RuleTeam::Terrorists => (t_stats, ct_stats),
            RuleTeam::CounterTerrorists => (ct_stats, t_stats),
        };
        if ally_alive == 0 || ally_alive > max_alive || enemy_alive < min_enemy_alive || enemy_alive <= ally_alive {
            return false;
        }
        if require_casualty && peaks.peak(team) <= max_alive {
            return false;
        }
        if min_enemy_ratio.is_some_and(|ratio| (enemy_alive as f32) / (ally_alive as f32) < ratio) {
            return false;
        }
        if min_enemy_hp_ratio.is_some_and(|ratio| ally_hp <= 0 || (enemy_hp as f32) / (ally_hp as f32) < ratio) {
            return false;
        }
        true
    };
    let qualifying = [RuleTeam::Terrorists, RuleTeam::CounterTerrorists]
        .into_iter()
        .filter(|&team| qualifies(team))
        .collect::<Vec<_>>();
    if qualifying.is_empty() {
        return Vec::new();
    }
    let mut pool = expand_pool(
        &channel.payload.self_pool,
        &config.presets,
        &channel.exclude_presets,
        &channel.exclude_tags,
    );
    let aura_pool = expand_pool(
        &channel.payload.team_aura_pool,
        &config.presets,
        &channel.exclude_presets,
        &channel.exclude_tags,
    );
    if channel.layer == GrantLayer::SoloMutator {
        pool.retain(|entry| entry.mutator_key.is_none_or(|key| !occupied_world_keys.contains(&key)));
    }
    players
        .iter()
        .filter(|player| player.health > 0 && qualifying.contains(&player.recipient.team))
        .filter_map(|player| {
            let candidates: Vec<_> = pool.iter().filter(|entry| can_apply(player.recipient, entry)).collect();
            (!candidates.is_empty()).then_some((player.recipient, candidates))
        })
        .filter_map(|(recipient, candidates)| build_planned_assignment(channel, recipient, candidates, &aura_pool, rng))
        .collect()
}

/// Shared draws for one round, keyed by group and the full canonical weapon plan.
#[derive(Default)]
pub struct SharedWeaponDraws {
    draws: BTreeMap<(String, CanonicalWeaponsPlan), Vec<String>>,
}

impl SharedWeaponDraws {
    /// Non-shared plans are drawn on demand; the caller owns any per-player or per-life cache.
    pub fn sample(&mut self, plan: &WeaponsPlan, rng: &mut impl Rng) -> Vec<String> {
        match plan.shared_cache_key() {
            Some(key) => self.draws.entry(key).or_insert_with(|| sample_weapons_plan(plan, rng)).clone(),
            None => sample_weapons_plan(plan, rng),
        }
    }

    pub fn clear(&mut self) {
        self.draws.clear();
    }
}

pub fn sample_weapons_plan(plan: &WeaponsPlan, rng: &mut impl Rng) -> Vec<String> {
    plan.sample(rng)
}
