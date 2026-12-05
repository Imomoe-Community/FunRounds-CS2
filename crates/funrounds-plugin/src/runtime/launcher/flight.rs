// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{LauncherPayload, PROJECTILE_MUZZLE_OFFSET, RUNTIME, Shot, callbacks_active, forward, s2sdk};
use crate::{
    game::LivePlayer,
    knife_trail::{Style, Trail},
    projectiles::disable_grenade_think,
    runtime::map_geometry::{self, GROUND_MASK},
    suicide,
};
use plugify::{Any, Arr, Str, Vec3, Vec4};

const WORLD: i32 = GROUND_MASK | (1 << 20) | (1 << 21);
const GRAVITY: f32 = 800.0;
pub(crate) const ICE_SHELL: &str = "weapons/models/grenade/smokegrenade/weapon_smokegrenade.vmdl";
const SHELL_CLASS: &str = "smokegrenade_projectile";
const SHELL_NAME: &str = "funrounds_ice_projectile";
const BASE_ENTITY: &str = "CBaseEntity";
const COLLISION: &str = "CCollisionProperty";
const SOLID_TYPE: &str = "m_nSolidType";
const SHELL_TINT: Vec4 = Vec4 {
    x: 116.0,
    y: 211.0,
    z: 255.0,
    w: 255.0,
};
const RING_SIDES: usize = 16;
const RING_EXPAND: f32 = 0.28;
const RING_HOLD: f32 = 0.09;
const RING_FADE: f32 = 0.17;
const ZERO: Vec3 = Vec3 { x: 0.0, y: 0.0, z: 0.0 };

pub(crate) fn precache() {
    s2sdk::Precache(&Str::from_str(ICE_SHELL));
}

pub(super) fn feedback_available() -> bool {
    let mut probe = crate::capability::Probe::default();
    crate::capability::imports!(probe; __s2sdk_Precache, __s2sdk_DispatchSpawn2, __s2sdk_SetEntityModel,
        __s2sdk_GetEntityModel, __s2sdk_SetEntityMoveType, __s2sdk_GetEntityMoveType,
        __s2sdk_GetEntSchema2, __s2sdk_SetEntSchema2, __s2sdk_GetEntSchemaEnt2);
    probe.schema(BASE_ENTITY, "m_nNextThinkTick");
    probe.schema(BASE_ENTITY, "m_pCollision");
    probe.schema(COLLISION, SOLID_TYPE);
    probe.schema("CBaseGrenade", "m_hThrower");
    probe.available()
}

#[derive(Default)]
pub(crate) struct Flights {
    active: Vec<Flight>,
    rings: Vec<Ring>,
}

impl Flights {
    pub(crate) fn clear(&mut self) {
        for flight in self.active.drain(..) {
            flight.ray.remove_visuals();
        }
        for ring in self.rings.drain(..) {
            ring.remove();
        }
    }
}

struct Flight {
    shot: Shot,
    last: f32,
    ray: Ray,
    radius: f32,
    seconds: f32,
}

struct Ray {
    at: Vec3,
    velocity: Vec3,
    left: f32,
    shell: i32,
    tail: Option<Trail>,
}

enum RayStep {
    Moving,
    Landed(Vec3),
    Gone,
}

fn add(a: Vec3, b: Vec3) -> Vec3 {
    Vec3 {
        x: a.x + b.x,
        y: a.y + b.y,
        z: a.z + b.z,
    }
}

fn mul(v: Vec3, n: f32) -> Vec3 {
    Vec3 {
        x: v.x * n,
        y: v.y * n,
        z: v.z * n,
    }
}

fn distance(a: Vec3, b: Vec3) -> f32 {
    (a.x - b.x).hypot(a.y - b.y).hypot(a.z - b.z)
}

fn sweep(start: Vec3, end: Vec3, mask: i32, ignore: i32) -> Option<Option<(Vec3, i32)>> {
    let mut at = ZERO;
    let mut fraction = f64::NAN;
    let mut hit = false;
    let mut handle = -1;
    let mut solid = false;
    let _ = s2sdk::TraceLine(&start, &end, mask, ignore, &mut at, &mut fraction, &mut hit, &mut handle, &mut solid);
    (!solid && (0.0..=1.0).contains(&fraction)).then_some(hit.then_some((at, handle)))
}

