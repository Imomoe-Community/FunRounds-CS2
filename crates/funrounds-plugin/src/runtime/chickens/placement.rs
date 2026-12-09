// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::runtime::map_geometry::{self, Bounds, GROUND_MASK};
use crate::s2sdk;
use plugify::Vec3;
use rand::{Rng, seq::SliceRandom};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const DEFAULT_CELL_XY: f32 = 128.0;
const MIN_CELL_XY: f32 = 80.0;
const MAX_CELL_XY: f32 = 224.0;
const CELL_Z: f32 = 128.0;
const MAX_WALKABLE_CELLS: usize = 768;
const MAX_BFS_PROBES: usize = 3200;
const MAX_STEP_UP: f32 = 84.0;
const MAX_STEP_DOWN: f32 = 160.0;
const MAX_SEED_Z_DELTA: f32 = 1200.0;
const BEST_CANDIDATE_SAMPLES: usize = 24;

#[derive(Default)]
struct DisjointSet {
    parent: Vec<usize>,
}

impl DisjointSet {
    fn push(&mut self) -> usize {
        let index = self.parent.len();
        self.parent.push(index);
        index
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            let grand = self.parent[self.parent[x]];
            self.parent[x] = grand;
            x = grand;
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) {
        let root_a = self.find(a);
        let root_b = self.find(b);
        if root_a != root_b {
            self.parent[root_b] = root_a;
        }
    }
}

fn filter_by_player_elevation(points: Vec<Vec3>, anchors: &[Vec3]) -> (Vec<Vec3>, usize) {
    if anchors.is_empty() {
        return (points, 0);
    }
    let original = points.len();
    let kept = points
        .into_iter()
        .filter(|point| anchors.iter().any(|anchor| (point.z - anchor.z).abs() <= MAX_SEED_Z_DELTA))
        .collect::<Vec<_>>();
    let dropped = original - kept.len();
    (kept, dropped)
}

#[derive(Default)]
pub(in crate::runtime::chickens) struct MapCache {
    walkable: Vec<Vec3>,
    cell_xy: f32,
    built: bool,
}

impl MapCache {
    pub(in crate::runtime::chickens) fn clear(&mut self) {
        self.walkable.clear();
        self.cell_xy = 0.0;
        self.built = false;
    }
}

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Ordinary(f32),
    Revenge,
}

fn choose_cell_xy(seed_span: f32) -> f32 {
    if !seed_span.is_finite() || seed_span <= 0.0 {
        return DEFAULT_CELL_XY;
    }
    (seed_span / 28.0).clamp(MIN_CELL_XY, MAX_CELL_XY)
}

fn bounds_of(points: &[Vec3]) -> Option<([f32; 3], [f32; 3])> {
    let first = *points.first()?;
    let mut min = [first.x, first.y, first.z];
    let mut max = [first.x, first.y, first.z];
    for point in &points[1..] {
        min[0] = min[0].min(point.x);
        min[1] = min[1].min(point.y);
        min[2] = min[2].min(point.z);
        max[0] = max[0].max(point.x);
        max[1] = max[1].max(point.y);
        max[2] = max[2].max(point.z);
    }
    Some((min, max))
}

fn format_bounds(points: &[Vec3]) -> String {
    match bounds_of(points) {
        Some((min, max)) => format!("({:.0}..{:.0},{:.0}..{:.0},{:.0}..{:.0})", min[0], max[0], min[1], max[1], min[2], max[2]),
        None => String::from("empty"),
    }
}

fn spacing_tiers(cell_count: usize, cell_xy: f32, target_population: usize) -> [f32; 4] {
    let area = (cell_count.max(1) as f32) * cell_xy * cell_xy;
    let ideal = (area / target_population.max(1) as f32).sqrt();
    [(ideal * 0.75).max(32.0), (ideal * 0.50).max(32.0), (ideal * 0.25).max(32.0), 0.0]
}

