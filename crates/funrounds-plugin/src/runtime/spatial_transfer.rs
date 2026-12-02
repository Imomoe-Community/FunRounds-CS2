// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{capability::Probe, game::LivePlayer, imomoe_native_base, projectiles::forward, s2sdk};
use funrounds_core::{ImpactLanding, RingLanding};
use plugify::{Str, Vec3};

const TRANSFER_AIM_RANGE: f32 = 3000.0;
const WALKABLE_NORMAL_Z: f32 = 0.7;
const CLEARANCE: f32 = 1.0;
// SourceSDK worldsize.h: the engine rejects session map extents above 2^24.
const MAX_SESSION_COORD: f32 = 16_777_216.0;
const BEHIND_FALLBACK_RADII: [f32; 3] = [48.0, 72.0, 96.0];

pub(super) fn probe() -> Probe {
    let mut probe = Probe::default();
    crate::capability::imports!(probe;
        __s2sdk_GetClientEyePosition, __s2sdk_GetClientEyeAngles, __s2sdk_GetEntityAbsOrigin,
        __s2sdk_GetEntSchema2, __s2sdk_GetEntSchemaVector3D2,
        __s2sdk_EntHandleToEntPointer, __s2sdk_GetMaxClients,
    );
    for (class, field) in [
        ("CBaseEntity", "m_pCollision"),
        ("CCollisionProperty", "m_vecMins"),
        ("CCollisionProperty", "m_vecMaxs"),
    ] {
        probe.schema(class, field);
    }
    let ready = unsafe {
        std::ptr::addr_of!(imomoe_native_base::__imomoe_native_base_TracePlayerMovementHull)
            .read()
            .is_some()
            && std::ptr::addr_of!(imomoe_native_base::__imomoe_native_base_HasPlayerMovementHullSupport)
                .read()
                .is_some_and(|ready| ready())
    };
    probe.require(ready, "native:player_movement_hull");
    probe
}

#[derive(Clone, Copy)]
struct Hull {
    mins: Vec3,
    maxs: Vec3,
}

impl Hull {
    // SourceSDK selects a line Ray_t when the two bounds are equal.
    const POINT: Self = Self {
        mins: Vec3 { x: 0.0, y: 0.0, z: 0.0 },
        maxs: Vec3 { x: 0.0, y: 0.0, z: 0.0 },
    };

    /// Distance along a normal from the hull origin to its trailing corner.
    fn setback(self, normal: Vec3) -> f32 {
        let axis = |n: f32, min: f32, max: f32| -n * if n >= 0.0 { min } else { max };
        axis(normal.x, self.mins.x, self.maxs.x) + axis(normal.y, self.mins.y, self.maxs.y) + axis(normal.z, self.mins.z, self.maxs.z)
    }

    fn read(player: LivePlayer) -> Option<Self> {
        Self::read_entity(player.pawn_handle)
    }

    fn read_entity(handle: i32) -> Option<Self> {
        let collision = collision(handle)?;
        let class = Str::from_str("CCollisionProperty");
        let mins = s2sdk::GetEntSchemaVector3D2(collision, &class, &Str::from_str("m_vecMins"), 0);
        let maxs = s2sdk::GetEntSchemaVector3D2(collision, &class, &Str::from_str("m_vecMaxs"), 0);
        let mins_array: [f32; 3] = mins.into();
        let maxs_array: [f32; 3] = maxs.into();
        (0..3)
            .all(|axis| mins_array[axis].is_finite() && maxs_array[axis].is_finite() && mins_array[axis] < maxs_array[axis])
            .then_some(Self { mins, maxs })
    }

    fn overlaps(self, at: Vec3, other: Self, other_at: Vec3) -> bool {
        let a: [f32; 3] = at.into();
        let b: [f32; 3] = other_at.into();
        let min_a: [f32; 3] = self.mins.into();
        let max_a: [f32; 3] = self.maxs.into();
        let min_b: [f32; 3] = other.mins.into();
        let max_b: [f32; 3] = other.maxs.into();
        (0..3).all(|axis| a[axis] + max_a[axis] > b[axis] + min_b[axis] && a[axis] + min_a[axis] < b[axis] + max_b[axis])
    }

