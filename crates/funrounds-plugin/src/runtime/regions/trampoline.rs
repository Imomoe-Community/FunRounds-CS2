// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::super::map_geometry::{Bounds, GROUND_MASK, enabled_spawns, handles, trigger_bounds};
use crate::s2sdk;
use funrounds_core::regions::{Position, TrampolineRegion};
#[cfg(test)]
use funrounds_core::regions::{TRAMPOLINE_HALF_HEIGHT, TRAMPOLINE_RADIUS};
use plugify::Vec3;

const SPAWN_MARGIN: f32 = 24.0;
const FLOOR_TOLERANCE: f32 = 24.0;
const FLOOR_SAMPLES: [(f32, f32); 4] = [(72.0, 0.0), (-72.0, 0.0), (0.0, 72.0), (0.0, -72.0)];
const PLAYER_HALF_WIDTH: f32 = 16.0;
const PLACEMENT_DRIFT: f32 = 8.0;
const PLACEMENT_STEP: f32 = 16.0;
// MASK_PLAYERSOLID_BRUSHONLY: include player clips, not player bodies.
const PLAYER_BRUSH_MASK: i32 = GROUND_MASK | (1 << 4);

pub(super) struct Pad {
    pub(super) region: TrampolineRegion,
    pub(super) source: &'static str,
}

#[derive(Clone, Copy)]
struct Candidate {
    x: f32,
    y: f32,
    min_z: f32,
    max_z: f32,
    source: &'static str,
    anchor: i32,
}

fn edge_candidates(Bounds { min, max }: Bounds, source: &'static str, anchor: i32) -> impl Iterator<Item = Candidate> {
    let [left, bottom, floor] = min;
    let [right, top, ceiling] = max;
    // Probe the inner edge, then nearby ground just outside the trigger.
    [24.0_f32, -40.0].into_iter().flat_map(move |inset| {
        [0.5_f32, 0.25, 0.75].into_iter().flat_map(move |fraction| {
            let x = left + (right - left) * fraction;
            let y = bottom + (top - bottom) * fraction;
            let dx = inset.min((right - left) * 0.25);
            let dy = inset.min((top - bottom) * 0.25);
            [(left + dx, y), (right - dx, y), (x, bottom + dy), (x, top - dy)].map(|(x, y)| Candidate {
                x,
                y,
                min_z: floor - 40.0,
                max_z: ceiling.min(floor + 88.0),
                source,
                anchor,
            })
        })
    })
}

fn spawn_candidates(spawns: &[(i32, [f32; 3])]) -> impl Iterator<Item = Candidate> + '_ {
    [192.0, 288.0].into_iter().flat_map(|distance| {
        spawns.iter().flat_map(move |&(anchor, [x, y, z])| {
            let diagonal = distance * std::f32::consts::FRAC_1_SQRT_2;
            [
                (distance, 0.0),
                (-distance, 0.0),
                (0.0, distance),
                (0.0, -distance),
                (diagonal, diagonal),
                (diagonal, -diagonal),
                (-diagonal, diagonal),
                (-diagonal, -diagonal),
            ]
            .map(|(dx, dy)| Candidate {
                x: x + dx,
                y: y + dy,
                min_z: z - 48.0,
                max_z: z + 48.0,
                source: "spawn",
                anchor,
            })
        })
    })
}

#[cfg(test)]
fn select(
    candidates: impl IntoIterator<Item = Candidate>,
    spawns: &[(i32, [f32; 3])],
    ground: impl FnMut(f32, f32, f32, f32, i32) -> Option<Vec3>,
    clear: impl FnMut(Vec3, i32) -> bool,
) -> Option<Pad> {
    select_with(candidates, spawns, TRAMPOLINE_RADIUS, TRAMPOLINE_HALF_HEIGHT, ground, clear)
}

