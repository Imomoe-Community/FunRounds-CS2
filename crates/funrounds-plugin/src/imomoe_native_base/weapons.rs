// Generated from imomoe_native_base.pplugin (group: weapons)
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

/// Registers one game-thread callback at the end of native player command simulation, while the matching controller command remains installed.
///
/// # Arguments
/// * `enabled` - (bool)
/// * `callback` - (function)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetNativeWeaponCommandCallback(enabled: bool, callback: NativeWeaponCommandCallback) -> bool {
    unsafe { __imomoe_native_base_SetNativeWeaponCommandCallback.expect("SetNativeWeaponCommandCallback function was not found")(enabled, callback) }
}
pub type _SetNativeWeaponCommandCallback = unsafe extern "C" fn(bool, NativeWeaponCommandCallback) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetNativeWeaponCommandCallback: Option<_SetNativeWeaponCommandCallback> = None;

/// Whether the shared native stock-weapon firing path is available.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasNativeWeaponShotSupport() -> bool {
    unsafe { __imomoe_native_base_HasNativeWeaponShotSupport.expect("HasNativeWeaponShotSupport function was not found")() }
}
pub type _HasNativeWeaponShotSupport = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasNativeWeaponShotSupport: Option<_HasNativeWeaponShotSupport> = None;

/// Issues one native shot from a live player using a stock hitscan weapon profile without equipping it. Only valid within that pawn's native weapon command callback. True means the temporary source spent a cartridge.
///
/// # Arguments
/// * `shooterPawn` - (int32): Complete handle of the live firing pawn.
/// * `weaponDefinition` - (uint16): Stock economy item definition selected by the caller.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn FireNativeWeaponShot(shooterPawn: i32, weaponDefinition: u16) -> bool {
    unsafe { __imomoe_native_base_FireNativeWeaponShot.expect("FireNativeWeaponShot function was not found")(shooterPawn, weaponDefinition) }
}
pub type _FireNativeWeaponShot = unsafe extern "C" fn(i32, u16) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_FireNativeWeaponShot: Option<_FireNativeWeaponShot> = None;