    fn trace(self, player: LivePlayer, start: Vec3, end: Vec3) -> Option<HullTrace> {
        let mut out = HullTrace {
            point: Vec3::default(),
            fraction: f32::NAN,
            hit: false,
            entity: -1,
            start_solid: false,
            normal: Vec3::default(),
        };
        (imomoe_native_base::TracePlayerMovementHull(
            player.pawn_handle,
            &start,
            &end,
            &self.mins,
            &self.maxs,
            &mut out.point,
            &mut out.fraction,
            &mut out.hit,
            &mut out.entity,
            &mut out.start_solid,
            &mut out.normal,
        ) && (0.0..=1.0).contains(&out.fraction))
        .then_some(out)
    }
}

fn collision(handle: i32) -> Option<usize> {
    let pawn = s2sdk::EntHandleToEntPointer(handle);
    if pawn == 0 {
        return None;
    }
    let collision = s2sdk::GetEntSchema2(pawn, &Str::from_str("CBaseEntity"), &Str::from_str("m_pCollision"), 0) as usize;
    (collision != 0).then_some(collision)
}

pub(super) fn behind_probe() -> Probe {
    let mut probe = probe();
    crate::capability::imports!(probe; __s2sdk_GetEntSchemaEnt2, __s2sdk_TeleportEntity);
    probe.schema("CBaseEntity", "m_hOwnerEntity");
    probe.schema("CCollisionProperty", "m_collisionAttribute");
    probe.schema("VPhysicsCollisionAttribute_t", "m_nInteractsAs");
    probe.schema("VPhysicsCollisionAttribute_t", "m_nInteractsExclude");
    probe
}

fn movement_profile(player: LivePlayer) -> Option<(i64, i64)> {
    let pawn = s2sdk::EntHandleToEntPointer(player.pawn_handle);
    let collision = collision(player.pawn_handle)?;
    let owner = s2sdk::GetEntSchemaEnt2(pawn, &Str::from_str("CBaseEntity"), &Str::from_str("m_hOwnerEntity"), 0);
    if s2sdk::IsValidEntHandle(owner) {
        return None;
    }
    let offset = s2sdk::GetSchemaOffset(&Str::from_str("CCollisionProperty"), &Str::from_str("m_collisionAttribute"));
    let attribute = collision.checked_add(usize::try_from(offset).ok()?)?;
    let class = Str::from_str("VPhysicsCollisionAttribute_t");
    Some((
        s2sdk::GetEntSchema2(attribute, &class, &Str::from_str("m_nInteractsAs"), 0),
        s2sdk::GetEntSchema2(attribute, &class, &Str::from_str("m_nInteractsExclude"), 0),
    ))
}

fn behind_nominal(traveler: Body, anchor: Body, yaw: f32) -> Option<Vec3> {
    if !yaw.is_finite() {
        return None;
    }
    let (y, x) = yaw.to_radians().sin_cos();
    let forward = Vec3::from([x, y, 0.0]);
    let back = Vec3::from([-x, -y, 0.0]);
    let separation = anchor.hull.setback(forward) + traveler.hull.setback(back) + 32.0;
    Some(Vec3::from([
        anchor.origin.x - x * separation,
        anchor.origin.y - y * separation,
        anchor.origin.z + anchor.hull.mins.z - traveler.hull.mins.z,
    ]))
}

pub(super) fn behind_player(traveler: LivePlayer, anchor: LivePlayer) -> Option<Vec3> {
    let moving = Body::read(traveler)?;
    let reference = Body::read(anchor)?;
    let profile = movement_profile(traveler)?;
    let yaw = s2sdk::GetClientEyeAngles(anchor.slot).y;
    let nominal = behind_nominal(moving, reference, yaw)?;
    if let Some(at) = behind_direct(traveler, anchor, moving, reference, nominal, profile)? {
        return Some(at);
    }

    for candidate in behind_fallback_points(nominal, yaw, moving.hull, reference) {
        if let Some(at) = behind_landing(traveler, anchor, moving, reference, candidate, profile)? {
            return Some(at);
        }
    }
    None
}

