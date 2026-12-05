// Generated from imomoe_native_base.pplugin (group: worlditems)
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

/// On the game thread, resolves the native ownerless item factory, optionally with the HE ground-ammo initializer.
///
/// # Arguments
/// * `withGrenadeAmmo` - (bool)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasWorldItemFactorySupport(withGrenadeAmmo: bool) -> bool {
    unsafe { __imomoe_native_base_HasWorldItemFactorySupport.expect("HasWorldItemFactorySupport function was not found")(withGrenadeAmmo) }
}
pub type _HasWorldItemFactorySupport = unsafe extern "C" fn(bool) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasWorldItemFactorySupport: Option<_HasWorldItemFactorySupport> = None;

/// Creates an ownerless knife, or with the ammo flag an HE with stock pickup ammo. Returns the complete handle, or -1.
///
/// # Arguments
/// * `definition` - (uint16)
/// * `position` - (vec3)
/// * `primeGrenadeAmmo` - (bool)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn CreateWorldItem(definition: u16, position: &Vec3, primeGrenadeAmmo: bool) -> i32 {
    unsafe { __imomoe_native_base_CreateWorldItem.expect("CreateWorldItem function was not found")(definition, position, primeGrenadeAmmo) }
}
pub type _CreateWorldItem = unsafe extern "C" fn(u16, &Vec3, bool) -> i32;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_CreateWorldItem: Option<_CreateWorldItem> = None;
