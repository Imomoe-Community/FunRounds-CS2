// Generated from imomoe_native_base.pplugin (group: privatevolume)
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

/// On the game thread, protect one post_processing_volume by full handle. Use slot -1 before spawn to deny every recipient until the entity is invalid or the world ends. Otherwise only the current matching controller and pawn receive it.
///
/// # Arguments
/// * `handle` - (int32)
/// * `slot` - (int32)
/// * `controllerHandle` - (int32)
/// * `pawnHandle` - (int32)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetPrivateVolumeRecipient(handle: i32, slot: i32, controllerHandle: i32, pawnHandle: i32) -> bool {
    unsafe {
        __imomoe_native_base_SetPrivateVolumeRecipient.expect("SetPrivateVolumeRecipient function was not found")(
            handle,
            slot,
            controllerHandle,
            pawnHandle,
        )
    }
}
pub type _SetPrivateVolumeRecipient = unsafe extern "C" fn(i32, i32, i32, i32) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetPrivateVolumeRecipient: Option<_SetPrivateVolumeRecipient> = None;

/// On the game thread, deny every recipient of a previously protected volume and queue removal once. The provider keeps the denial until the full handle is invalid or its world ends. Unknown or already retired handles are ignored.
///
/// # Arguments
/// * `handle` - (int32)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn RetirePrivateVolume(handle: i32) {
    unsafe { __imomoe_native_base_RetirePrivateVolume.expect("RetirePrivateVolume function was not found")(handle) }
}
pub type _RetirePrivateVolume = unsafe extern "C" fn(i32);
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_RetirePrivateVolume: Option<_RetirePrivateVolume> = None;
