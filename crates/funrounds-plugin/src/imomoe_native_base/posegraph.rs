// Generated from imomoe_native_base.pplugin (group: posegraph)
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

/// On the game thread, suppresses outgoing passive movement sound events from the exact player pawn to all recipients. Release by full handle even after the pawn is gone. Other sound event hashes are unchanged.
///
/// # Arguments
/// * `pawnHandle` - (int32)
/// * `suppress` - (bool)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetPlayerFootstepsSuppressed(pawnHandle: i32, suppress: bool) -> bool {
    unsafe { __imomoe_native_base_SetPlayerFootstepsSuppressed.expect("SetPlayerFootstepsSuppressed function was not found")(pawnHandle, suppress) }
}
pub type _SetPlayerFootstepsSuppressed = unsafe extern "C" fn(i32, bool) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetPlayerFootstepsSuppressed: Option<_SetPlayerFootstepsSuppressed> = None;

/// On the game thread, reports whether the chicken presentation graph parameter boundary is available.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasPoseGraphSupport() -> bool {
    unsafe { __imomoe_native_base_HasPoseGraphSupport.expect("HasPoseGraphSupport function was not found")() }
}
pub type _HasPoseGraphSupport = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasPoseGraphSupport: Option<_HasPoseGraphSupport> = None;

/// Sets the action symbol on a live AnimGraph2 prop_dynamic using the chicken model. Actions: idle 0, walk 1, run 2, glide 3, tucked airborne 4.
///
/// # Arguments
/// * `propHandle` - (int32)
/// * `action` - (uint8)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetPoseGraphAction(propHandle: i32, action: u8) -> bool {
    unsafe { __imomoe_native_base_SetPoseGraphAction.expect("SetPoseGraphAction function was not found")(propHandle, action) }
}
pub type _SetPoseGraphAction = unsafe extern "C" fn(i32, u8) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetPoseGraphAction: Option<_SetPoseGraphAction> = None;
