// Generated from imomoe_native_base.pplugin (group: customhud)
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

/// Registers game-thread HUD callbacks. Returns an opaque owner ID or zero if the bridge is unavailable. Either callback may be null.
///
/// # Arguments
/// * `onClick` - (function)
/// * `onClosed` - (function)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HudRegisterOwner(onClick: HudClickCallback, onClosed: HudClosedCallback) -> u64 {
    unsafe { __imomoe_native_base_HudRegisterOwner.expect("HudRegisterOwner function was not found")(onClick, onClosed) }
}
pub type _HudRegisterOwner = unsafe extern "C" fn(HudClickCallback, HudClosedCallback) -> u64;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HudRegisterOwner: Option<_HudRegisterOwner> = None;

/// Call on the game thread to close the owner's layouts and unregister its callbacks. On consumer unload, wait for this call to return before releasing callback state; no new callbacks are dispatched after return.
///
/// # Arguments
/// * `owner` - (uint64)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HudUnregisterOwner(owner: u64) {
    unsafe { __imomoe_native_base_HudUnregisterOwner.expect("HudUnregisterOwner function was not found")(owner) }
}
pub type _HudUnregisterOwner = unsafe extern "C" fn(u64);
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HudUnregisterOwner: Option<_HudUnregisterOwner> = None;

/// Creates a hidden, uncaptured layout for the current connection and map, returning an opaque HUD ID or zero. Pass the mounted compiled addon resource name ending in .vxml_c. The first class write or capture enable publishes it.
///
/// # Arguments
/// * `owner` - (uint64)
/// * `slot` - (int32)
/// * `layoutResource` - (string)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HudOpen(owner: u64, slot: i32, layoutResource: &Str) -> u64 {
    unsafe { __imomoe_native_base_HudOpen.expect("HudOpen function was not found")(owner, slot, layoutResource) }
}
pub type _HudOpen = unsafe extern "C" fn(u64, i32, &Str) -> u64;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HudOpen: Option<_HudOpen> = None;

/// Creates a hidden, uncaptured layout for the current connection and map that survives death, respawn, team switches and bot takeover. Pass the mounted compiled addon resource name ending in .vxml_c. Returns an opaque HUD ID or zero.
///
/// # Arguments
/// * `owner` - (uint64)
/// * `slot` - (int32)
/// * `layoutResource` - (string)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HudOpenConnection(owner: u64, slot: i32, layoutResource: &Str) -> u64 {
    unsafe { __imomoe_native_base_HudOpenConnection.expect("HudOpenConnection function was not found")(owner, slot, layoutResource) }
}
pub type _HudOpenConnection = unsafe extern "C" fn(u64, i32, &Str) -> u64;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HudOpenConnection: Option<_HudOpenConnection> = None;

/// On the game thread, returns true if the slot currently holds NativeBase input capture on an active custom HUD or menu.
///
/// # Arguments
/// * `slot` - (int32)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasHudCapture(slot: i32) -> bool {
    unsafe { __imomoe_native_base_HasHudCapture.expect("HasHudCapture function was not found")(slot) }
}
pub type _HasHudCapture = unsafe extern "C" fn(i32) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasHudCapture: Option<_HasHudCapture> = None;

/// Idempotently revokes clicks and capture, then hides and retires the layout.
///
/// # Arguments
/// * `hud` - (uint64)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HudClose(hud: u64) {
    unsafe { __imomoe_native_base_HudClose.expect("HudClose function was not found")(hud) }
}
pub type _HudClose = unsafe extern "C" fn(u64);
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HudClose: Option<_HudClose> = None;

/// Applies a native class override to one player and publishes the layout to them. Returns true if the setter was issued.
///
/// # Arguments
/// * `hud` - (uint64)
/// * `panelId` - (string)
/// * `className` - (string)
/// * `enabled` - (bool)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HudSetClass(hud: u64, panelId: &Str, className: &Str, enabled: bool) -> bool {
    unsafe { __imomoe_native_base_HudSetClass.expect("HudSetClass function was not found")(hud, panelId, className, enabled) }
}
pub type _HudSetClass = unsafe extern "C" fn(u64, &Str, &Str, bool) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HudSetClass: Option<_HudSetClass> = None;

/// Applies a native dialog variable string override for one player. Returns true if the setter was issued.
///
/// # Arguments
/// * `hud` - (uint64)
/// * `panelId` - (string)
/// * `variable` - (string)
/// * `value` - (string)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HudSetText(hud: u64, panelId: &Str, variable: &Str, value: &Str) -> bool {
    unsafe { __imomoe_native_base_HudSetText.expect("HudSetText function was not found")(hud, panelId, variable, value) }
}
pub type _HudSetText = unsafe extern "C" fn(u64, &Str, &Str, &Str) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HudSetText: Option<_HudSetText> = None;

/// Enables or releases one connection's capture. Enabling closes any other NativeBase HUD holding its lease. Disabling leaves this layout visible. Re-enabling the same HUD does not start a new wire click generation; close it and open a new HUD for a confirmation that must reject older clicks. Map and third-party layouts are untouched.
///
/// # Arguments
/// * `hud` - (uint64)
/// * `enabled` - (bool)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HudSetCapture(hud: u64, enabled: bool) -> bool {
    unsafe { __imomoe_native_base_HudSetCapture.expect("HudSetCapture function was not found")(hud, enabled) }
}
pub type _HudSetCapture = unsafe extern "C" fn(u64, bool) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HudSetCapture: Option<_HudSetCapture> = None;