pub(super) fn plan(
    cache: &mut MapCache,
    ordinary: usize,
    revenge: usize,
    players: &[(i32, Vec3)],
    occupied: &[Vec3],
    mut scale: impl FnMut(&mut rand::rngs::StdRng) -> f32,
    rng: &mut rand::rngs::StdRng,
) -> Vec<(Kind, Vec3)> {
    use map_geometry::{enabled_spawns, handles, trigger_bounds};
    // S2SDK's trace exports require a resolvable ignore entity. The brush
    // mask already excludes pawns, so any live anchor works for clearance.
    let Some(&(ignore, _)) = players.first() else { return Vec::new() };
    if !cache.built {
        let player_anchors = players
            .iter()
            .filter_map(|&(handle, at)| {
                ground(at, 128.0, handle).or_else(|| (at.x.is_finite() && at.y.is_finite() && at.z.is_finite()).then_some(at))
            })
            .collect::<Vec<_>>();
        let raw_dm_seeds = handles("info_deathmatch_spawn")
            .into_iter()
            .filter_map(|handle| ground(s2sdk::GetEntityAbsOrigin(handle), 128.0, handle))
            .collect::<Vec<_>>();
        let raw_objective_seeds = ["func_bomb_target", "func_hostage_rescue"]
            .into_iter()
            .flat_map(handles)
            .filter_map(|handle| Some((handle, trigger_bounds(handle)?)))
            .flat_map(|(handle, Bounds { min, max })| {
                let z = (min[2] + max[2]) * 0.5;
                let drop = (max[2] - min[2]) * 0.5 + 64.0;
                [(0.5, 0.5), (0.15, 0.15), (0.15, 0.85), (0.85, 0.15), (0.85, 0.85)]
                    .into_iter()
                    .filter_map(move |(x, y)| {
                        ground(
                            Vec3 {
                                x: min[0] + (max[0] - min[0]) * x,
                                y: min[1] + (max[1] - min[1]) * y,
                                z,
                            },
                            drop,
                            handle,
                        )
                    })
            })
            .collect::<Vec<_>>();
        let mut raw_spawn_seeds = ["info_player_terrorist", "info_player_counterterrorist"]
            .into_iter()
            .flat_map(enabled_spawns)
            .filter_map(|(handle, at)| ground(Vec3::from(at), 128.0, handle))
            .chain(
                handles("func_buyzone")
                    .into_iter()
                    .filter_map(|handle| Some((handle, trigger_bounds(handle)?)))
                    .filter_map(|(handle, Bounds { min, max })| {
                        let z = (min[2] + max[2]) * 0.5;
                        let drop = (max[2] - min[2]) * 0.5 + 64.0;
                        ground(
                            Vec3 {
                                x: (min[0] + max[0]) * 0.5,
                                y: (min[1] + max[1]) * 0.5,
                                z,
                            },
                            drop,
                            handle,
                        )
                    }),
            )
            .collect::<Vec<_>>();
        if raw_spawn_seeds.is_empty() {
            raw_spawn_seeds = handles("info_player_start")
                .into_iter()
                .filter_map(|handle| ground(s2sdk::GetEntityAbsOrigin(handle), 128.0, handle))
                .collect();
        }

        let (dm_filtered, dm_dropped) = filter_by_player_elevation(raw_dm_seeds.clone(), &player_anchors);
        let (obj_filtered, obj_dropped) = filter_by_player_elevation(raw_objective_seeds.clone(), &player_anchors);
        let (spawn_filtered, spawn_dropped) = filter_by_player_elevation(raw_spawn_seeds.clone(), &player_anchors);
        let (dm_seeds, objective_seeds, spawn_seeds, dropped_z_seeds) =
            if dm_filtered.is_empty() && obj_filtered.is_empty() && spawn_filtered.is_empty() {
                (raw_dm_seeds, raw_objective_seeds, raw_spawn_seeds, 0)
            } else {
                (dm_filtered, obj_filtered, spawn_filtered, dm_dropped + obj_dropped + spawn_dropped)
            };

        let dm_count = dm_seeds.len();
        let obj_count = objective_seeds.len();
        let spawn_count = spawn_seeds.len();
        let player_count = player_anchors.len();
        let spawn_bounds = format_bounds(&spawn_seeds);
        let objective_bounds = format_bounds(&objective_seeds);
        let map_seeds = dm_seeds
            .iter()
            .chain(objective_seeds.iter())
            .chain(spawn_seeds.iter())
            .copied()
            .collect::<Vec<_>>();
        let span_points = if map_seeds.is_empty() { &player_anchors } else { &map_seeds };
        let seed_bounds = format_bounds(span_points);
        let seed_span = bounds_of(span_points)
            .filter(|_| span_points.len() >= 2)
            .map_or(0.0, |(min, max)| (max[0] - min[0]).max(max[1] - min[1]));
        let cell_xy = choose_cell_xy(seed_span);
        let component_anchors = player_anchors.iter().copied().chain(objective_seeds.iter().copied()).collect::<Vec<_>>();
        let seed_groups = vec![dm_seeds, objective_seeds, spawn_seeds, player_anchors];
        let (walkable, probes, pruned) = explore_walkable(seed_groups, &component_anchors, cell_xy, ignore, rng);
        if !walkable.is_empty() {
            let grid_bounds = format_bounds(&walkable);
            crate::logging::emit!(
                Debug,
                "chicken",
                "chicken walkable placement cache built cells={} probes={probes} cell_xy={cell_xy:.0} seeds=({dm_count},{obj_count},{spawn_count},{player_count}) dropped_z={dropped_z_seeds} pruned={pruned} spawn_bounds={spawn_bounds} objective_bounds={objective_bounds} seed_bounds={seed_bounds} grid_bounds={grid_bounds}",
                walkable.len()
            );
            cache.walkable = walkable;
            cache.cell_xy = cell_xy;
            cache.built = true;
        }
    }

    let cell_xy = cache.cell_xy.max(MIN_CELL_XY);
    let mut primary = cache.walkable.clone();
    let mut secondary = if ordinary + revenge > primary.len() {
        let candidates = if !cache.walkable.is_empty() {
            let delta = (cell_xy * 0.4).max(32.0);
            cache
                .walkable
                .iter()
                .flat_map(|&at| {
                    [(delta, 0.0), (-delta, 0.0), (0.0, delta), (0.0, -delta)]
                        .into_iter()
                        .filter_map(move |(dx, dy)| {
                            ground(
                                Vec3 {
                                    x: at.x + dx,
                                    y: at.y + dy,
                                    ..at
                                },
                                64.0,
                                ignore,
                            )
                        })
                })
                .collect()
        } else {
            ["info_player_terrorist", "info_player_counterterrorist"]
                .into_iter()
                .flat_map(enabled_spawns)
                .map(|(handle, at)| (handle, Vec3::from(at)))
                .chain(
                    handles("info_player_start")
                        .into_iter()
                        .map(|handle| (handle, s2sdk::GetEntityAbsOrigin(handle))),
                )
                .chain(players.iter().copied())
                .flat_map(|(handle, at)| {
                    [(64.0, 0.0), (-64.0, 0.0), (0.0, 64.0), (0.0, -64.0), (0.0, 0.0)]
                        .into_iter()
                        .filter_map(move |(x, y)| {
                            ground(
                                Vec3 {
                                    x: at.x + x,
                                    y: at.y + y,
                                    ..at
                                },
                                128.0,
                                handle,
                            )
                        })
                })
                .collect()
        };
        distribute(candidates, cell_xy, rng)
    } else {
        Vec::new()
    };

    let total = primary.len() + secondary.len();
    let mut population = (0..ordinary.min(total))
        .map(|_| Kind::Ordinary(scale(rng)))
        .chain(std::iter::repeat_n(Kind::Revenge, revenge.min(total)))
        .collect::<Vec<_>>();
    population.shuffle(rng);
    let tiers = spacing_tiers(cache.walkable.len(), cell_xy, occupied.len() + population.len());
    let mut occupied = occupied.to_vec();
    let mut selected = Vec::new();
    for kind in population {
        if let Some(point) = select_uniform(&mut primary, &mut secondary, &occupied, tiers, rng, |point| clear(point, ignore)) {
            occupied.push(point);
            selected.push((kind, point));
        }
    }
    selected
}

