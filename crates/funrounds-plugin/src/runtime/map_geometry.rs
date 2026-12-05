// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::s2sdk;
use plugify::{Str, Vec3};

// Source SDK MASK_SOLID_BRUSHONLY: SOLID, WINDOW and PASS_BULLETS, not PLAYER/NPC.
pub(super) const GROUND_MASK: i32 = (1 << 0) | (1 << 12) | (1 << 13);

pub(super) struct Bounds {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

pub(super) fn trigger_bounds(handle: i32) -> Option<Bounds> {
    let entity = s2sdk::EntHandleToEntPointer(handle);
    if entity == 0 || s2sdk::GetEntSchema2(entity, &Str::from_str("CBaseTrigger"), &Str::from_str("m_bDisabled"), 0) != 0 {
        return None;
    }
    let collision = s2sdk::GetEntSchema2(entity, &Str::from_str("CBaseEntity"), &Str::from_str("m_pCollision"), 0) as usize;
    if collision == 0 {
        return None;
    }
    let origin: [f32; 3] = s2sdk::GetEntityAbsOrigin(handle).into();
    let class = Str::from_str("CCollisionProperty");
    let mins: [f32; 3] = s2sdk::GetEntSchemaVector3D2(collision, &class, &Str::from_str("m_vecMins"), 0).into();
    let maxs: [f32; 3] = s2sdk::GetEntSchemaVector3D2(collision, &class, &Str::from_str("m_vecMaxs"), 0).into();
    if (0..3).any(|axis| !mins[axis].is_finite() || !maxs[axis].is_finite() || !origin[axis].is_finite() || mins[axis] >= maxs[axis]) {
        return None;
    }
    let min = std::array::from_fn(|axis| origin[axis] + mins[axis]);
    let max = std::array::from_fn(|axis| origin[axis] + maxs[axis]);
    Some(Bounds { min, max })
}

pub(super) fn enabled_spawns(class: &str) -> impl Iterator<Item = (i32, [f32; 3])> {
    handles(class).into_iter().filter_map(|handle| {
        let entity = s2sdk::EntHandleToEntPointer(handle);
        (entity != 0 && s2sdk::GetEntSchema2(entity, &Str::from_str("SpawnPoint"), &Str::from_str("m_bEnabled"), 0) != 0)
            .then(|| (handle, s2sdk::GetEntityAbsOrigin(handle).into()))
    })
}

pub(super) fn handles(class: &str) -> Vec<i32> {
    let class = Str::from_str(class);
    let mut found = Vec::new();
    let mut cursor = -1;
    loop {
        let handle = s2sdk::FindEntityByClassname(cursor, &class);
        if handle == -1 || !s2sdk::IsValidEntHandle(handle) || found.contains(&handle) {
            return found;
        }
        found.push(handle);
        cursor = handle;
    }
}

pub(super) fn trace(start: Vec3, end: Vec3, mask: i32, ignore: i32) -> Result<(Option<Vec3>, bool), String> {
    let mut end_position = Vec3::from([f32::NAN; 3]);
    let mut fraction = f64::NAN;
    let mut hit = false;
    let mut entity = -1;
    let mut start_solid = false;
    let _ = s2sdk::TraceLine(
        &start,
        &end,
        mask,
        ignore,
        &mut end_position,
        &mut fraction,
        &mut hit,
        &mut entity,
        &mut start_solid,
    );
    if !fraction.is_finite() || !(0.0..=1.0).contains(&fraction) || ![end_position.x, end_position.y, end_position.z].iter().all(|v| v.is_finite()) {
        return Err("map ground trace returned invalid output".into());
    }
    Ok((hit.then_some(end_position), start_solid))
}
