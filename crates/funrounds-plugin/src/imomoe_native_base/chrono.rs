// Generated from imomoe_native_base.pplugin (group: chrono)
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
pub fn HasChronoAttackSupport() -> bool {
    unsafe { __imomoe_native_base_HasChronoAttackSupport.expect("HasChronoAttackSupport function was not found")() }
}
pub type _HasChronoAttackSupport = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasChronoAttackSupport: Option<_HasChronoAttackSupport> = None;

/// # Arguments
/// * `enabled` - (bool)
/// * `callback` - (function)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetChronoAttackCallback(enabled: bool, callback: ChronoAttackCallback) -> bool {
    unsafe { __imomoe_native_base_SetChronoAttackCallback.expect("SetChronoAttackCallback function was not found")(enabled, callback) }
}
pub type _SetChronoAttackCallback = unsafe extern "C" fn(bool, ChronoAttackCallback) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetChronoAttackCallback: Option<_SetChronoAttackCallback> = None;