fn cell_key(point: Vec3, cell_xy: f32) -> (i32, i32, i32) {
    (
        (point.x / cell_xy).floor() as i32,
        (point.y / cell_xy).floor() as i32,
        (point.z / CELL_Z).floor() as i32,
    )
}

fn hull_clear_sweep(start: Vec3, end: Vec3, height: f32, ignore: i32) -> bool {
    let mins = Vec3 { x: -12.0, y: -12.0, z: 0.0 };
    let maxs = Vec3 { x: 12.0, y: 12.0, z: height };
    let (mut point, mut fraction, mut hit, mut entity, mut solid) = (Vec3::default(), f64::NAN, false, -1, false);
    let _ = s2sdk::TraceHull(
        &start,
        &end,
        &mins,
        &maxs,
        GROUND_MASK,
        ignore,
        &mut point,
        &mut fraction,
        &mut hit,
        &mut entity,
        &mut solid,
    );
    !solid && !hit && fraction == 1.0
}

fn step_to(from: Vec3, nx: f32, ny: f32, ignore: i32) -> Option<Vec3> {
    let z_low = from.z + 12.0;
    let from_low = Vec3 { z: z_low, ..from };
    let to_low = Vec3 { x: nx, y: ny, z: z_low };
    let probe_z = if hull_clear_sweep(from_low, to_low, 24.0, ignore) {
        z_low
    } else {
        let z_high = from.z + MAX_STEP_UP;
        let from_high = Vec3 { z: z_high, ..from };
        let to_high = Vec3 { x: nx, y: ny, z: z_high };
        if !(hull_clear_sweep(from_low, from_high, 24.0, ignore) && hull_clear_sweep(from_high, to_high, 24.0, ignore)) {
            return None;
        }
        z_high
    };
    let drop = (probe_z - from.z) + MAX_STEP_DOWN;
    let landed = ground(Vec3 { x: nx, y: ny, z: probe_z }, drop, ignore)?;
    if landed.z < from.z - MAX_STEP_DOWN || landed.z > from.z + MAX_STEP_UP {
        return None;
    }
    clear(landed, ignore).then_some(landed)
}