fn create_shell(at: Vec3, angles: Vec3) -> Result<i32, &'static str> {
    let handle = s2sdk::CreateEntityByName(&Str::from_str(SHELL_CLASS));
    if !s2sdk::IsValidEntHandle(handle) {
        return Err("native projectile creation failed");
    }
    // Use the native grenade's render class, but leave the visual ownerless:
    // normal smoke abilities correlate native projectiles to a real thrower.
    let keys = Arr::from(vec!["targetname".to_owned()]);
    let values = Arr::from(vec![Any::from(SHELL_NAME)]);
    s2sdk::DispatchSpawn2(handle, &keys, &values);
    if let Err(error) = prepare_shell(handle, at, angles) {
        suicide::remove_feedback(handle);
        return Err(error);
    }
    Ok(handle)
}

fn prepare_shell(handle: i32, at: Vec3, angles: Vec3) -> Result<(), &'static str> {
    if !s2sdk::IsValidEntHandle(handle) {
        return Err("native projectile disappeared during spawn");
    }
    let ptr = s2sdk::EntHandleToEntPointer(handle);
    if ptr == 0 || !disable_grenade_think(ptr) {
        return Err("native smoke Think did not disable");
    }
    if s2sdk::GetEntSchemaEnt2(ptr, &Str::from_str("CBaseGrenade"), &Str::from_str("m_hThrower"), 0) != -1 {
        return Err("visual projectile unexpectedly has a native thrower");
    }
    s2sdk::SetEntityModel(handle, &Str::from_str(ICE_SHELL));
    // The sweep below owns all movement and impacts. The visible entity must
    // neither run a smoke fuse nor take part in world/player collision.
    s2sdk::SetEntityMoveType(handle, s2sdk::MoveType::None);
    let collision = s2sdk::GetEntSchema2(ptr, &Str::from_str(BASE_ENTITY), &Str::from_str("m_pCollision"), 0) as usize;
    if collision == 0 {
        return Err("native projectile has no collision property");
    }
    let collision_class = Str::from_str(COLLISION);
    let solid_type = Str::from_str(SOLID_TYPE);
    // This is a server-side write to a collision subobject, not a CEntityInstance to notify.
    s2sdk::SetEntSchema2(collision, &collision_class, &solid_type, 0, false, 0);
    if s2sdk::GetEntityMoveType(handle) != s2sdk::MoveType::None || s2sdk::GetEntSchema2(collision, &collision_class, &solid_type, 0) != 0 {
        return Err("native projectile did not become a non-solid visual");
    }
    let class = Str::from_str("CBaseModelEntity");
    let render_color = Str::from_str("m_clrRender");
    s2sdk::SetEntSchemaColor(handle, &class, &render_color, &SHELL_TINT, true, 0);
    s2sdk::TeleportEntity(handle, &at, &angles, &ZERO);
    if s2sdk::GetEntityModel(handle).as_str() != ICE_SHELL || s2sdk::GetEntSchemaColor(handle, &class, &render_color, 0) != SHELL_TINT {
        return Err("stock ice model or tint did not apply");
    }
    Ok(())
}

pub(super) fn launch(shot: Shot) {
    let LauncherPayload::Ice {
        range,
        radius,
        duration_seconds,
        ..
    } = shot.payload
    else {
        unreachable!("only the ice payload uses custom flight");
    };
    let muzzle = add(shot.eye, mul(forward(shot.aim), PROJECTILE_MUZZLE_OFFSET.min(range * 0.5)));
    let at = if matches!(sweep(shot.eye, muzzle, WORLD, shot.source.pawn_handle), Some(None)) {
        muzzle
    } else {
        shot.eye
    };
    let shell = match create_shell(at, shot.aim) {
        Ok(shell) => shell,
        Err(error) => {
            crate::logging::emit!(
                Warn,
                "grenade",
                "grenade_launcher ice shell slot={} pawn={}: {error}",
                shot.source.slot,
                shot.source.pawn_handle
            );
            return;
        }
    };
    let tail = match Trail::create_at(at, Style::IceFlight) {
        Ok(tail) => Some(tail),
        Err(error) => {
            if let Some(handle) = error.handle {
                suicide::remove_feedback(handle);
            }
            crate::logging::emit!(
                Warn,
                "grenade",
                "grenade_launcher ice trail slot={} pawn={}: {}",
                shot.source.slot,
                shot.source.pawn_handle,
                error.message
            );
            None
        }
    };
    let flight = Flight {
        shot,
        last: s2sdk::GetGameTime(),
        ray: Ray {
            at,
            shell,
            tail,
            velocity: mul(forward(shot.aim), shot.projectile_speed),
            left: range - distance(at, shot.eye),
        },
        radius,
        seconds: duration_seconds,
    };
    let mut state = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
    let Some(runtime) = state.as_mut().filter(|r| callbacks_active() && r.launcher_current(shot)) else {
        drop(state);
        flight.ray.remove_visuals();
        return;
    };
    if runtime.diagnostics() {
        crate::logging::emit!(
            Debug,
            "grenade",
            "grenade_launcher=flight slot={} kind={} projectiles=1 shell={shell} model={ICE_SHELL} origin={at:?}",
            shot.source.slot,
            super::payload_key(shot.payload)
        );
    }
    runtime.launcher_spend(shot);
    runtime.launcher_flights.active.push(flight);
}