fn behind_fallback_points(nominal: Vec3, yaw: f32, traveler: Hull, anchor: Body) -> impl Iterator<Item = Vec3> {
    let (sin, cos) = yaw.to_radians().sin_cos();
    let side = Vec3::from([-sin, cos, 0.0]);
    let forward = Vec3::from([cos, sin, 0.0]);
    const DIRECTIONS: [(f32, f32); 8] = [
        (1.0, 0.0),
        (-1.0, 0.0),
        (0.0, 1.0),
        (0.0, -1.0),
        (1.0, 1.0),
        (-1.0, 1.0),
        (1.0, -1.0),
        (-1.0, -1.0),
    ];
    let around_nominal = BEHIND_FALLBACK_RADII.into_iter().flat_map(move |radius| {
        DIRECTIONS.into_iter().map(move |(lateral, depth)| {
            let scale = if lateral != 0.0 && depth != 0.0 {
                std::f32::consts::FRAC_1_SQRT_2
            } else {
                1.0
            };
            Vec3::from([
                nominal.x + (side.x * lateral + forward.x * depth) * radius * scale,
                nominal.y + (side.y * lateral + forward.y * depth) * radius * scale,
                nominal.z,
            ])
        })
    });
    // A wall behind the target can put the nominal point inside the wall.
    // After preserving the usual near-behind choices, check close to the
    // target on both sides and toward the front for pockets the rings miss.
    let diagonal = std::f32::consts::FRAC_1_SQRT_2;
    let around_anchor = [(1.0, 0.0), (-1.0, 0.0), (diagonal, diagonal), (-diagonal, diagonal), (0.0, 1.0)]
        .into_iter()
        .map(move |(lateral, depth)| {
            let heading = Vec3::from([side.x * lateral + forward.x * depth, side.y * lateral + forward.y * depth, 0.0]);
            let opposite = Vec3::from([-heading.x, -heading.y, 0.0]);
            let radius = anchor.hull.setback(opposite) + traveler.setback(heading) + CLEARANCE;
            Vec3::from([anchor.origin.x + heading.x * radius, anchor.origin.y + heading.y * radius, nominal.z])
        });
    around_nominal.chain(around_anchor)
}

fn behind_direct(
    traveler: LivePlayer,
    anchor: LivePlayer,
    moving: Body,
    reference: Body,
    nominal: Vec3,
    profile: (i64, i64),
) -> Option<Option<Vec3>> {
    let Some(floor) = behind_ground(traveler, moving, nominal)? else {
        return Some(None);
    };
    let at = lift(floor.point, 0.25);
    behind_destination_clear(traveler, anchor, moving, reference, at, profile).map(|clear| clear.then_some(at))
}

/// `Some(None)` means a candidate is blocked; `None` means an SDK/identity
/// query failed and must not be treated as a reason to try another location.
fn behind_landing(
    traveler: LivePlayer,
    anchor: LivePlayer,
    moving: Body,
    reference: Body,
    candidate: Vec3,
    profile: (i64, i64),
) -> Option<Option<Vec3>> {
    let Some(floor) = behind_ground(traveler, moving, candidate)? else {
        return Some(None);
    };
    let arrival = find_arrival(
        moving,
        Target::Surface {
            point: floor.point,
            normal: floor.normal,
        },
        &[],
        |_| true,
    );
    let Some(at) = arrival.map(|arrival| arrival.origin) else {
        return Some(None);
    };
    behind_destination_clear(traveler, anchor, moving, reference, at, profile).map(|clear| clear.then_some(at))
}

fn behind_ground(traveler: LivePlayer, moving: Body, candidate: Vec3) -> Option<Option<HullTrace>> {
    if live_player_occupies(moving, candidate).ok()? {
        return Some(None);
    }
    let top = lift(candidate, 3.0);
    if !moving.hull.trace(traveler, top, top)?.clear() {
        return Some(None);
    }
    let floor = moving.hull.trace(traveler, top, lift(candidate, -8.0))?;
    Some((floor.hit && !floor.start_solid && floor.normal.z >= WALKABLE_NORMAL_Z && floor.normal.z.is_finite()).then_some(floor))
}

fn behind_destination_clear(traveler: LivePlayer, anchor: LivePlayer, moving: Body, reference: Body, at: Vec3, profile: (i64, i64)) -> Option<bool> {
    if !historical_destination_clear(traveler, at).ok()? {
        return Some(false);
    }
    if movement_profile(anchor)? != profile {
        return None;
    }
    let start = lift(reference.origin, reference.hull.mins.z - moving.hull.mins.z + 1.0);
    Some(moving.hull.trace(anchor, start, lift(at, 1.0))?.clear())
}

// The movement line query can report the decoration even when the native
// Use selector skips the non-solid prop. Only unrelated hits occlude the pair.
pub(super) fn visible_use_point(player: LivePlayer, from: Vec3, to: Vec3, owned: [i32; 2]) -> bool {
    Hull::POINT.trace(player, from, to).is_some_and(|hit| hit.visible_to(owned))
}

#[derive(Clone, Copy)]
struct HullTrace {
    point: Vec3,
    fraction: f32,
    hit: bool,
    entity: i32,
    start_solid: bool,
    normal: Vec3,
}

