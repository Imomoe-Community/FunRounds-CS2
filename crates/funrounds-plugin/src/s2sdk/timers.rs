// Generated from s2sdk.pplugin (group: timers)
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

/// Returns the number of seconds in between game server ticks.
///
/// # Returns - (double):
/// The tick interval value.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn GetTickInterval() -> f64 {
    unsafe { __s2sdk_GetTickInterval.expect("GetTickInterval function was not found")() }
}
pub type _GetTickInterval = unsafe extern "C" fn() -> f64;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __s2sdk_GetTickInterval: Option<_GetTickInterval> = None;