/// On the game thread, redraw the current custom_hud or custom_hud_passive display in place after changing SDK items or the footer toggle. Preserves the SDK session's page, navigation history, timeout and capture state. Returns false if the slot does not have this displayed menu or the redraw failed.
///
/// # Arguments
/// * `slot` - (int32)
/// * `menuId` - (uint32)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn RefreshCustomHudMenu(slot: i32, menuId: u32) -> bool {
    unsafe { __imomoe_native_base_RefreshCustomHudMenu.expect("RefreshCustomHudMenu function was not found")(slot, menuId) }
}
pub type _RefreshCustomHudMenu = unsafe extern "C" fn(i32, u32) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_RefreshCustomHudMenu: Option<_RefreshCustomHudMenu> = None;

/// On the game thread, change capture on the slot's current custom_hud or custom_hud_passive menu without replacing its HUD. Enabling replaces any other NativeBase capture holder; releasing leaves the menu visible. Returns false if the display does not match or could not be updated.
///
/// # Arguments
/// * `slot` - (int32)
/// * `menuId` - (uint32)
/// * `captured` - (bool)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetCustomHudMenuCapture(slot: i32, menuId: u32, captured: bool) -> bool {
    unsafe { __imomoe_native_base_SetCustomHudMenuCapture.expect("SetCustomHudMenuCapture function was not found")(slot, menuId, captured) }
}
pub type _SetCustomHudMenuCapture = unsafe extern "C" fn(i32, u32, bool) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetCustomHudMenuCapture: Option<_SetCustomHudMenuCapture> = None;

/// On the game thread, configure the optional footer toggle for a valid S2SDK menu handle. An empty label or null callback clears it. Set before display or follow with RefreshCustomHudMenu for each displayed slot. The last display closing clears the configuration. Clear or destroy the menu before releasing callback state.
///
/// # Arguments
/// * `menuId` - (uint32)
/// * `label` - (string)
/// * `checked` - (bool)
/// * `onToggle` - (function)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetCustomHudMenuToggle(menuId: u32, label: &Str, checked: bool, onToggle: CustomHudMenuToggleCallback) -> bool {
    unsafe { __imomoe_native_base_SetCustomHudMenuToggle.expect("SetCustomHudMenuToggle function was not found")(menuId, label, checked, onToggle) }
}
pub type _SetCustomHudMenuToggle = unsafe extern "C" fn(u32, &Str, bool, CustomHudMenuToggleCallback) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetCustomHudMenuToggle: Option<_SetCustomHudMenuToggle> = None;

/// On the game thread, set or clear an optional subtitle suffix for a valid S2SDK menu handle (appended after the page indicator, for example '1 / 2 · 28s'). An empty subtitle clears the suffix. Updates active custom_hud displays for that menu in place without redrawing rows or changing capture, and clears when the last display closes.
///
/// # Arguments
/// * `menuId` - (uint32)
/// * `subtitle` - (string)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetCustomHudMenuSubtitle(menuId: u32, subtitle: &Str) -> bool {
    unsafe { __imomoe_native_base_SetCustomHudMenuSubtitle.expect("SetCustomHudMenuSubtitle function was not found")(menuId, subtitle) }
}
pub type _SetCustomHudMenuSubtitle = unsafe extern "C" fn(u32, &Str) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetCustomHudMenuSubtitle: Option<_SetCustomHudMenuSubtitle> = None;

/// On the game thread, configure or clear (<= 0) an idle timeout in seconds for a valid S2SDK menu handle displayed through custom_hud or custom_hud_passive. Displays a 1 Hz countdown suffix, renews on interactive clicks (item, page turn, footer toggle) rather than RefreshCustomHudMenu, and cancels with MenuCancelReason::Timeout when expired.
///
/// # Arguments
/// * `menuId` - (uint32)
/// * `timeoutSeconds` - (int32)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetCustomHudMenuTimeout(menuId: u32, timeoutSeconds: i32) -> bool {
    unsafe { __imomoe_native_base_SetCustomHudMenuTimeout.expect("SetCustomHudMenuTimeout function was not found")(menuId, timeoutSeconds) }
}
pub type _SetCustomHudMenuTimeout = unsafe extern "C" fn(u32, i32) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetCustomHudMenuTimeout: Option<_SetCustomHudMenuTimeout> = None;

/// On the game thread, set or clear (empty reverts to default) the PassiveHint text shown on uncaptured custom_hud_passive displays for a valid S2SDK menu handle. Updates active uncaptured displays in place and clears when the last display closes.
///
/// # Arguments
/// * `menuId` - (uint32)
/// * `hint` - (string)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetCustomHudMenuPassiveHint(menuId: u32, hint: &Str) -> bool {
    unsafe { __imomoe_native_base_SetCustomHudMenuPassiveHint.expect("SetCustomHudMenuPassiveHint function was not found")(menuId, hint) }
}
pub type _SetCustomHudMenuPassiveHint = unsafe extern "C" fn(u32, &Str) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetCustomHudMenuPassiveHint: Option<_SetCustomHudMenuPassiveHint> = None;

/// On the game thread, enable or disable a custom CSS class (such as pos-center or info-view) on MenuRoot for a valid S2SDK menu handle. Reserved classes ('hidden', 'passive') and invalid names are rejected. Clears when the last display closes.
///
/// # Arguments
/// * `menuId` - (uint32)
/// * `className` - (string)
/// * `enabled` - (bool)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetCustomHudMenuRootClass(menuId: u32, className: &Str, enabled: bool) -> bool {
    unsafe { __imomoe_native_base_SetCustomHudMenuRootClass.expect("SetCustomHudMenuRootClass function was not found")(menuId, className, enabled) }
}
pub type _SetCustomHudMenuRootClass = unsafe extern "C" fn(u32, &Str, bool) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetCustomHudMenuRootClass: Option<_SetCustomHudMenuRootClass> = None;