impl HullTrace {
    fn clear(&self) -> bool {
        !self.hit && !self.start_solid && self.fraction == 1.0
    }

    fn visible_to(&self, owned: [i32; 2]) -> bool {
        self.clear() || (self.hit && !self.start_solid && owned.contains(&self.entity))
    }
}

#[derive(Clone, Copy)]
pub(super) struct Arrival {
    pub(super) origin: Vec3,
    pub(super) distance: f32,
}

#[derive(Clone, Copy)]
struct Body {
    handle: i32,
    origin: Vec3,
    hull: Hull,
}

impl Body {
    fn read(player: LivePlayer) -> Option<Self> {
        let origin = s2sdk::GetEntityAbsOrigin(player.pawn_handle);
        [origin.x, origin.y, origin.z].into_iter().all(f32::is_finite).then_some(())?;
        Some(Self {
            handle: player.pawn_handle,
            origin,
            hull: Hull::read(player)?,
        })
    }

    fn ray_entry(self, start: Vec3, end: Vec3) -> Option<f32> {
        let a: [f32; 3] = start.into();
        let b: [f32; 3] = end.into();
        let origin: [f32; 3] = self.origin.into();
        let mins: [f32; 3] = self.hull.mins.into();
        let maxs: [f32; 3] = self.hull.maxs.into();
        let (mut enter, mut leave) = (0.0_f32, 1.0_f32);
        for axis in 0..3 {
            let lo = origin[axis] + mins[axis] - a[axis];
            let hi = origin[axis] + maxs[axis] - a[axis];
            let delta = b[axis] - a[axis];
            if delta == 0.0 {
                if lo > 0.0 || hi < 0.0 {
                    return None;
                }
            } else {
                let (t0, t1) = (lo / delta, hi / delta);
                enter = enter.max(t0.min(t1));
                leave = leave.min(t0.max(t1));
                if enter > leave {
                    return None;
                }
            }
        }
        Some(enter)
    }
}

enum Target {
    Surface { point: Vec3, normal: Vec3 },
    Player(Body),
}

fn first_contact(start: Vec3, end: Vec3, solid: HullTrace, bodies: &[Body]) -> Option<Target> {
    if solid.start_solid {
        return None;
    }
    // Movement filters can ignore non-blocking players. Count their live hull
    // on the same ray, but never select a player behind the native first hit.
    if let Some((body, _)) = bodies
        .iter()
        .filter_map(|body| Some((*body, body.ray_entry(start, end)?)))
        .filter(|&(_, fraction)| fraction < solid.fraction)
        .min_by(|(_, a), (_, b)| a.total_cmp(b))
    {
        return Some(Target::Player(body));
    }
    if !solid.hit {
        return None;
    }
    Some(bodies.iter().find(|body| body.handle == solid.entity).map_or(
        Target::Surface {
            point: solid.point,
            normal: solid.normal,
        },
        |body| Target::Player(*body),
    ))
}

fn view_contact(player: LivePlayer, max_distance: Option<f32>) -> Option<(Target, Vec<Body>)> {
    let eye = s2sdk::GetClientEyePosition(player.slot);
    let aim = forward(s2sdk::GetClientEyeAngles(player.slot));
    let mut bodies = Vec::new();
    let mut unreadable = Vec::new();
    for other in (0..s2sdk::GetMaxClients())
        .filter_map(LivePlayer::resolve)
        .filter(|other| other.pawn_handle != player.pawn_handle)
    {
        match Body::read(other) {
            Some(body) => bodies.push(body),
            // Don't treat an unreadable hit player as an ordinary wall.
            None => unreadable.push(other.pawn_handle),
        }
    }
    let distance = max_distance.or_else(|| {
        bodies
            .iter()
            .map(|body| {
                let [x, y, z]: [f32; 3] = body.origin.into();
                let [lo_x, lo_y, lo_z]: [f32; 3] = body.hull.mins.into();
                let [hi_x, hi_y, hi_z]: [f32; 3] = body.hull.maxs.into();
                (x + hi_x - eye.x)
                    .abs()
                    .max((x + lo_x - eye.x).abs())
                    .hypot((y + hi_y - eye.y).abs().max((y + lo_y - eye.y).abs()))
                    .hypot((z + hi_z - eye.z).abs().max((z + lo_z - eye.z).abs()))
            })
            .max_by(f32::total_cmp)
    })?;
    let ray_end = Vec3::from([eye.x + aim.x * distance, eye.y + aim.y * distance, eye.z + aim.z * distance]);
    let solid = Hull::POINT.trace(player, eye, ray_end)?;
    if solid.hit && unreadable.contains(&solid.entity) {
        return None;
    }
    Some((first_contact(eye, ray_end, solid, &bodies)?, bodies))
}

