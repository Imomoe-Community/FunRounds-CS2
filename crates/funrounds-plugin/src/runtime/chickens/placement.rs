// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::runtime::map_geometry::{self, Bounds, GROUND_MASK};
use crate::s2sdk;
use plugify::Vec3;
use rand::{Rng, seq::SliceRandom};
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Ordinary(f32),
    Revenge,
}

impl Kind {
    fn scale(self) -> f32 {
        match self {
            Self::Ordinary(scale) => scale,
            Self::Revenge => 1.0,
        }
    }
}

pub(super) fn plan(
    ordinary: usize,
    revenge: usize,
    players: &[(i32, Vec3)],
    occupied: &[(Vec3, f32)],
    mut scale: impl FnMut(&mut rand::rngs::StdRng) -> f32,
    rng: &mut rand::rngs::StdRng,
) -> Vec<(Kind, Vec3)> {
    use map_geometry::{enabled_spawns, handles, trigger_bounds};
    // S2SDK's trace exports require a resolvable ignore entity. The brush
    // mask already excludes pawns, so any live anchor works for clearance.
    let Some(&(ignore, _)) = players.first() else { return Vec::new() };
    let mut primary = handles("info_deathmatch_spawn")
        .into_iter()
        .filter_map(|handle| ground(s2sdk::GetEntityAbsOrigin(handle), 128.0, handle))
        .collect::<Vec<_>>();
    primary.extend(
        ["func_bomb_target", "func_hostage_rescue", "func_buyzone"]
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
            }),
    );
    let secondary = ["info_player_terrorist", "info_player_counterterrorist"]
        .into_iter()
        .flat_map(enabled_spawns)
        .map(|(handle, at)| (handle, Vec3::from(at)))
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
        .collect();
    let mut primary = distribute(primary, rng);
    let mut secondary = distribute(secondary, rng);
    let total = primary.len() + secondary.len();
    let mut population = (0..ordinary.min(total))
        .map(|_| Kind::Ordinary(scale(rng)))
        .chain(std::iter::repeat_n(Kind::Revenge, revenge.min(total)))
        .collect::<Vec<_>>();
    population.shuffle(rng);
    let mut occupied = occupied.to_vec();
    let mut selected = Vec::new();
    for kind in population {
        let size = kind.scale();
        if let Some(point) = select(&mut primary, &mut secondary, &occupied, size, |point| clear(point, size, ignore)) {
            occupied.push((point, size));
            selected.push((kind, point));
        }
    }
    selected
}

fn distribute(points: Vec<Vec3>, rng: &mut impl Rng) -> Vec<Vec3> {
    let mut zones = BTreeMap::new();
    for point in points {
        let cell = (
            (point.x / 256.0).floor() as i32,
            (point.y / 256.0).floor() as i32,
            (point.z / 128.0).floor() as i32,
        );
        zones.entry(cell).or_insert_with(Vec::new).push(point);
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

fn select(primary: &mut Vec<Vec3>, secondary: &mut Vec<Vec3>, occupied: &[(Vec3, f32)], size: f32, clear: impl Fn(Vec3) -> bool) -> Option<Vec3> {
    for spacing in [256.0_f32, 128.0, 64.0, 24.0] {
        for candidates in [&mut *primary, &mut *secondary] {
            if let Some(index) = candidates.iter().position(|point| {
                occupied.iter().all(|(other, other_size)| {
                    let xy = (other.x - point.x).hypot(other.y - point.y);
                    let dz = (other.z - point.z).abs();
                    xy.hypot(dz) >= spacing && (xy >= 12.0 * (size + other_size) || dz >= 24.0 * size.max(*other_size))
                }) && clear(*point)
            }) {
                return Some(candidates.remove(index));
            }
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

pub(crate) fn clear(feet: Vec3, scale: f32, ignore: i32) -> bool {
    let width = 12.0 * scale;
    let mins = Vec3 {
        x: -width,
        y: -width,
        z: 0.0,
    };
    let maxs = Vec3 {
        x: width,
        y: width,
        z: 24.0 * scale,
    };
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
    fn ground_and_scaled_hull_rule_out_air_and_blocked_spawns() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _traces = mock_ground_traces();
        let candidate = |x| ground(Vec3 { x, y: 0.0, z: 30.0 }, 128.0, 200);
        assert!(candidate(-100.0).is_none());
        assert!(clear(candidate(600.0).unwrap(), 1.0, 200));
        assert!(!clear(candidate(200.0).unwrap(), 1.0, 200));
        assert!(clear(candidate(300.0).unwrap(), 1.0, 200));
        assert!(!clear(candidate(300.0).unwrap(), 3.0, 200));
    }

    #[test]
    fn secondary_and_upper_floor_beat_crowding_an_existing_chicken() {
        let at = |x, z| Vec3 { x, y: 0.0, z };
        let mut primary = vec![at(16.0, 0.0), at(48.0, 0.0), at(0.0, 192.0)];
        let mut secondary = vec![at(640.0, 0.0)];
        let mut occupied = vec![(at(0.0, 0.0), 1.0)];
        let mut take = |occupied: &[(Vec3, f32)]| select(&mut primary, &mut secondary, occupied, 1.0, |_| true);
        let point = take(&occupied).unwrap();
        assert_eq!(point, at(640.0, 0.0));
        occupied.push((point, 1.0));
        assert_eq!(take(&occupied), Some(at(0.0, 192.0)));
    }
}
