// Generated from imomoe_native_base.pplugin (group: chickenfollow)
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

/// Reports whether the exact CChickenChickenUse callback detour is available on this platform.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasChickenFollowBlockSupport() -> bool {
    unsafe { __imomoe_native_base_HasChickenFollowBlockSupport.expect("HasChickenFollowBlockSupport function was not found")() }
}
pub type _HasChickenFollowBlockSupport = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasChickenFollowBlockSupport: Option<_HasChickenFollowBlockSupport> = None;

/// On the game thread, toggles the global chicken-follow veto without affecting per-chicken blocks. Returns false while setup or owned-hook cleanup remains incomplete.
///
/// # Arguments
/// * `active` - (bool)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetChickenFollowBlocking(active: bool) -> bool {
    unsafe { __imomoe_native_base_SetChickenFollowBlocking.expect("SetChickenFollowBlocking function was not found")(active) }
}
pub type _SetChickenFollowBlocking = unsafe extern "C" fn(bool) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetChickenFollowBlocking: Option<_SetChickenFollowBlocking> = None;

/// On the game thread, blocks native follow use for one live chicken by full entity handle. Removing a block accepts an already retired handle. Returns false while setup or owned-hook cleanup remains incomplete.
///
/// # Arguments
/// * `handle` - (int32)
/// * `blocked` - (bool)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetChickenUseBlocked(handle: i32, blocked: bool) -> bool {
    unsafe { __imomoe_native_base_SetChickenUseBlocked.expect("SetChickenUseBlocked function was not found")(handle, blocked) }
}
pub type _SetChickenUseBlocked = unsafe extern "C" fn(i32, bool) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetChickenUseBlocked: Option<_SetChickenUseBlocked> = None;