pub(super) fn aimed_player(player: LivePlayer, max_distance: f32) -> Option<i32> {
    match view_contact(player, Some(max_distance))?.0 {
        Target::Player(body) => Some(body.handle),
        Target::Surface { .. } => None,
    }
}

pub(super) fn inspected_player(player: LivePlayer) -> Option<i32> {
    match view_contact(player, None)?.0 {
        Target::Player(body) => Some(body.handle),
        Target::Surface { .. } => None,
    }
}

/// The center ray selects one anchor; the full hull only checks the arrival.
pub(super) fn along_view(player: LivePlayer) -> Option<Arrival> {
    let traveler = Body::read(player)?;
    let (target, bodies) = view_contact(player, Some(TRANSFER_AIM_RANGE))?;
    find_arrival(traveler, target, &bodies, |at| {
        traveler.hull.trace(player, at, at).is_some_and(|result| result.clear())
    })
}

pub(super) fn bullet_landing(player: LivePlayer, origin: Vec3, eye: Vec3, impact: Vec3, route: ImpactLanding) -> Result<Vec3, &'static str> {
    // CS2 may report only a penetration exit or a farther impact. The event
    // supplies this shot's ray; anchor on the first obstruction on that ray.
    const TRACE_EPSILON: f32 = 2.0;
    let delta = Vec3::from([impact.x - eye.x, impact.y - eye.y, impact.z - eye.z]);
    let distance = delta.x.hypot(delta.y).hypot(delta.z);
    if !(TRACE_EPSILON..=route.max_distance_units).contains(&distance) {
        return Err("impact_range");
    }
    let scale = 1.0 + TRACE_EPSILON / distance;
    let end = Vec3::from([eye.x + delta.x * scale, eye.y + delta.y * scale, eye.z + delta.z * scale]);
    let hit = Hull::POINT.trace(player, eye, end).ok_or("impact_trace_unavailable")?;
    if !hit.hit || hit.start_solid {
        return Err("impact_not_first_obstruction");
    }
    let body = Body::read(player).ok_or("impact_body_unavailable")?;
    let arrival = find_arrival(
        body,
        Target::Surface {
            point: hit.point,
            normal: hit.normal,
        },
        &[],
        |_| true,
    )
    .ok_or("impact_surface")?;
    // A wall impact is normally at eye height. Probe from the projected
    // foot height first so a valid floor under a low ceiling is reachable.
    let near_feet = (hit.normal.z < WALKABLE_NORMAL_Z).then(|| {
        lift(
            arrival.origin,
            CLEARANCE - (eye.z - origin.z).clamp(0.0, body.hull.maxs.z - body.hull.mins.z),
        )
    });
    near_feet
        .and_then(|at| supported_landing(player, body, at, route.floor_probe_units))
        .or_else(|| supported_landing(player, body, arrival.origin, route.floor_probe_units))
        .ok_or("impact_no_supported_clearance")
}

pub(super) fn ring_landing(player: LivePlayer, anchor: LivePlayer, origin: Vec3, route: RingLanding, phase: f32) -> Option<Vec3> {
    let body = Body::read(player)?;
    let anchor_hull = Hull::read(anchor)?;
    let center = lift(origin, anchor_hull.mins.z - body.hull.mins.z + CLEARANCE);
    for at in ring_points(center, route, phase) {
        let Some(landing) = supported_landing(player, body, at, route.floor_probe_units) else {
            continue;
        };
        if Hull::POINT
            .trace(
                anchor,
                lift(origin, anchor_hull.mins.z + CLEARANCE),
                lift(landing, body.hull.mins.z + CLEARANCE),
            )?
            .clear()
        {
            return Some(landing);
        }
    }
    None
}

fn ring_points(center: Vec3, route: RingLanding, phase: f32) -> impl Iterator<Item = Vec3> {
    let [min, max] = route.radius_units;
    let count = f32::from(route.candidate_count);
    (0..route.candidate_count).map(move |i| {
        let t = f32::from(i) / count;
        let (sin, cos) = (phase + t * std::f32::consts::TAU).sin_cos();
        let radius = min + (max - min) * ((t + phase / std::f32::consts::TAU).fract());
        Vec3::from([center.x + cos * radius, center.y + sin * radius, center.z])
    })
}

