// Generated from imomoe_native_base.pplugin (group: teamflash)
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

/// Reports whether the native team flash protection hook and its inputs are available.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasTeamFlashProtectionSupport() -> bool {
    unsafe { __imomoe_native_base_HasTeamFlashProtectionSupport.expect("HasTeamFlashProtectionSupport function was not found")() }
}
pub type _HasTeamFlashProtectionSupport = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasTeamFlashProtectionSupport: Option<_HasTeamFlashProtectionSupport> = None;

/// Enables teammate flash protection or confirms that its native hook and listeners have detached.
///
/// # Arguments
/// * `active` - (bool)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetTeamFlashProtection(active: bool) -> bool {
    unsafe { __imomoe_native_base_SetTeamFlashProtection.expect("SetTeamFlashProtection function was not found")(active) }
}
pub type _SetTeamFlashProtection = unsafe extern "C" fn(bool) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetTeamFlashProtection: Option<_SetTeamFlashProtection> = None;
