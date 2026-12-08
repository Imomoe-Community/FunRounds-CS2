// Generated from s2sdk.pplugin (group: menus)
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

/// Checks whether a menu type with the given name is currently registered.
///
/// # Arguments
/// * `name` - (string): The name of the menu type.
///
/// # Returns - (bool):
/// True if the menu type is registered.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn IsMenuTypeRegistered(name: &Str) -> bool {
    unsafe { __s2sdk_IsMenuTypeRegistered.expect("IsMenuTypeRegistered function was not found")(name) }
}
pub type _IsMenuTypeRegistered = unsafe extern "C" fn(&Str) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __s2sdk_IsMenuTypeRegistered: Option<_IsMenuTypeRegistered> = None;

/// Creates a new menu.
///
/// # Arguments
/// * `title` - (string): The title shown at the top of the menu.
/// * `handler` - (function): Callback invoked with Start/Select/Cancel/End actions as the menu is displayed and interacted with.
/// * `menuType` - (string): The name of the menu type backend to render with. Empty uses the current default menu type.
///
/// # Returns - (uint32):
/// A handle to the created menu, or 0 if creating fails.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn CreateMenu(title: &Str, handler: MenuHandlerCallback, menuType: &Str) -> MenuId {
    unsafe { __s2sdk_CreateMenu.expect("CreateMenu function was not found")(title, handler, menuType) }
}
pub type _CreateMenu = unsafe extern "C" fn(&Str, MenuHandlerCallback, &Str) -> MenuId;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __s2sdk_CreateMenu: Option<_CreateMenu> = None;

/// Destroys a menu. Any client currently viewing it is cancelled first (MenuCancelReason::Destroyed).
///
/// # Arguments
/// * `id` - (uint32): The handle to the menu.
///
/// # Returns - (bool):
/// True if the menu existed and was destroyed.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn DestroyMenu(id: MenuId) -> bool {
    unsafe { __s2sdk_DestroyMenu.expect("DestroyMenu function was not found")(id) }
}
pub type _DestroyMenu = unsafe extern "C" fn(MenuId) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __s2sdk_DestroyMenu: Option<_DestroyMenu> = None;

/// Sets how many items are shown per page.
///
/// # Arguments
/// * `id` - (uint32): The handle to the menu.
/// * `itemsPerPage` - (int32): The number of items per page, or 0 to disable pagination (show every item on one page).
///
/// # Returns - (bool):
/// True if the menu exists and itemsPerPage is not negative.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetMenuPagination(id: MenuId, itemsPerPage: i32) -> bool {
    unsafe { __s2sdk_SetMenuPagination.expect("SetMenuPagination function was not found")(id, itemsPerPage) }
}
pub type _SetMenuPagination = unsafe extern "C" fn(MenuId, i32) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __s2sdk_SetMenuPagination: Option<_SetMenuPagination> = None;

/// Sets whether the menu shows a "back" option in place of the exit option. Selecting it cancels the display with MenuCancelReason::ExitBack instead of MenuCancelReason::Exit, which a handler can use to redisplay a parent menu (SourceMod-style ExitBack).
///
/// # Arguments
/// * `id` - (uint32): The handle to the menu.
/// * `enabled` - (bool): True to show a back option instead of the exit option.
///
/// # Returns - (bool):
/// True if the menu exists.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetMenuExitBackButton(id: MenuId, enabled: bool) -> bool {
    unsafe { __s2sdk_SetMenuExitBackButton.expect("SetMenuExitBackButton function was not found")(id, enabled) }
}
pub type _SetMenuExitBackButton = unsafe extern "C" fn(MenuId, bool) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __s2sdk_SetMenuExitBackButton: Option<_SetMenuExitBackButton> = None;

/// Sets whether selecting an item automatically closes the menu display for that client. When disabled, the display stays open after MenuAction::Select and the handler is responsible for closing/redisplaying it if desired.
///
/// # Arguments
/// * `id` - (uint32): The handle to the menu.
/// * `enabled` - (bool): True to auto-close on selection (the default).
///
/// # Returns - (bool):
/// True if the menu exists.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetMenuCloseOnSelect(id: MenuId, enabled: bool) -> bool {
    unsafe { __s2sdk_SetMenuCloseOnSelect.expect("SetMenuCloseOnSelect function was not found")(id, enabled) }
}
pub type _SetMenuCloseOnSelect = unsafe extern "C" fn(MenuId, bool) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __s2sdk_SetMenuCloseOnSelect: Option<_SetMenuCloseOnSelect> = None;

