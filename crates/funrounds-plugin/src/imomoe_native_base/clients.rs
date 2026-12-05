// Generated from imomoe_native_base.pplugin (group: clients)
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

/// On the game thread, performs a full engine respawn for the slot, including a live player. Does nothing if the player pawn cannot be safely owned by the controller.
///
/// # Arguments
/// * `playerSlot` - (int32)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn ForceRespawnClient(playerSlot: i32) {
    unsafe { __imomoe_native_base_ForceRespawnClient.expect("ForceRespawnClient function was not found")(playerSlot) }
}
pub type _ForceRespawnClient = unsafe extern "C" fn(i32);
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_ForceRespawnClient: Option<_ForceRespawnClient> = None;

/// On the game thread, sends the native view-angle change to one complete player pawn handle. True means the native call was issued, not that the client has displayed it.
///
/// # Arguments
/// * `pawnHandle` - (int32)
/// * `viewAngles` - (vec3)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SnapPlayerViewAngles(pawnHandle: i32, viewAngles: &Vec3) -> bool {
    unsafe { __imomoe_native_base_SnapPlayerViewAngles.expect("SnapPlayerViewAngles function was not found")(pawnHandle, viewAngles) }
}
pub type _SnapPlayerViewAngles = unsafe extern "C" fn(i32, &Vec3) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SnapPlayerViewAngles: Option<_SnapPlayerViewAngles> = None;

/// Returns the current engine userid, or -1 for a disconnected or invalid slot.
///
/// # Arguments
/// * `playerSlot` - (int32)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn GetClientUserID(playerSlot: i32) -> i32 {
    unsafe { __imomoe_native_base_GetClientUserID.expect("GetClientUserID function was not found")(playerSlot) }
}
pub type _GetClientUserID = unsafe extern "C" fn(i32) -> i32;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_GetClientUserID: Option<_GetClientUserID> = None;
