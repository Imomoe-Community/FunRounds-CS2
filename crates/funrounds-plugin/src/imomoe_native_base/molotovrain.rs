// Generated from imomoe_native_base.pplugin (group: molotovrain)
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

/// Returns true only for a tracked force-self rain inferno and its exact original thrower pawn.
///
/// # Arguments
/// * `inflictor` - (int32)
/// * `victimPawn` - (int32)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn ShouldBypassSelfDamageForRain(inflictor: i32, victimPawn: i32) -> bool {
    unsafe {
        __imomoe_native_base_ShouldBypassSelfDamageForRain.expect("ShouldBypassSelfDamageForRain function was not found")(inflictor, victimPawn)
    }
}
pub type _ShouldBypassSelfDamageForRain = unsafe extern "C" fn(i32, i32) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_ShouldBypassSelfDamageForRain: Option<_ShouldBypassSelfDamageForRain> = None;

/// Discards tracked rain projectile and inferno associations on the game thread.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn ClearMolotovRainTracking() {
    unsafe { __imomoe_native_base_ClearMolotovRainTracking.expect("ClearMolotovRainTracking function was not found")() }
}
pub type _ClearMolotovRainTracking = unsafe extern "C" fn();
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_ClearMolotovRainTracking: Option<_ClearMolotovRainTracking> = None;
