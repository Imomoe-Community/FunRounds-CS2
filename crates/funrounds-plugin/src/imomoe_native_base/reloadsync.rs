// Generated from imomoe_native_base.pplugin (group: reloadsync)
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

/// Checks the native weapon dispatcher and required event/schema imports without activating synchronization.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasReloadSyncSupport() -> bool {
    unsafe { __imomoe_native_base_HasReloadSyncSupport.expect("HasReloadSyncSupport function was not found")() }
}
pub type _HasReloadSyncSupport = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasReloadSyncSupport: Option<_HasReloadSyncSupport> = None;

/// Checks the native full-magazine capacity comparisons without installing hooks.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasFullMagazineReloadSupport() -> bool {
    unsafe { __imomoe_native_base_HasFullMagazineReloadSupport.expect("HasFullMagazineReloadSupport function was not found")() }
}
pub type _HasFullMagazineReloadSupport = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasFullMagazineReloadSupport: Option<_HasFullMagazineReloadSupport> = None;

/// Updates reload policy on the game thread: 0 failed, 1 settled, 2 accepted native transfers still draining. Immediate OFF detaches for shutdown without waiting.
///
/// # Arguments
/// * `synchronize` - (bool)
/// * `allowFullMagazine` - (bool)
/// * `immediate` - (bool)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn UpdateReloadPolicy(synchronize: bool, allowFullMagazine: bool, immediate: bool) -> i32 {
    unsafe { __imomoe_native_base_UpdateReloadPolicy.expect("UpdateReloadPolicy function was not found")(synchronize, allowFullMagazine, immediate) }
}
pub type _UpdateReloadPolicy = unsafe extern "C" fn(bool, bool, bool) -> i32;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_UpdateReloadPolicy: Option<_UpdateReloadPolicy> = None;
