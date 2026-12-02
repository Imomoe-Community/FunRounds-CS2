// Generated from imomoe_native_base.pplugin (group: playerfreeze)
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

/// Reports whether the engine movement freeze boundaries and exact actor identity are available.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasPlayerFreezeMovementSupport() -> bool {
    unsafe { __imomoe_native_base_HasPlayerFreezeMovementSupport.expect("HasPlayerFreezeMovementSupport function was not found")() }
}
pub type _HasPlayerFreezeMovementSupport = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasPlayerFreezeMovementSupport: Option<_HasPlayerFreezeMovementSupport> = None;

/// Installs or removes a current-pawn eligibility callback for movement during round freeze.
///
/// # Arguments
/// * `active` - (bool)
/// * `eligibility` - (function)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetPlayerFreezeMovement(active: bool, eligibility: PlayerMovementEligibility) -> bool {
    unsafe { __imomoe_native_base_SetPlayerFreezeMovement.expect("SetPlayerFreezeMovement function was not found")(active, eligibility) }
}
pub type _SetPlayerFreezeMovement = unsafe extern "C" fn(bool, PlayerMovementEligibility) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetPlayerFreezeMovement: Option<_SetPlayerFreezeMovement> = None;

/// Reports whether both native jump evaluators and the automatic jump setting read are available.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasPlayerAutoJumpSupport() -> bool {
    unsafe { __imomoe_native_base_HasPlayerAutoJumpSupport.expect("HasPlayerAutoJumpSupport function was not found")() }
}
pub type _HasPlayerAutoJumpSupport = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasPlayerAutoJumpSupport: Option<_HasPlayerAutoJumpSupport> = None;

/// Installs or removes a current-pawn callback granting the native held-jump rule.
///
/// # Arguments
/// * `active` - (bool)
/// * `eligibility` - (function)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetPlayerAutoJump(active: bool, eligibility: PlayerMovementEligibility) -> bool {
    unsafe { __imomoe_native_base_SetPlayerAutoJump.expect("SetPlayerAutoJump function was not found")(active, eligibility) }
}
pub type _SetPlayerAutoJump = unsafe extern "C" fn(bool, PlayerMovementEligibility) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetPlayerAutoJump: Option<_SetPlayerAutoJump> = None;