fn select_with(
    candidates: impl IntoIterator<Item = Candidate>,
    spawns: &[(i32, [f32; 3])],
    radius: f32,
    half_height: f32,
    mut ground: impl FnMut(f32, f32, f32, f32, i32) -> Option<Vec3>,
    mut clear: impl FnMut(Vec3, i32) -> bool,
) -> Option<Pad> {
    candidates.into_iter().find_map(|candidate| {
        let anchor = candidate.anchor;
        let center = ground(candidate.x, candidate.y, candidate.min_z, candidate.max_z, anchor)?;
        if spawns
            .iter()
            .any(|&(_, [x, y, z])| (center.z - z).abs() <= half_height + 16.0 && (center.x - x).hypot(center.y - y) <= radius + SPAWN_MARGIN)
        {
            return None;
        }
        if !clear(center, anchor)
            || !FLOOR_SAMPLES.into_iter().all(|(dx, dy)| {
                ground(
                    center.x + dx,
                    center.y + dy,
                    center.z - FLOOR_TOLERANCE,
                    center.z + FLOOR_TOLERANCE,
                    anchor,
                )
                .is_some_and(|sample| clear(sample, anchor))
            })
        {
            return None;
        }
        Some(Pad {
            region: TrampolineRegion {
                center: Position {
                    x: center.x,
                    y: center.y,
                    z: center.z,
                },
            },
            source: candidate.source,
        })
    })
}

pub(super) fn discover(radius: f32, half_height: f32) -> Option<Pad> {
    let spawns: Vec<_> = ["info_player_terrorist", "info_player_counterterrorist"]
        .into_iter()
        .flat_map(enabled_spawns)
        .filter(|(_, point)| point.iter().all(|value| value.is_finite()))
        .collect();
    let edges = ["func_bomb_target", "func_hostage_rescue", "func_buyzone"].into_iter().flat_map(|class| {
        handles(class)
            .into_iter()
            .filter_map(|handle| Some((trigger_bounds(handle)?, handle)))
            .flat_map(move |(bounds, handle)| edge_candidates(bounds, class, handle))
    });
    select_with(
        edges.chain(spawn_candidates(&spawns)),
        &spawns,
        radius,
        half_height,
        landing_floor,
        placement_clear,
    )
}

fn landing_floor(x: f32, y: f32, min_z: f32, max_z: f32, anchor: i32) -> Option<Vec3> {
    // A point ray can hit a lower tread than the pawn's footprint will stand on.
    let start = Vec3::from([x, y, max_z]);
    let end = Vec3::from([x, y, min_z]);
    let (point, fraction, hit, start_solid) = trace_hull(start, end, PLAYER_HALF_WIDTH, 1.0, anchor);
    (hit && !start_solid && (0.0..1.0).contains(&fraction) && [point.x, point.y, point.z].into_iter().all(f32::is_finite)).then_some(point)
}

pub(super) fn launch_clear(feet: Vec3, ignore: i32) -> bool {
    upward_clear(feet, ignore, PLAYER_HALF_WIDTH, 72.0)
}

fn placement_clear(feet: Vec3, ignore: i32) -> bool {
    // A moving pawn can land off-center and step up before the launch check.
    upward_clear(feet, ignore, PLAYER_HALF_WIDTH + PLACEMENT_DRIFT, 72.0 + PLACEMENT_STEP)
}

fn upward_clear(feet: Vec3, ignore: i32, half_width: f32, rise: f32) -> bool {
    let start = Vec3 { z: feet.z + 2.0, ..feet };
    let end = Vec3 { z: start.z + rise, ..start };
    let (_, fraction, hit, start_solid) = trace_hull(start, end, half_width, 72.0, ignore);
    !hit && !start_solid && fraction == 1.0
}