fn supported_landing(player: LivePlayer, body: Body, candidate: Vec3, floor_probe: f32) -> Option<Vec3> {
    let floor = floor_sweep(body.hull, player, candidate, floor_probe)?;
    if floor.start_solid || !floor.hit || !floor.normal.z.is_finite() || floor.normal.z < WALKABLE_NORMAL_Z {
        return None;
    }
    let at = lift(floor.point, CLEARANCE);
    historical_destination_clear(player, at).ok().filter(|clear| *clear).map(|_| at)
}

fn floor_sweep(hull: Hull, player: LivePlayer, at: Vec3, depth: f32) -> Option<HullTrace> {
    if ![at.x, at.y, at.z]
        .into_iter()
        .all(|axis| (-MAX_SESSION_COORD..=MAX_SESSION_COORD).contains(&axis))
    {
        return None;
    }
    let down = Vec3 {
        z: (at.z - depth).max(-MAX_SESSION_COORD),
        ..at
    };
    hull.trace(player, at, down)
}

pub(super) fn still_grounded(player: LivePlayer, at: Vec3) -> bool {
    Body::read(player)
        .and_then(|body| supported_landing(player, body, at, 2.0 * CLEARANCE))
        .is_some()
}

/// Recheck a historical destination against today's map and every live player.
/// The caller validates the player's current life before and after this check.
pub(super) fn historical_destination_clear(player: LivePlayer, at: Vec3) -> Result<bool, &'static str> {
    if ![at.x, at.y, at.z].into_iter().all(f32::is_finite) {
        return Err("historical destination is not finite");
    }
    let traveler = Body::read(player).ok_or("rewinding player's collision hull is unavailable")?;
    if live_player_occupies(traveler, at)? {
        return Ok(false);
    }
    traveler
        .hull
        .trace(player, at, at)
        .map(|trace| trace.clear())
        .ok_or("historical destination trace is unavailable")
}

fn live_player_occupies(traveler: Body, at: Vec3) -> Result<bool, &'static str> {
    for other in (0..s2sdk::GetMaxClients())
        .filter_map(LivePlayer::resolve)
        .filter(|other| other.pawn_handle != traveler.handle)
    {
        let body = Body::read(other).ok_or("another player's collision hull is unavailable")?;
        if traveler.hull.overlaps(at, body.hull, body.origin) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn lift(at: Vec3, height: f32) -> Vec3 {
    Vec3 { z: at.z + height, ..at }
}

// Native chicken birth bounds used by the rewind and nearby spawn routes.
const CHICKEN_BIRTH: Hull = Hull {
    mins: Vec3 { x: -8.0, y: -8.0, z: 0.0 },
    maxs: Vec3 { x: 8.0, y: 8.0, z: 16.0 },
};

pub(super) fn chicken_ring(anchor: LivePlayer, route: RingLanding, phase: f32, chickens: &[i32]) -> Option<Vec3> {
    let body = Body::read(anchor)?;
    let feet = lift(body.origin, body.hull.mins.z);
    for at in ring_points(lift(feet, 2.0), route, phase) {
        let Some(floor) = floor_sweep(CHICKEN_BIRTH, anchor, at, route.floor_probe_units) else {
            continue;
        };
        if floor.hit && !floor.start_solid && floor.normal.z >= WALKABLE_NORMAL_Z {
            let birth = lift(floor.point, CLEARANCE);
            if Hull::POINT.trace(anchor, lift(feet, 2.0), lift(birth, 2.0))?.clear() && chicken_anchor(anchor, birth, chickens).is_ok() {
                return Some(birth);
            }
        }
    }
    None
}

pub(super) fn chicken_anchor(player: LivePlayer, at: Vec3, chickens: &[i32]) -> Result<(), &'static str> {
    let birth = CHICKEN_BIRTH;
    if ![at.x, at.y, at.z].into_iter().all(f32::is_finite) {
        return Err("invalid_anchor");
    }
    for handle in (0..s2sdk::GetMaxClients())
        .filter_map(LivePlayer::resolve)
        .map(|p| p.pawn_handle)
        .chain(chickens.iter().copied())
    {
        let body = Hull::read_entity(handle).ok_or("occupant_hull_unavailable")?;
        if birth.overlaps(at, body, s2sdk::GetEntityAbsOrigin(handle)) {
            return Err("occupied");
        }
    }
    let clear = birth.trace(player, at, at).ok_or("trace_unavailable")?;
    if !clear.clear() {
        return Err("solid");
    }
    let floor = birth.trace(player, lift(at, 2.0), lift(at, -4.0)).ok_or("trace_unavailable")?;
    if !floor.hit || floor.start_solid || !(floor.normal.z >= WALKABLE_NORMAL_Z && (floor.point.z - at.z).abs() <= 2.0) {
        return Err("no_floor");
    }
    Ok(())
}

