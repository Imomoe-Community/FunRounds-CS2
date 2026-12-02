// Generated from imomoe_native_base.pplugin (group: targetattack)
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

#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasTargetAttackSupport() -> bool {
    unsafe { __imomoe_native_base_HasTargetAttackSupport.expect("HasTargetAttackSupport function was not found")() }
}
pub type _HasTargetAttackSupport = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasTargetAttackSupport: Option<_HasTargetAttackSupport> = None;

/// # Arguments
/// * `enabled` - (bool)
/// * `callback` - (function)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetTargetAttackCallback(enabled: bool, callback: TargetAttackCallback) -> bool {
    unsafe { __imomoe_native_base_SetTargetAttackCallback.expect("SetTargetAttackCallback function was not found")(enabled, callback) }
}
pub type _SetTargetAttackCallback = unsafe extern "C" fn(bool, TargetAttackCallback) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetTargetAttackCallback: Option<_SetTargetAttackCallback> = None;

#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasAttackInputFilterSupport() -> bool {
    unsafe { __imomoe_native_base_HasAttackInputFilterSupport.expect("HasAttackInputFilterSupport function was not found")() }
}
pub type _HasAttackInputFilterSupport = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasAttackInputFilterSupport: Option<_HasAttackInputFilterSupport> = None;

/// Registers a game-thread callback before player command simulation. Its primary and secondary suppression bits are combined with the legacy target attack policy.
///
/// # Arguments
/// * `enabled` - (bool)
/// * `callback` - (function)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetAttackInputFilterCallback(enabled: bool, callback: AttackInputFilterCallback) -> bool {
    unsafe { __imomoe_native_base_SetAttackInputFilterCallback.expect("SetAttackInputFilterCallback function was not found")(enabled, callback) }
}
pub type _SetAttackInputFilterCallback = unsafe extern "C" fn(bool, AttackInputFilterCallback) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetAttackInputFilterCallback: Option<_SetAttackInputFilterCallback> = None;
