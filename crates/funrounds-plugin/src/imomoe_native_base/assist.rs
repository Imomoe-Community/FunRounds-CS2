// Generated from imomoe_native_base.pplugin (group: assist)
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

/// Reports whether CNavPhysicsInterface eye-line target tracing is available.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasEyeTargetTraceSupport() -> bool {
    unsafe { __imomoe_native_base_HasEyeTargetTraceSupport.expect("HasEyeTargetTraceSupport function was not found")() }
}
pub type _HasEyeTargetTraceSupport = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasEyeTargetTraceSupport: Option<_HasEyeTargetTraceSupport> = None;

/// Traces a MASK_SHOT eye line ignoring one optional pawn handle, returning first non-solid hit entity handle, hitgroup and fraction.
///
/// # Arguments
/// * `ignorePawnHandle` - (int32)
/// * `start` - (vec3)
/// * `end` - (vec3)
/// * `outHitHandle` - (int32&)
/// * `outHitGroup` - (int32&)
/// * `outFraction` - (float&)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn TraceEyeTarget(ignorePawnHandle: i32, start: &Vec3, end: &Vec3, outHitHandle: &mut i32, outHitGroup: &mut i32, outFraction: &mut f32) -> bool {
    unsafe {
        __imomoe_native_base_TraceEyeTarget.expect("TraceEyeTarget function was not found")(
            ignorePawnHandle,
            start,
            end,
            outHitHandle,
            outHitGroup,
            outFraction,
        )
    }
}
pub type _TraceEyeTarget = unsafe extern "C" fn(i32, &Vec3, &Vec3, &mut i32, &mut i32, &mut f32) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_TraceEyeTarget: Option<_TraceEyeTarget> = None;

/// Reports whether the native volumetric smoke density line query is available.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasSmokeLineOfSightSupport() -> bool {
    unsafe { __imomoe_native_base_HasSmokeLineOfSightSupport.expect("HasSmokeLineOfSightSupport function was not found")() }
}
pub type _HasSmokeLineOfSightSupport = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasSmokeLineOfSightSupport: Option<_HasSmokeLineOfSightSupport> = None;

/// Returns true if volumetric smoke blocks line of sight between from and to (fails closed when unsupported or invalid).
///
/// # Arguments
/// * `from` - (vec3)
/// * `to` - (vec3)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn IsLineBlockedBySmoke(from: &Vec3, to: &Vec3) -> bool {
    unsafe { __imomoe_native_base_IsLineBlockedBySmoke.expect("IsLineBlockedBySmoke function was not found")(from, to) }
}
pub type _IsLineBlockedBySmoke = unsafe extern "C" fn(&Vec3, &Vec3) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_IsLineBlockedBySmoke: Option<_IsLineBlockedBySmoke> = None;

/// Reports whether the RunPlayerCommand pre assist callback bridge is available.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasCommandAssistSupport() -> bool {
    unsafe { __imomoe_native_base_HasCommandAssistSupport.expect("HasCommandAssistSupport function was not found")() }
}
pub type _HasCommandAssistSupport = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasCommandAssistSupport: Option<_HasCommandAssistSupport> = None;

/// Registers a game-thread callback during RunPlayerCommand Pre after AttackPolicies suppression; returns action flags.
///
/// # Arguments
/// * `enabled` - (bool)
/// * `callback` - (function)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetCommandAssistCallback(enabled: bool, callback: CommandAssistCallback) -> bool {
    unsafe { __imomoe_native_base_SetCommandAssistCallback.expect("SetCommandAssistCallback function was not found")(enabled, callback) }
}
pub type _SetCommandAssistCallback = unsafe extern "C" fn(bool, CommandAssistCallback) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetCommandAssistCallback: Option<_SetCommandAssistCallback> = None;