fn find_arrival(traveler: Body, target: Target, occupants: &[Body], fits: impl FnOnce(Vec3) -> bool) -> Option<Arrival> {
    let hull = traveler.hull;
    let origin = traveler.origin;
    let at = match target {
        Target::Surface { point, normal } if normal.z >= WALKABLE_NORMAL_Z => lift(point, hull.setback(normal) / normal.z + CLEARANCE),
        Target::Surface { point, normal } if normal.z > -WALKABLE_NORMAL_Z => {
            let horizontal = normal.x.hypot(normal.y);
            if horizontal <= 0.001 {
                return None;
            }
            // Keep the aimed height and put the entire hull on the near side of
            // the contact plane, including for a sloped wall.
            let scale = (hull.setback(normal) + hull.mins.z * normal.z + CLEARANCE) / (horizontal * horizontal);
            Vec3::from([point.x + normal.x * scale, point.y + normal.y * scale, point.z - hull.mins.z])
        }
        Target::Surface { .. } => return None,
        Target::Player(other) => {
            let (x, y) = (origin.x - other.origin.x, origin.y - other.origin.y);
            let length = x.hypot(y);
            if length <= 0.001 {
                return None;
            }
            let toward = Vec3::from([x / length, y / length, 0.0]);
            let away = Vec3::from([-toward.x, -toward.y, 0.0]);
            let offset = other.hull.setback(away) + hull.setback(toward) + CLEARANCE;
            Vec3::from([
                other.origin.x + toward.x * offset,
                other.origin.y + toward.y * offset,
                other.origin.z + other.hull.mins.z - hull.mins.z + CLEARANCE,
            ])
        }
    };
    let distance = (at.x - origin.x).hypot(at.y - origin.y).hypot(at.z - origin.z);
    if !distance.is_finite() || distance <= CLEARANCE || occupants.iter().any(|other| hull.overlaps(at, other.hull, other.origin)) || !fits(at) {
        return None;
    }
    Some(Arrival { origin: at, distance })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAYER: Hull = Hull {
        mins: Vec3 { x: -16.0, y: -16.0, z: 0.0 },
        maxs: Vec3 { x: 16.0, y: 16.0, z: 72.0 },
    };

    fn hit(fraction: f32, point: [f32; 3], normal: [f32; 3]) -> HullTrace {
        HullTrace {
            point: Vec3::from(point),
            fraction,
            hit: true,
            entity: 0,
            start_solid: false,
            normal: Vec3::from(normal),
        }
    }

    fn player(handle: i32, x: f32, z: f32) -> Body {
        Body {
            handle,
            origin: Vec3::from([x, 0.0, z]),
            hull: PLAYER,
        }
    }

    #[test]
    fn behind_uses_anchor_yaw_and_both_asymmetric_hulls() {
        let mut anchor = player(2, 100.0, 20.0);
        anchor.hull.mins.x = -12.0;
        anchor.hull.maxs.x = 20.0;
        let mut traveler = player(1, 0.0, 0.0);
        traveler.hull.mins.x = -8.0;
        traveler.hull.maxs.x = 24.0;
        assert_eq!(behind_nominal(traveler, anchor, 0.0).unwrap().x, 32.0);
        assert_eq!(behind_nominal(traveler, anchor, 180.0).unwrap().x, 160.0);
        assert!(behind_nominal(traveler, anchor, f32::NAN).is_none());
    }

    #[test]
    fn behind_fallback_checks_near_nominal_lateral_positions_before_target_sides() {
        let nominal = Vec3::from([100.0, 50.0, 8.0]);
        let mut anchor = player(2, 164.0, 8.0);
        anchor.origin.y = 50.0;
        let points: Vec<_> = behind_fallback_points(nominal, 0.0, PLAYER, anchor).take(2).collect();
        assert_eq!(points[0], Vec3::from([100.0, 98.0, 8.0]));
        assert_eq!(points[1], Vec3::from([100.0, 2.0, 8.0]));
    }

    #[test]
    fn behind_fallback_can_reach_a_forward_side_pocket_beside_a_wall() {
        let anchor = player(2, 0.0, 0.0);
        let traveler = player(1, 112.0, 0.0);
        let nominal = behind_nominal(traveler, anchor, 0.0).unwrap();

        // The rear wall and surrounding cover leave only this region for
        // the traveler's hull center, on either side in the mirrored setups.
        for side in [-1.0, 1.0] {
            let clear = |at: Vec3| (16.0..=44.0).contains(&at.x) && (30.0..=48.0).contains(&(at.y * side));
            assert!(!clear(nominal));
            assert!(
                behind_fallback_points(nominal, 0.0, traveler.hull, anchor).any(clear),
                "fallback skipped the clear pocket on side {side}"
            );
        }
    }

    #[test]
    fn owned_non_solid_use_prop_is_a_visible_hit_but_an_unrelated_entity_is_not() {
        let mut contact = hit(0.875, [44.0, 0.0, 0.0], [-1.0, 0.0, 0.0]);
        contact.entity = 0x1002;
        assert!(contact.visible_to([0x1001, 0x1002]));
        assert!(!contact.visible_to([0x1001, 0x2002]));
        contact.start_solid = true;
        assert!(!contact.visible_to([0x1001, 0x1002]));
    }

    #[test]
    fn a_ray_through_a_gap_selects_the_far_floor_but_a_door_hit_stays_on_its_side() {
        let traveler = player(1, 0.0, 0.0);
        let eye = Vec3::from([0.0, 0.0, 64.0]);
        let end = Vec3::from([200.0, 0.0, -64.0]);
        let floor = hit(0.5, [100.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let target = first_contact(eye, end, floor, &[]).unwrap();
        let destination = find_arrival(traveler, target, &[], |_| true).unwrap();
        assert_eq!([destination.origin.x, destination.origin.z], [100.0, CLEARANCE]);

        let door = hit(0.25, [50.0, 0.0, 32.0], [-1.0, 0.0, 0.0]);
        let target = first_contact(eye, end, door, &[]).unwrap();
        let destination = find_arrival(traveler, target, &[], |_| true).unwrap();
        assert_eq!([destination.origin.x, destination.origin.z], [33.0, 32.0]);

        let high_wall = Target::Surface {
            point: Vec3::from([50.0, 0.0, 512.0]),
            normal: Vec3::from([-1.0, 0.0, 0.0]),
        };
        let destination = find_arrival(traveler, high_wall, &[], |_| true).unwrap();
        assert_eq!([destination.origin.x, destination.origin.z], [33.0, 512.0]);

        let target = first_contact(eye, end, floor, &[]).unwrap();
        assert!(find_arrival(traveler, target, &[], |_| false).is_none());
    }

    #[test]
    fn the_first_player_is_targetable_without_noblock_or_wall_penetration() {
        let traveler = player(1, 0.0, 0.0);
        let players = [player(3, 160.0, 0.0), player(2, 100.0, 0.0)];
        let eye = Vec3::from([0.0, 0.0, 64.0]);
        let end = Vec3::from([200.0, 0.0, 64.0]);
        let rear_wall = hit(0.95, [190.0, 0.0, 64.0], [-1.0, 0.0, 0.0]);
        let Some(Target::Player(body)) = first_contact(eye, end, rear_wall, &players) else {
            panic!("the center ray should select a nonblocking player before the wall");
        };
        assert_eq!(body.handle, 2);
        let destination = find_arrival(traveler, Target::Player(body), &players, |_| true).unwrap();
        assert_eq!([destination.origin.x, destination.origin.z], [67.0, CLEARANCE]);
        let occupied = [body, player(4, 67.0, 0.0)];
        assert!(find_arrival(traveler, Target::Player(body), &occupied, |_| true).is_none());

        let near_wall = hit(0.4, [80.0, 0.0, 64.0], [-1.0, 0.0, 0.0]);
        assert!(matches!(first_contact(eye, end, near_wall, &players), Some(Target::Surface { .. })));

        let no_solid = HullTrace {
            fraction: 1.0,
            hit: false,
            ..rear_wall
        };
        assert!(matches!(first_contact(eye, end, no_solid, &players), Some(Target::Player(body)) if body.handle == 2));
        let short = Vec3::from([80.0, 0.0, 64.0]);
        assert!(first_contact(eye, short, no_solid, &players).is_none());
        let reaches_hull = Vec3::from([90.0, 0.0, 64.0]);
        assert!(matches!(first_contact(eye, reaches_hull, no_solid, &players), Some(Target::Player(body)) if body.handle == 2));
    }
}
