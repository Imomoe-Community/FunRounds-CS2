// Generated from imomoe_native_base.pplugin (group: posemove)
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

/// Reports whether the normal ground and air movement substep and current-pawn identity schema are available.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasPoseMoveSupport() -> bool {
    unsafe { __imomoe_native_base_HasPoseMoveSupport.expect("HasPoseMoveSupport function was not found")() }
}
pub type _HasPoseMoveSupport = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasPoseMoveSupport: Option<_HasPoseMoveSupport> = None;

/// Attaches or detaches the current-pawn substep input callback. Command axes are temporary; native physics integrates the returned vertical velocity.
///
/// # Arguments
/// * `active` - (bool)
/// * `assist` - (function)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetPoseMoveAssist(active: bool, assist: PoseMoveAssist) -> bool {
    unsafe { __imomoe_native_base_SetPoseMoveAssist.expect("SetPoseMoveAssist function was not found")(active, assist) }
}
pub type _SetPoseMoveAssist = unsafe extern "C" fn(bool, PoseMoveAssist) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetPoseMoveAssist: Option<_SetPoseMoveAssist> = None;

/// Reports whether the movement substep and ground-entity handle schema are available.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasPlayerGroundSupport() -> bool {
    unsafe { __imomoe_native_base_HasPlayerGroundSupport.expect("HasPlayerGroundSupport function was not found")() }
}
pub type _HasPlayerGroundSupport = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasPlayerGroundSupport: Option<_HasPlayerGroundSupport> = None;

/// Replaces support from a different current living player with the current world entity after the engine movement substep.
///
/// # Arguments
/// * `active` - (bool)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetPlayerGroundSupport(active: bool) -> bool {
    unsafe { __imomoe_native_base_SetPlayerGroundSupport.expect("SetPlayerGroundSupport function was not found")(active) }
}
pub type _SetPlayerGroundSupport = unsafe extern "C" fn(bool) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetPlayerGroundSupport: Option<_SetPlayerGroundSupport> = None;
