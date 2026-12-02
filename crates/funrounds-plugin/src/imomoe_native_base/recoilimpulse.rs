// Generated from imomoe_native_base.pplugin (group: recoilimpulse)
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
pub fn HasRecoilImpulseSupport() -> bool {
    unsafe { __imomoe_native_base_HasRecoilImpulseSupport.expect("HasRecoilImpulseSupport function was not found")() }
}
pub type _HasRecoilImpulseSupport = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasRecoilImpulseSupport: Option<_HasRecoilImpulseSupport> = None;

/// # Arguments
/// * `enabled` - (bool)
/// * `callback` - (function)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetRecoilImpulseCallback(enabled: bool, callback: RecoilImpulseFactor) -> bool {
    unsafe { __imomoe_native_base_SetRecoilImpulseCallback.expect("SetRecoilImpulseCallback function was not found")(enabled, callback) }
}
pub type _SetRecoilImpulseCallback = unsafe extern "C" fn(bool, RecoilImpulseFactor) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetRecoilImpulseCallback: Option<_SetRecoilImpulseCallback> = None;