fn explore_walkable(mut seed_groups: Vec<Vec<Vec3>>, anchors: &[Vec3], cell_xy: f32, ignore: i32, rng: &mut impl Rng) -> (Vec<Vec3>, usize, usize) {
    for group in &mut seed_groups {
        group.shuffle(rng);
    }
    let mut interleaved_seeds = Vec::new();
    while seed_groups.iter().any(|group| !group.is_empty()) {
        for group in &mut seed_groups {
            if let Some(seed) = group.pop() {
                interleaved_seeds.push(seed);
            }
        }
    }

    let mut points = Vec::new();
    let mut cells = BTreeMap::new();
    let mut frontier = VecDeque::new();
    let mut dsu = DisjointSet::default();
    for seed in interleaved_seeds {
        if points.len() >= MAX_WALKABLE_CELLS {
            break;
        }
        let key = cell_key(seed, cell_xy);
        if !cells.contains_key(&key) && clear(seed, ignore) {
            let index = dsu.push();
            points.push(seed);
            cells.insert(key, index);
            frontier.push_back(index);
        }
    }

    let mut cardinals = [(cell_xy, 0.0), (-cell_xy, 0.0), (0.0, cell_xy), (0.0, -cell_xy)];
    let mut diagonals = [(cell_xy, cell_xy), (cell_xy, -cell_xy), (-cell_xy, cell_xy), (-cell_xy, -cell_xy)];
    let mut probes = 0usize;
    while let Some(current_idx) = frontier.pop_front() {
        if points.len() >= MAX_WALKABLE_CELLS || probes >= MAX_BFS_PROBES {
            break;
        }
        let current = points[current_idx];
        cardinals.shuffle(rng);
        diagonals.shuffle(rng);
        for (dx, dy) in cardinals.into_iter().chain(diagonals) {
            if points.len() >= MAX_WALKABLE_CELLS || probes >= MAX_BFS_PROBES {
                break;
            }
            let nx = current.x + dx;
            let ny = current.y + dy;
            let probe_key = cell_key(Vec3 { x: nx, y: ny, ..current }, cell_xy);
            if let Some(&existing_idx) = cells.get(&probe_key)
                && dsu.find(current_idx) == dsu.find(existing_idx)
            {
                continue;
            }
            probes += 1;
            if let Some(landed) = step_to(current, nx, ny, ignore) {
                let landed_key = cell_key(landed, cell_xy);
                if let Some(&existing_idx) = cells.get(&landed_key) {
                    dsu.union(current_idx, existing_idx);
                } else if points.len() < MAX_WALKABLE_CELLS {
                    let new_idx = dsu.push();
                    points.push(landed);
                    dsu.union(current_idx, new_idx);
                    cells.insert(landed_key, new_idx);
                    frontier.push_back(new_idx);
                }
            }
        }
    }

    let anchored_roots = (0..points.len())
        .filter(|&idx| {
            anchors.iter().any(|anchor| {
                (points[idx].x - anchor.x).hypot(points[idx].y - anchor.y) <= cell_xy * 2.0 && (points[idx].z - anchor.z).abs() <= MAX_STEP_DOWN
            })
        })
        .map(|idx| dsu.find(idx))
        .collect::<BTreeSet<_>>();
    if anchored_roots.is_empty() {
        return (points, probes, 0);
    }
    let total = points.len();
    let kept = points
        .into_iter()
        .enumerate()
        .filter_map(|(idx, point)| anchored_roots.contains(&dsu.find(idx)).then_some(point))
        .collect::<Vec<_>>();
    let pruned = total - kept.len();
    (kept, probes, pruned)
}

fn distribute(points: Vec<Vec3>, cell_xy: f32, rng: &mut impl Rng) -> Vec<Vec3> {
    let mut zones = BTreeMap::new();
    for point in points {
        zones.entry(cell_key(point, cell_xy)).or_insert_with(Vec::new).push(point);
    }
    let mut zones = zones.into_values().collect::<Vec<_>>();
    zones.shuffle(rng);
    for zone in &mut zones {
        zone.shuffle(rng);
    }
    let mut ordered = Vec::new();
    while !zones.is_empty() {
        ordered.extend(zones.iter_mut().filter_map(Vec::pop));
        zones.retain(|zone| !zone.is_empty());
    }
    ordered
}

fn min_distance_if_non_overlapping(point: Vec3, occupied: &[Vec3]) -> Option<f32> {
    let mut min_dist = f32::INFINITY;
    for other in occupied {
        let xy = (other.x - point.x).hypot(other.y - point.y);
        let dz = (other.z - point.z).abs();
        if xy < 24.0 && dz < 24.0 {
            return None;
        }
        min_dist = min_dist.min(xy.hypot(dz));
    }
    Some(min_dist)
}

fn pick_best_from_pool(
    candidates: &mut Vec<Vec3>,
    occupied: &[Vec3],
    min_spacing: f32,
    rng: &mut impl Rng,
    clear: &impl Fn(Vec3) -> bool,
) -> Option<Vec3> {
    if candidates.is_empty() {
        return None;
    }
    if occupied.is_empty() {
        let mut indices: Vec<usize> = (0..candidates.len()).collect();
        indices.shuffle(rng);
        for index in indices {
            let point = candidates[index];
            if clear(point) {
                return Some(candidates.swap_remove(index));
            }
        }
        return None;
    }

    let mut indices: Vec<usize> = (0..candidates.len()).collect();
    indices.shuffle(rng);
    let sample_limit = BEST_CANDIDATE_SAMPLES.min(indices.len());
    let mut scored_sample = indices[..sample_limit]
        .iter()
        .filter_map(|&index| {
            let dist = min_distance_if_non_overlapping(candidates[index], occupied)?;
            (dist >= min_spacing).then_some((index, dist))
        })
        .collect::<Vec<_>>();
    scored_sample.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (index, _) in scored_sample {
        if clear(candidates[index]) {
            return Some(candidates.swap_remove(index));
        }
    }

    // Fallback scan over the remaining candidates when the random sample was blocked or under spacing.
    let mut scored_rest = indices[sample_limit..]
        .iter()
        .filter_map(|&index| {
            let dist = min_distance_if_non_overlapping(candidates[index], occupied)?;
            (dist >= min_spacing).then_some((index, dist))
        })
        .collect::<Vec<_>>();
    scored_rest.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (index, _) in scored_rest {
        if clear(candidates[index]) {
            return Some(candidates.swap_remove(index));
        }
    }
    None
}

