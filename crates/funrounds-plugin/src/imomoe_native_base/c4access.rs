// Generated from imomoe_native_base.pplugin (group: c4access)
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

/// Resolves the native C4 factory, selector and defuse-start admission sites.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasC4DefuseAccessSupport() -> bool {
    unsafe { __imomoe_native_base_HasC4DefuseAccessSupport.expect("HasC4DefuseAccessSupport function was not found")() }
}
pub type _HasC4DefuseAccessSupport = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasC4DefuseAccessSupport: Option<_HasC4DefuseAccessSupport> = None;

/// Resolves the common native C4 plant entry used by USE and attack.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasC4PlantBlockSupport() -> bool {
    unsafe { __imomoe_native_base_HasC4PlantBlockSupport.expect("HasC4PlantBlockSupport function was not found")() }
}
pub type _HasC4PlantBlockSupport = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasC4PlantBlockSupport: Option<_HasC4PlantBlockSupport> = None;

/// Enables or restores game-thread C4 defuse admission by the team at plant time.
///
/// # Arguments
/// * `enabled` - (bool)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetC4DefuseAccess(enabled: bool) -> bool {
    unsafe { __imomoe_native_base_SetC4DefuseAccess.expect("SetC4DefuseAccess function was not found")(enabled) }
}
pub type _SetC4DefuseAccess = unsafe extern "C" fn(bool) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetC4DefuseAccess: Option<_SetC4DefuseAccess> = None;

/// Blocks or restores native C4 planting without changing C4 inventory or custom actions.
///
/// # Arguments
/// * `blocked` - (bool)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetC4PlantBlocked(blocked: bool) -> bool {
    unsafe { __imomoe_native_base_SetC4PlantBlocked.expect("SetC4PlantBlocked function was not found")(blocked) }
}
pub type _SetC4PlantBlocked = unsafe extern "C" fn(bool) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetC4PlantBlocked: Option<_SetC4PlantBlocked> = None;