fn current(shot: Shot) -> bool {
    RUNTIME
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .is_some_and(|r| callbacks_active() && r.combat_life_current(shot.task, shot.source))
}

pub(crate) fn advance() {
    let mut visuals = {
        let mut state = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
        let Some(runtime) = state.as_mut().filter(|_| callbacks_active()) else {
            return;
        };
        std::mem::take(&mut runtime.launcher_flights)
    };
    if visuals.active.is_empty() && visuals.rings.is_empty() {
        return;
    }
    let now = s2sdk::GetGameTime();
    visuals.active.retain_mut(|flight| {
        let keep = current(flight.shot) && flight.step(now);
        if !keep {
            flight.ray.remove_visuals();
        }
        keep
    });
    visuals.rings.retain(|ring| {
        let keep = ring.update(now);
        if !keep {
            ring.remove();
        }
        keep
    });
    let mut state = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(runtime) = state.as_mut().filter(|_| callbacks_active()) {
        runtime.launcher_flights.active.append(&mut visuals.active);
        runtime.launcher_flights.rings.append(&mut visuals.rings);
    }
    drop(state);
    visuals.clear();
}

impl Flight {
    fn step(&mut self, now: f32) -> bool {
        if now <= self.last {
            return true;
        }
        let dt = now - self.last;
        self.last = now;
        match self.ray.step(dt, self.shot.source.pawn_handle, self.shot.aim) {
            RayStep::Moving => true,
            RayStep::Gone => false,
            RayStep::Landed(at) => {
                ice_landing(self.shot, at, self.radius, self.seconds);
                false
            }
        }
    }
}

impl Ray {
    fn remove_visuals(&self) {
        suicide::remove_feedback(self.shell);
        if let Some(tail) = self.tail {
            suicide::remove_feedback(tail.handle);
        }
    }

    fn step(&mut self, dt: f32, ignore: i32, angles: Vec3) -> RayStep {
        let mut delta = mul(self.velocity, dt);
        delta.z -= GRAVITY * dt * dt * 0.5;
        self.velocity.z -= GRAVITY * dt;
        let length = distance(delta, ZERO);
        if length == 0.0 {
            return RayStep::Moving;
        }
        let range_step = length.min(self.left);
        let end = add(self.at, mul(delta, range_step / length));
        match sweep(self.at, end, WORLD, ignore) {
            None => return RayStep::Gone,
            Some(Some((at, _))) => {
                // Sample from the open side of the collision. A wall stops
                // forward flight but cannot trigger the landing burst.
                let open = add(at, mul(delta, -0.25 / length));
                if self.velocity.z <= 0.0
                    && let Ok((Some(floor), false)) =
                        map_geometry::trace(add(open, Vec3 { z: 3.0, ..ZERO }), add(open, Vec3 { z: -3.0, ..ZERO }), WORLD, ignore)
                {
                    return RayStep::Landed(floor);
                }
                self.left -= distance(self.at, open);
                self.at = open;
                self.velocity.x = 0.0;
                self.velocity.y = 0.0;
                self.velocity.z = self.velocity.z.min(0.0);
            }
            Some(None) => {
                self.at = end;
                self.left -= range_step;
            }
        }
        if self.left > 0.0 && s2sdk::IsValidEntHandle(self.shell) {
            s2sdk::TeleportEntity(self.shell, &self.at, &angles, &ZERO);
            if let Some(tail) = self.tail.as_mut()
                && !tail.update_at(self.at)
            {
                suicide::remove_feedback(tail.handle);
                self.tail = None;
            }
            RayStep::Moving
        } else {
            RayStep::Gone
        }
    }
}