fn select_uniform(
    primary: &mut Vec<Vec3>,
    secondary: &mut Vec<Vec3>,
    occupied: &[Vec3],
    tiers: [f32; 4],
    rng: &mut impl Rng,
    clear: impl Fn(Vec3) -> bool,
) -> Option<Vec3> {
    for spacing in tiers {
        if let Some(point) = pick_best_from_pool(primary, occupied, spacing, rng, &clear) {
            return Some(point);
        }
        if let Some(point) = pick_best_from_pool(secondary, occupied, spacing, rng, &clear) {
            return Some(point);
        }
    }
    None
}

pub(crate) fn ground(at: Vec3, drop: f32, ignore: i32) -> Option<Vec3> {
    if ![at.x, at.y, at.z].into_iter().all(f32::is_finite) {
        return None;
    }
    let top = Vec3 { z: at.z + 32.0, ..at };
    let bottom = Vec3 { z: at.z - drop, ..at };
    let (point, solid) = map_geometry::trace(top, bottom, GROUND_MASK, ignore).ok()?;
    (!solid).then_some(Vec3 { z: point?.z + 4.0, ..at })
}

pub(crate) fn clear(feet: Vec3, ignore: i32) -> bool {
    let mins = Vec3 { x: -12.0, y: -12.0, z: 0.0 };
    let maxs = Vec3 { x: 12.0, y: 12.0, z: 24.0 };
    let (mut point, mut fraction, mut hit, mut entity, mut solid) = (Vec3::default(), f64::NAN, false, -1, false);
    let top = Vec3 { z: feet.z + 4.0, ..feet };
    let _ = s2sdk::TraceHull(
        &top,
        &feet,
        &mins,
        &maxs,
        GROUND_MASK,
        ignore,
        &mut point,
        &mut fraction,
        &mut hit,
        &mut entity,
        &mut solid,
    );
    !solid && !hit && fraction == 1.0
}

