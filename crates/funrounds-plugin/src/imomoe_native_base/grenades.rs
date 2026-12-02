// Generated from imomoe_native_base.pplugin (group: grenades)
// SPDX-License-Identifier: AGPL-3.0-or-later

#[allow(unused_imports)]
use super::aliases::*;
#[allow(unused_imports)]
use super::delegates::*;
#[allow(unused_imports)]
use super::enums::*;
#[allow(unused_imports)]
use plugify::{Arr, Mat4x4, Str, Var, Vec2, Vec3, Vec4, scope};
#[allow(unused_imports)]
use std::sync::RwLock;

/// Checks one projectile factory: smoke (1), Molotov (2), incendiary (3), HE (4), flashbang (5), or decoy (6). Rain self-damage requires Molotov or incendiary support with exact inferno lineage.
///
/// # Arguments
/// * `kind` - (int32)
/// * `forceRainSelfDamage` - (bool)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn CanCreateGrenadeProjectile(kind: i32, forceRainSelfDamage: bool) -> bool {
    unsafe { __imomoe_native_base_CanCreateGrenadeProjectile.expect("CanCreateGrenadeProjectile function was not found")(kind, forceRainSelfDamage) }
}
pub type _CanCreateGrenadeProjectile = unsafe extern "C" fn(i32, bool) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_CanCreateGrenadeProjectile: Option<_CanCreateGrenadeProjectile> = None;

/// Spawns any of the six native grenade kinds on the game thread. Velocity is in units per second. Use a complete pawn handle for player attribution or -1 for world attribution. Rain self-damage is opt-in and requires a pawn-attributed Molotov or incendiary. Returns a complete entity handle or -1.
///
/// # Arguments
/// * `kind` - (int32)
/// * `position` - (vec3)
/// * `velocity` - (vec3)
/// * `throwerPawn` - (int32)
/// * `forceRainSelfDamage` - (bool)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn CreateGrenadeProjectile(kind: i32, position: &Vec3, velocity: &Vec3, throwerPawn: i32, forceRainSelfDamage: bool) -> i32 {
    unsafe {
        __imomoe_native_base_CreateGrenadeProjectile.expect("CreateGrenadeProjectile function was not found")(
            kind,
            position,
            velocity,
            throwerPawn,
            forceRainSelfDamage,
        )
    }
}
pub type _CreateGrenadeProjectile = unsafe extern "C" fn(i32, &Vec3, &Vec3, i32, bool) -> i32;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_CreateGrenadeProjectile: Option<_CreateGrenadeProjectile> = None;

/// On the game thread, checks kind 1 smoke, 2 Molotov, 3 incendiary, 4 HE, 5 flash, or 6 decoy independently and installs an owned pre-hook that claims natural Detonate entry for complete projectile handles.
///
/// # Arguments
/// * `kind` - (int32)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasGrenadeDetonateSupport(kind: i32) -> bool {
    unsafe { __imomoe_native_base_HasGrenadeDetonateSupport.expect("HasGrenadeDetonateSupport function was not found")(kind) }
}
pub type _HasGrenadeDetonateSupport = unsafe extern "C" fn(i32) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasGrenadeDetonateSupport: Option<_HasGrenadeDetonateSupport> = None;

/// On the game thread, checks kind 1 smoke, 2 Molotov, 3 incendiary, 4 HE, 5 flash, or 6 decoy independently. Returns 1 when any Detonate entry claimed this exact full handle or its non-sentinel projectile has disappeared, 0 for a valid matching projectile not yet claimed, and -1 when support, kind, identity, or state resolution fails. It never changes projectile physics or calls Detonate.
///
/// # Arguments
/// * `projectileHandle` - (int32)
/// * `kind` - (int32)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn GetGrenadeDetonationState(projectileHandle: i32, kind: i32) -> i32 {
    unsafe { __imomoe_native_base_GetGrenadeDetonationState.expect("GetGrenadeDetonationState function was not found")(projectileHandle, kind) }
}
pub type _GetGrenadeDetonationState = unsafe extern "C" fn(i32, i32) -> i32;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_GetGrenadeDetonationState: Option<_GetGrenadeDetonationState> = None;

/// On the game thread, requests native Detonate for an exact full handle after caller-side provenance, managed-projectile exclusion, and proximity checks. Returns 1 when submitted, 0 when natural or earlier Detonate was already claimed or the non-sentinel handle normally disappeared, and -1 on support, identity, or submission failure.
///
/// # Arguments
/// * `projectileHandle` - (int32)
/// * `kind` - (int32)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn DetonateGrenade(projectileHandle: i32, kind: i32) -> i32 {
    unsafe { __imomoe_native_base_DetonateGrenade.expect("DetonateGrenade function was not found")(projectileHandle, kind) }
}
pub type _DetonateGrenade = unsafe extern "C" fn(i32, i32) -> i32;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_DetonateGrenade: Option<_DetonateGrenade> = None;

/// On the game thread, holds native smoke activation, fire ignition or decoy activation for one matching full handle. Operation 1 holds, 0 releases and replays an intercepted request, and 2 discards the hold before dud removal.
///
/// # Arguments
/// * `projectileHandle` - (int32)
/// * `kind` - (int32)
/// * `operation` - (int32)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetGrenadeDetonationHold(projectileHandle: i32, kind: i32, operation: i32) -> bool {
    unsafe {
        __imomoe_native_base_SetGrenadeDetonationHold.expect("SetGrenadeDetonationHold function was not found")(projectileHandle, kind, operation)
    }
}
pub type _SetGrenadeDetonationHold = unsafe extern "C" fn(i32, i32, i32) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetGrenadeDetonationHold: Option<_SetGrenadeDetonationHold> = None;

/// Creates the exact stock ownerless grenade item with pickup ammo, using the typed grenade kind. Returns its complete handle, or -1 if creation failed.
///
/// # Arguments
/// * `kind` - (int32)
/// * `position` - (vec3)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn CreateGrenadeDud(kind: i32, position: &Vec3) -> i32 {
    unsafe { __imomoe_native_base_CreateGrenadeDud.expect("CreateGrenadeDud function was not found")(kind, position) }
}
pub type _CreateGrenadeDud = unsafe extern "C" fn(i32, &Vec3) -> i32;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_CreateGrenadeDud: Option<_CreateGrenadeDud> = None;