fn ice_landing(shot: Shot, at: Vec3, radius: f32, seconds: f32) {
    if !current(shot) {
        return;
    }
    crate::logging::emit!(
        Debug,
        "grenade",
        "grenade_launcher=ice_landed slot={} at={at:?} radius={radius}",
        shot.source.slot
    );
    start_ring(shot, at, radius);
    let source_team = s2sdk::GetClientTeam(shot.source.slot);
    let friendly_teams = super::super::shooting::teammates_are_friendly() != Ok(false);
    let above = add(at, Vec3 { z: 4.0, ..ZERO });
    for slot in 0..s2sdk::GetMaxClients() {
        let Some(target) = LivePlayer::resolve(slot).filter(|p| *p != shot.source) else {
            continue;
        };
        if friendly_teams && s2sdk::GetClientTeam(slot) == source_team {
            continue;
        }
        let feet = s2sdk::GetEntityAbsOrigin(target.pawn_handle);
        if distance(at, feet) <= radius
            && matches!(
                map_geometry::trace(above, add(feet, Vec3 { z: 32.0, ..ZERO }), WORLD, shot.source.pawn_handle),
                Ok((None, false))
            )
        {
            super::freeze(shot, target, seconds);
        }
    }
}

struct Ring {
    at: Vec3,
    radius: f32,
    start: f32,
    sides: Vec<Trail>,
}

impl Ring {
    fn update(&self, now: f32) -> bool {
        let Some((radius, alpha)) = ring_frame(self.radius, now - self.start) else {
            return false;
        };
        let point = |side: usize| {
            let angle = side as f32 * std::f32::consts::TAU / RING_SIDES as f32;
            Vec3 {
                x: self.at.x + radius * angle.cos(),
                y: self.at.y + radius * angle.sin(),
                z: self.at.z + 2.0,
            }
        };
        self.sides
            .iter()
            .enumerate()
            .all(|(i, side)| side.draw_segment(point(i), point((i + 1) % RING_SIDES), alpha))
    }

    fn remove(&self) {
        for side in &self.sides {
            suicide::remove_feedback(side.handle);
        }
    }
}

fn ring_frame(radius: f32, age: f32) -> Option<(f32, f32)> {
    let fade = ((age - RING_EXPAND - RING_HOLD) / RING_FADE).max(0.0);
    if fade >= 1.0 {
        return None;
    }
    let progress = (age / RING_EXPAND).clamp(0.0, 1.0);
    Some((radius * (0.08 + 0.92 * (1.0 - (1.0 - progress).powi(2))), 255.0 * (1.0 - fade)))
}

fn start_ring(shot: Shot, at: Vec3, radius: f32) {
    let mut ring = Ring {
        at,
        radius,
        start: s2sdk::GetGameTime(),
        sides: Vec::with_capacity(RING_SIDES),
    };
    for _ in 0..RING_SIDES {
        match Trail::create_at(at, Style::IceRing) {
            Ok(segment) => ring.sides.push(segment),
            Err(error) => {
                if let Some(handle) = error.handle {
                    suicide::remove_feedback(handle);
                }
                ring.remove();
                crate::logging::emit!(
                    Warn,
                    "grenade",
                    "grenade_launcher ice ring slot={} pawn={}: {}",
                    shot.source.slot,
                    shot.source.pawn_handle,
                    error.message
                );
                return;
            }
        }
    }
    if !ring.update(ring.start) {
        ring.remove();
        return;
    }
    let mut state = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(runtime) = state
        .as_mut()
        .filter(|r| callbacks_active() && r.combat_life_current(shot.task, shot.source))
    {
        if runtime.diagnostics() {
            crate::logging::emit!(
                Debug,
                "grenade",
                "grenade_launcher=ice_ring slot={} at={at:?} radius={radius} segments={RING_SIDES}",
                shot.source.slot
            );
        }
        runtime.launcher_flights.rings.push(ring);
    } else {
        drop(state);
        ring.remove();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_expands_to_the_configured_radius_then_fades_once() {
        for radius in [64.0, 145.0, 220.0] {
            assert!(ring_frame(radius, 0.0).unwrap().0 < ring_frame(radius, 0.1).unwrap().0);
            assert_eq!(ring_frame(radius, RING_EXPAND), Some((radius, 255.0)));
            let late = ring_frame(radius, RING_EXPAND + RING_HOLD + 0.05).unwrap();
            assert_eq!(late.0, radius);
            assert!(late.1 < 255.0);
            assert!(ring_frame(radius, RING_EXPAND + RING_HOLD + RING_FADE + 0.01).is_none());
        }
    }
}