#[cfg(test)]
pub(in crate::runtime) fn mock_ground_traces() -> impl Drop {
    unsafe extern "C" fn floor(
        start: &Vec3,
        end: &Vec3,
        mask: i32,
        ignore: i32,
        at: &mut Vec3,
        fraction: &mut f64,
        hit: &mut bool,
        entity: &mut i32,
        solid: &mut bool,
    ) -> bool {
        assert_eq!(mask, GROUND_MASK);
        if ignore == -1 {
            return false;
        }
        *hit = start.x >= 0.0;
        *fraction = if *hit { start.z / (start.z - end.z) } else { 1.0 }.into();
        *at = if *hit { Vec3 { z: 0.0, ..*start } } else { *end };
        *solid = false;
        *entity = -1;
        *hit
    }

    unsafe extern "C" fn clearance(
        _: &Vec3,
        end: &Vec3,
        _: &Vec3,
        maxs: &Vec3,
        mask: i32,
        ignore: i32,
        at: &mut Vec3,
        fraction: &mut f64,
        hit: &mut bool,
        entity: &mut i32,
        solid: &mut bool,
    ) -> bool {
        assert_eq!(mask, GROUND_MASK);
        if ignore == -1 {
            return false;
        }
        *solid = end.x == 200.0 || (end.x == 300.0 && maxs.z > 24.0);
        *at = *end;
        *hit = *solid;
        *entity = -1;
        *fraction = if *hit { 0.0 } else { 1.0 };
        *hit
    }

    struct Restore(Option<s2sdk::_TraceLine>, Option<s2sdk::_TraceHull>);
    impl Drop for Restore {
        fn drop(&mut self) {
            unsafe {
                s2sdk::__s2sdk_TraceLine = self.0;
                s2sdk::__s2sdk_TraceHull = self.1;
            }
        }
    }
    unsafe {
        Restore(
            std::ptr::replace(&raw mut s2sdk::__s2sdk_TraceLine, Some(floor)),
            std::ptr::replace(&raw mut s2sdk::__s2sdk_TraceHull, Some(clearance)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ground_and_base_hull_rule_out_air_and_blocked_spawns() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _traces = mock_ground_traces();
        let candidate = |x| ground(Vec3 { x, y: 0.0, z: 30.0 }, 128.0, 200);
        assert!(candidate(-100.0).is_none());
        assert!(clear(candidate(600.0).unwrap(), 200));
        assert!(!clear(candidate(200.0).unwrap(), 200));
        assert!(clear(candidate(300.0).unwrap(), 200));
    }

    #[test]
    fn secondary_and_upper_floor_beat_crowding_an_existing_chicken() {
        use rand::SeedableRng;
        let at = |x, z| Vec3 { x, y: 0.0, z };
        let mut primary = vec![at(16.0, 0.0), at(48.0, 0.0), at(0.0, 192.0)];
        let mut secondary = vec![at(640.0, 0.0)];
        let mut occupied = vec![at(0.0, 0.0)];
        let tiers = [256.0, 128.0, 64.0, 0.0];
        let mut rng = rand::rngs::StdRng::seed_from_u64(42);
        let point = select_uniform(&mut primary, &mut secondary, &occupied, tiers, &mut rng, |_| true).unwrap();
        assert_eq!(point, at(640.0, 0.0));
        occupied.push(point);
        assert_eq!(
            select_uniform(&mut primary, &mut secondary, &occupied, tiers, &mut rng, |_| true),
            Some(at(0.0, 192.0))
        );
    }

    #[test]
    fn bfs_expands_around_walls_climbs_stairs_and_stops_at_cliffs() {
        use rand::SeedableRng;
        use std::collections::BTreeSet;

        // Synthetic map aligned to DEFAULT_CELL_XY (128):
        // - Walkable ground on [0..=640] x [0..=512]
        // - Raised platform (+72 Z) at x == 256 && y <= 192
        // - Solid wall across x == 128 except doorway around y == 384 (340..=428)
        // - Cliff drop (-300 Z) outside [0..=640] x [0..=512]
        fn floor_height(x: f32, y: f32) -> f32 {
            if x < -16.0 || x > 656.0 || y < -16.0 || y > 528.0 {
                -300.0
            } else if (x - 256.0).abs() <= 24.0 && y <= 200.0 {
                72.0
            } else {
                0.0
            }
        }
        fn hits_wall(start: Vec3, end: Vec3, mins: &Vec3, maxs: &Vec3) -> bool {
            let min_x = start.x.min(end.x) + mins.x;
            let max_x = start.x.max(end.x) + maxs.x;
            let min_y = start.y.min(end.y) + mins.y;
            let max_y = start.y.max(end.y) + maxs.y;
            let min_z = start.z.min(end.z) + mins.z;
            // Solid wall at x in [112..=144] unless fully inside doorway y in [340..=428].
            let doorway = min_y >= 340.0 && max_y <= 428.0;
            if !doorway && max_x >= 112.0 && min_x <= 144.0 {
                return true;
            }
            // Raised step blocks low horizontal sweeps at x == 256, y <= 200.
            let mid_x = (start.x + end.x) * 0.5;
            let mid_y = (start.y + end.y) * 0.5;
            ((end.x - 256.0).abs() <= 24.0 || (mid_x - 256.0).abs() <= 24.0) && (end.y <= 200.0 || mid_y <= 200.0) && min_z < 72.0
        }

        unsafe extern "C" fn sim_floor(
            start: &Vec3,
            end: &Vec3,
            mask: i32,
            _: i32,
            at: &mut Vec3,
            fraction: &mut f64,
            hit: &mut bool,
            entity: &mut i32,
            solid: &mut bool,
        ) -> bool {
            assert_eq!(mask, GROUND_MASK);
            let h = floor_height(start.x, start.y);
            *hit = start.z >= h && end.z <= h;
            *fraction = if *hit { ((start.z - h) / (start.z - end.z)).into() } else { 1.0 };
            *at = if *hit { Vec3 { z: h, ..*start } } else { *end };
            *solid = false;
            *entity = -1;
            *hit
        }

        unsafe extern "C" fn sim_hull(
            start: &Vec3,
            end: &Vec3,
            mins: &Vec3,
            maxs: &Vec3,
            mask: i32,
            _: i32,
            at: &mut Vec3,
            fraction: &mut f64,
            hit: &mut bool,
            entity: &mut i32,
            solid: &mut bool,
        ) -> bool {
            assert_eq!(mask, GROUND_MASK);
            let blocked = hits_wall(*start, *end, mins, maxs);
            *solid = blocked;
            *hit = blocked;
            *at = *end;
            *entity = -1;
            *fraction = if blocked { 0.0 } else { 1.0 };
            blocked
        }

        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        struct Restore(Option<s2sdk::_TraceLine>, Option<s2sdk::_TraceHull>);
        impl Drop for Restore {
            fn drop(&mut self) {
                unsafe {
                    s2sdk::__s2sdk_TraceLine = self.0;
                    s2sdk::__s2sdk_TraceHull = self.1;
                }
            }
        }
        let _restore = unsafe {
            Restore(
                std::ptr::replace(&raw mut s2sdk::__s2sdk_TraceLine, Some(sim_floor)),
                std::ptr::replace(&raw mut s2sdk::__s2sdk_TraceHull, Some(sim_hull)),
            )
        };

        let mut rng = rand::rngs::StdRng::seed_from_u64(77);
        let seed = Vec3 { x: 0.0, y: 0.0, z: 4.0 };
        let (walkable, probes, pruned) = explore_walkable(vec![vec![seed]], &[seed], DEFAULT_CELL_XY, 200, &mut rng);
        assert!(probes > 0);
        assert_eq!(pruned, 0);
        let discovered: BTreeSet<(i32, i32)> = walkable.iter().map(|p| (p.x.round() as i32, p.y.round() as i32)).collect();
        // Detoured around the wall via doorway at y == 384 to reach x == 384 & x == 640.
        assert!(discovered.contains(&(384, 384)), "must reach far side via doorway: {discovered:?}");
        assert!(discovered.contains(&(640, 384)), "must reach boundary at x=640: {discovered:?}");
        // Reached the +72 Z raised platform.
        assert!(
            walkable
                .iter()
                .any(|p| (p.x - 256.0).abs() < 1.0 && p.y <= 200.0 && (p.z - 76.0).abs() < 1.0),
            "must climb +72 step: {walkable:?}"
        );
        // Never crossed the solid cliff drop.
        assert!(walkable.iter().all(|p| p.x >= -1.0 && p.x <= 641.0 && p.y >= -1.0 && p.y <= 513.0));
    }

    #[test]
    fn uniform_selection_spreads_across_distant_cells_without_clustering() {
        use rand::SeedableRng;

        let mut grid = Vec::new();
        for gx in 0..5 {
            for gy in 0..5 {
                grid.push(Vec3 {
                    x: gx as f32 * DEFAULT_CELL_XY,
                    y: gy as f32 * DEFAULT_CELL_XY,
                    z: 4.0,
                });
            }
        }
        let mut secondary = Vec::new();
        let mut occupied = Vec::new();
        let mut picked = Vec::new();
        let tiers = spacing_tiers(grid.len(), DEFAULT_CELL_XY, 5);
        let mut rng = rand::rngs::StdRng::seed_from_u64(2026);
        for _ in 0..5 {
            let point = select_uniform(&mut grid, &mut secondary, &occupied, tiers, &mut rng, |_| true).unwrap();
            occupied.push(point);
            picked.push(point);
        }
        assert_eq!(picked.len(), 5);
        for i in 0..picked.len() {
            for j in (i + 1)..picked.len() {
                let dist = (picked[i].x - picked[j].x).hypot(picked[i].y - picked[j].y);
                assert!(dist >= tiers[0], "expected >={}u pairwise separation, got {dist} in {picked:?}", tiers[0]);
            }
        }
    }

    #[test]
    fn adaptive_cell_step_and_spacing_scale_from_tiny_to_huge_maps() {
        use rand::SeedableRng;

        assert_eq!(choose_cell_xy(0.0), DEFAULT_CELL_XY);
        assert_eq!(choose_cell_xy(f32::NAN), DEFAULT_CELL_XY);
        assert_eq!(choose_cell_xy(900.0), MIN_CELL_XY);
        assert_eq!(choose_cell_xy(7000.0), MAX_CELL_XY);
        assert!((choose_cell_xy(3584.0) - 128.0).abs() < 0.01);

        let tiny_tiers = spacing_tiers(36, 80.0, 24);
        assert!((tiny_tiers[0] - 73.48).abs() < 0.5, "{tiny_tiers:?}");
        assert_eq!(tiny_tiers[3], 0.0);

        let huge_tiers = spacing_tiers(400, 192.0, 24);
        assert!(huge_tiers[0] > 500.0, "{huge_tiers:?}");

        let mut rng = rand::rngs::StdRng::seed_from_u64(99);
        for (cell_xy, dim, count) in [(80.0_f32, 8usize, 12usize), (180.0_f32, 20usize, 24usize)] {
            let mut primary = Vec::new();
            for gx in 0..dim {
                for gy in 0..dim {
                    primary.push(Vec3 {
                        x: gx as f32 * cell_xy,
                        y: gy as f32 * cell_xy,
                        z: 4.0,
                    });
                }
            }
            let mut secondary = Vec::new();
            let mut occupied = Vec::new();
            let tiers = spacing_tiers(primary.len(), cell_xy, count);
            for _ in 0..count {
                let point = select_uniform(&mut primary, &mut secondary, &occupied, tiers, &mut rng, |_| true).unwrap();
                occupied.push(point);
            }
            assert_eq!(occupied.len(), count);
            for i in 0..occupied.len() {
                for j in (i + 1)..occupied.len() {
                    let dist = (occupied[i].x - occupied[j].x).hypot(occupied[i].y - occupied[j].y);
                    assert!(dist >= tiers[2], "clustered points ({dist} < {}) on cell_xy={cell_xy}", tiers[2]);
                }
            }
        }
    }

    #[test]
    fn elevation_filter_drops_skybox_seeds_while_keeping_multi_floor_maps() {
        let anchors = [Vec3 { x: 0.0, y: 0.0, z: 0.0 }];
        let seeds = vec![
            Vec3 { x: 0.0, y: 0.0, z: -500.0 },
            Vec3 { x: 128.0, y: 0.0, z: 500.0 },
            Vec3 { x: 256.0, y: 0.0, z: 8208.0 },
        ];
        let (kept, dropped) = filter_by_player_elevation(seeds, &anchors);
        assert_eq!(dropped, 1);
        assert_eq!(kept.len(), 2);
        assert!(kept.iter().all(|point| point.z.abs() <= 500.0));
    }

    #[test]
    fn disconnected_walled_room_is_pruned_while_connected_seed_waves_merge() {
        use rand::SeedableRng;
        use std::collections::BTreeSet;

        // Walkable regions at Z = 0:
        // - Connected play space [0..=384] x [0..=384], divided at x == 128 with a doorway at y == 384 (340..=428)
        // - Sealed off-map room [640..=896] x [0..=384] behind solid wall x in [500..=524]
        fn floor_height(x: f32, y: f32) -> f32 {
            let main_area = (-16.0..=400.0).contains(&x) && (-16.0..=400.0).contains(&y);
            let secret_room = (624.0..=912.0).contains(&x) && (-16.0..=400.0).contains(&y);
            if main_area || secret_room { 0.0 } else { -300.0 }
        }
        fn hits_wall(start: Vec3, end: Vec3, mins: &Vec3, maxs: &Vec3) -> bool {
            let min_x = start.x.min(end.x) + mins.x;
            let max_x = start.x.max(end.x) + maxs.x;
            let min_y = start.y.min(end.y) + mins.y;
            let max_y = start.y.max(end.y) + maxs.y;
            let doorway = min_y >= 340.0 && max_y <= 428.0;
            if !doorway && max_x >= 112.0 && min_x <= 144.0 {
                return true;
            }
            max_x >= 500.0 && min_x <= 524.0
        }

        unsafe extern "C" fn sim_floor(
            start: &Vec3,
            end: &Vec3,
            mask: i32,
            _: i32,
            at: &mut Vec3,
            fraction: &mut f64,
            hit: &mut bool,
            entity: &mut i32,
            solid: &mut bool,
        ) -> bool {
            assert_eq!(mask, GROUND_MASK);
            let h = floor_height(start.x, start.y);
            *hit = start.z >= h && end.z <= h;
            *fraction = if *hit { ((start.z - h) / (start.z - end.z)).into() } else { 1.0 };
            *at = if *hit { Vec3 { z: h, ..*start } } else { *end };
            *solid = false;
            *entity = -1;
            *hit
        }

        unsafe extern "C" fn sim_hull(
            start: &Vec3,
            end: &Vec3,
            mins: &Vec3,
            maxs: &Vec3,
            mask: i32,
            _: i32,
            at: &mut Vec3,
            fraction: &mut f64,
            hit: &mut bool,
            entity: &mut i32,
            solid: &mut bool,
        ) -> bool {
            assert_eq!(mask, GROUND_MASK);
            let blocked = hits_wall(*start, *end, mins, maxs);
            *solid = blocked;
            *hit = blocked;
            *at = *end;
            *entity = -1;
            *fraction = if blocked { 0.0 } else { 1.0 };
            blocked
        }

        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        struct Restore(Option<s2sdk::_TraceLine>, Option<s2sdk::_TraceHull>);
        impl Drop for Restore {
            fn drop(&mut self) {
                unsafe {
                    s2sdk::__s2sdk_TraceLine = self.0;
                    s2sdk::__s2sdk_TraceHull = self.1;
                }
            }
        }
        let _restore = unsafe {
            Restore(
                std::ptr::replace(&raw mut s2sdk::__s2sdk_TraceLine, Some(sim_floor)),
                std::ptr::replace(&raw mut s2sdk::__s2sdk_TraceHull, Some(sim_hull)),
            )
        };

        let anchor = Vec3 { x: 0.0, y: 0.0, z: 4.0 };
        let connected_far_seed = Vec3 { x: 384.0, y: 0.0, z: 4.0 };
        let sealed_room_seed = Vec3 { x: 768.0, y: 128.0, z: 4.0 };
        let mut rng = rand::rngs::StdRng::seed_from_u64(123);
        let (walkable, _, pruned) = explore_walkable(
            vec![vec![anchor, connected_far_seed, sealed_room_seed]],
            &[anchor],
            DEFAULT_CELL_XY,
            200,
            &mut rng,
        );
        assert!(pruned > 0, "sealed room cells must be pruned");
        assert!(walkable.iter().all(|point| point.x < 520.0), "sealed room leaked: {walkable:?}");
        let discovered: BTreeSet<(i32, i32)> = walkable.iter().map(|p| (p.x.round() as i32, p.y.round() as i32)).collect();
        assert!(discovered.contains(&(0, 0)));
        assert!(discovered.contains(&(384, 0)), "merged far-side wave should survive: {discovered:?}");
    }
}