/// Appends an item to the end of a menu.
///
/// # Arguments
/// * `id` - (uint32): The handle to the menu.
/// * `info` - (string): An internal identifier for the item, not shown to the client; retrieve it with GetMenuItemInfo from within the handler callback.
/// * `display` - (string): The text shown to the client.
/// * `style` - (int32): The item's draw style (Default/Disabled/Spacer).
///
/// # Returns - (int32):
/// The index of the newly added item, or -1 if the menu handle is invalid.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn AddMenuItem(id: MenuId, info: &Str, display: &Str, style: MenuItemStyle) -> i32 {
    unsafe { __s2sdk_AddMenuItem.expect("AddMenuItem function was not found")(id, info, display, style) }
}
pub type _AddMenuItem = unsafe extern "C" fn(MenuId, &Str, &Str, MenuItemStyle) -> i32;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __s2sdk_AddMenuItem: Option<_AddMenuItem> = None;

/// Changes an item's display text.
///
/// # Arguments
/// * `id` - (uint32): The handle to the menu.
/// * `index` - (int32): The index of the item.
/// * `display` - (string): The new display text.
///
/// # Returns - (bool):
/// True if the item exists.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetMenuItemDisplay(id: MenuId, index: i32, display: &Str) -> bool {
    unsafe { __s2sdk_SetMenuItemDisplay.expect("SetMenuItemDisplay function was not found")(id, index, display) }
}
pub type _SetMenuItemDisplay = unsafe extern "C" fn(MenuId, i32, &Str) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __s2sdk_SetMenuItemDisplay: Option<_SetMenuItemDisplay> = None;

/// Changes an item's draw style.
///
/// # Arguments
/// * `id` - (uint32): The handle to the menu.
/// * `index` - (int32): The index of the item.
/// * `style` - (int32): The new style.
///
/// # Returns - (bool):
/// True if the item exists.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetMenuItemStyle(id: MenuId, index: i32, style: MenuItemStyle) -> bool {
    unsafe { __s2sdk_SetMenuItemStyle.expect("SetMenuItemStyle function was not found")(id, index, style) }
}
pub type _SetMenuItemStyle = unsafe extern "C" fn(MenuId, i32, MenuItemStyle) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __s2sdk_SetMenuItemStyle: Option<_SetMenuItemStyle> = None;

/// Displays a menu to a client, starting at the first item. Replaces whatever menu the client currently has open, if any.
///
/// # Arguments
/// * `id` - (uint32): The handle to the menu.
/// * `playerSlot` - (int32): The client's player slot.
/// * `time` - (int32): How long, in seconds, before the menu auto-closes (MenuCancelReason::Timeout). 0 or negative means no timeout.
///
/// # Returns - (bool):
/// True if the menu was displayed.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn DisplayMenu(id: MenuId, playerSlot: i32, time: i32) -> bool {
    unsafe { __s2sdk_DisplayMenu.expect("DisplayMenu function was not found")(id, playerSlot, time) }
}
pub type _DisplayMenu = unsafe extern "C" fn(MenuId, i32, i32) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __s2sdk_DisplayMenu: Option<_DisplayMenu> = None;

/// Gets the menu a client currently has open.
///
/// # Arguments
/// * `playerSlot` - (int32): The client's player slot.
///
/// # Returns - (uint32):
/// The open menu's handle, or 0 if none.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn GetClientMenu(playerSlot: i32) -> MenuId {
    unsafe { __s2sdk_GetClientMenu.expect("GetClientMenu function was not found")(playerSlot) }
}
pub type _GetClientMenu = unsafe extern "C" fn(i32) -> MenuId;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __s2sdk_GetClientMenu: Option<_GetClientMenu> = None;

/// Gets the index of the first item shown on the client's current page.
///
/// # Arguments
/// * `playerSlot` - (int32): The client's player slot.
///
/// # Returns - (int32):
/// The current page offset.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn GetClientMenuOffset(playerSlot: i32) -> i32 {
    unsafe { __s2sdk_GetClientMenuOffset.expect("GetClientMenuOffset function was not found")(playerSlot) }
}
pub type _GetClientMenuOffset = unsafe extern "C" fn(i32) -> i32;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __s2sdk_GetClientMenuOffset: Option<_GetClientMenuOffset> = None;

/// Advances the client's current menu display to the next page and redraws it.
///
/// # Arguments
/// * `playerSlot` - (int32): The client's player slot.
///
/// # Returns - (bool):
/// True if there was a next page to move to.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn MenuNextPage(playerSlot: i32) -> bool {
    unsafe { __s2sdk_MenuNextPage.expect("MenuNextPage function was not found")(playerSlot) }
}
pub type _MenuNextPage = unsafe extern "C" fn(i32) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __s2sdk_MenuNextPage: Option<_MenuNextPage> = None;