fn trace_hull(start: Vec3, end: Vec3, half_width: f32, height: f32, ignore: i32) -> (Vec3, f64, bool, bool) {
    let mut point = Vec3::from([f32::NAN; 3]);
    let mut fraction = f64::NAN;
    let mut hit = false;
    let mut entity = -1;
    let mut start_solid = false;
    let _ = s2sdk::TraceHull(
        &start,
        &end,
        &Vec3::from([-half_width, -half_width, 0.0]),
        &Vec3::from([half_width, half_width, height]),
        PLAYER_BRUSH_MASK,
        ignore,
        &mut point,
        &mut fraction,
        &mut hit,
        &mut entity,
        &mut start_solid,
    );
    (point, fraction, hit, start_solid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_rejects_a_ceiling_that_only_clears_the_lower_trace_origin() {
        unsafe extern "C" fn stair(
            start: &Vec3,
            end: &Vec3,
            _: &Vec3,
            maxs: &Vec3,
            _: i32,
            _: i32,
            point: &mut Vec3,
            fraction: &mut f64,
            hit: &mut bool,
            _: &mut i32,
            start_solid: &mut bool,
        ) -> bool {
            *start_solid = false;
            let supported_by_tread = start.x >= 4.0;
            let contact = if supported_by_tread { -312.0 } else { -320.0 };
            let underside = if start.y >= 32.0 {
                if maxs.x >= 22.0 { -176.0 } else { -140.0 }
            } else {
                -168.0
            };
            let stop = if start.z > end.z { contact } else { underside - maxs.z };
            *hit = if start.z > end.z { end.z <= stop } else { end.z >= stop };
            *point = Vec3 {
                z: if *hit { stop } else { end.z },
                ..*end
            };
            *fraction = if *hit { f64::from((point.z - start.z) / (end.z - start.z)) } else { 1.0 };
            true
        }

        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let previous = unsafe { std::ptr::replace(&raw mut s2sdk::__s2sdk_TraceHull, Some(stair)) };
        let center = landing_floor(0.0, 0.0, -360.0, -260.0, 20).unwrap();
        let drifted_feet = landing_floor(4.0, 0.0, -360.0, -260.0, 20).unwrap();
        let center_passed = launch_clear(center, 20);
        let drifted_passed = launch_clear(drifted_feet, 20);
        let accepted = placement_clear(center, 20);
        let center_beside_overhang = Vec3 { y: 32.0, ..center };
        let narrow_launch_beside_overhang = launch_clear(center_beside_overhang, 20);
        let placement_beside_overhang = placement_clear(center_beside_overhang, 20);
        unsafe { s2sdk::__s2sdk_TraceHull = previous };
        assert!(center_passed);
        assert!(!drifted_passed);
        assert!(!accepted);
        assert!(narrow_launch_beside_overhang);
        assert!(!placement_beside_overhang);
    }

    #[test]
    fn prefers_objective_edge_then_uses_spawn_fallback_only_when_safe() {
        let spawns = [(10, [0.0, 0.0, 0.0])];
        let points = || {
            edge_candidates(
                Bounds {
                    min: [300.0, 100.0, 0.0],
                    max: [540.0, 340.0, 100.0],
                },
                "func_bomb_target",
                20,
            )
            .chain(spawn_candidates(&spawns))
        };
        let floor = |x, y, _, _, anchor| matches!(anchor, 10 | 20).then_some(Vec3::from([x, y, 0.0]));
        let pad = select(points(), &spawns, floor, |_, anchor| anchor == 20).unwrap();
        assert_eq!(pad.source, "func_bomb_target");
        assert_eq!(pad.region.center, Position { x: 324.0, y: 220.0, z: 0.0 });

        // The objective's ceiling is too low, and the positive X spawn exit has a drop.
        let broken_floor = |x, y, lo, hi, anchor| (x != 264.0).then(|| floor(x, y, lo, hi, anchor)).flatten();
        let fallback = select(points(), &spawns, broken_floor, |point, anchor| anchor == 10 && point.x < 300.0).unwrap();
        assert_eq!(fallback.source, "spawn");
        assert_eq!(fallback.region.center.x, -192.0);
        assert!(select(points(), &spawns, floor, |_, _| false).is_none());
    }

    #[test]
    fn excludes_spawn_footprint_only_on_the_same_floor() {
        let points = [Candidate {
            x: 0.0,
            y: 0.0,
            min_z: -256.0,
            max_z: 32.0,
            source: "func_hostage_rescue",
            anchor: 20,
        }];
        let spawns = [(10, [0.0, 0.0, 0.0])];
        assert!(select(points, &spawns, |x, y, _, _, _| Some(Vec3::from([x, y, 0.0])), |_, _| true).is_none());
        assert!(select(points, &spawns, |x, y, _, _, _| Some(Vec3::from([x, y, -128.0])), |_, _| true).is_some());
    }
}
