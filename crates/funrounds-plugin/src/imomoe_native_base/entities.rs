// Generated from imomoe_native_base.pplugin (group: entities)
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

/// Reports whether the Touch vtable offset is available in the native gamedata.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn IsEntityTouchPreHookAvailable() -> bool {
    unsafe { __imomoe_native_base_IsEntityTouchPreHookAvailable.expect("IsEntityTouchPreHookAvailable function was not found")() }
}
pub type _IsEntityTouchPreHookAvailable = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_IsEntityTouchPreHookAvailable: Option<_IsEntityTouchPreHookAvailable> = None;

/// Subscribes this callback to the entity's current Touch implementation. Other callbacks may share the detour; any nonzero callback result suppresses the original Touch.
///
/// # Arguments
/// * `entityHandle` - (int32)
/// * `callback` - (function)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HookEntityTouchPre(entityHandle: i32, callback: EntityTouchPreCallback) -> bool {
    unsafe { __imomoe_native_base_HookEntityTouchPre.expect("HookEntityTouchPre function was not found")(entityHandle, callback) }
}
pub type _HookEntityTouchPre = unsafe extern "C" fn(i32, EntityTouchPreCallback) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HookEntityTouchPre: Option<_HookEntityTouchPre> = None;

/// Removes only this callback from its Touch subscriptions. A detour remains while another callback uses it; false means an own final-hook detach must be retried.
///
/// # Arguments
/// * `callback` - (function)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn UnhookEntityTouchPre(callback: EntityTouchPreCallback) -> bool {
    unsafe { __imomoe_native_base_UnhookEntityTouchPre.expect("UnhookEntityTouchPre function was not found")(callback) }
}
pub type _UnhookEntityTouchPre = unsafe extern "C" fn(EntityTouchPreCallback) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_UnhookEntityTouchPre: Option<_UnhookEntityTouchPre> = None;

/// Sets both collision-group fields to the standard default and notifies collision rules.
///
/// # Arguments
/// * `entityHandle` - (int32)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetEntityDefaultCollisionGroup(entityHandle: i32) {
    unsafe { __imomoe_native_base_SetEntityDefaultCollisionGroup.expect("SetEntityDefaultCollisionGroup function was not found")(entityHandle) }
}
pub type _SetEntityDefaultCollisionGroup = unsafe extern "C" fn(i32);
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetEntityDefaultCollisionGroup: Option<_SetEntityDefaultCollisionGroup> = None;
