// Generated from imomoe_native_base.pplugin (group: damage)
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

/// Reports support for the player damage callback's native firearm head contact flag.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SupportsFirearmHeadContact() -> bool {
    unsafe { __imomoe_native_base_SupportsFirearmHeadContact.expect("SupportsFirearmHeadContact function was not found")() }
}
pub type _SupportsFirearmHeadContact = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SupportsFirearmHeadContact: Option<_SupportsFirearmHeadContact> = None;

/// Reports whether the current native damage-hook prerequisites are available.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasPlayerTakeDamagePre() -> bool {
    unsafe { __imomoe_native_base_HasPlayerTakeDamagePre.expect("HasPlayerTakeDamagePre function was not found")() }
}
pub type _HasPlayerTakeDamagePre = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasPlayerTakeDamagePre: Option<_HasPlayerTakeDamagePre> = None;

/// Installs the exclusive synchronous player damage policy callback.
///
/// # Arguments
/// * `callback` - (function)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HookPlayerTakeDamagePre(callback: DamagePreCallback) -> bool {
    unsafe { __imomoe_native_base_HookPlayerTakeDamagePre.expect("HookPlayerTakeDamagePre function was not found")(callback) }
}
pub type _HookPlayerTakeDamagePre = unsafe extern "C" fn(DamagePreCallback) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HookPlayerTakeDamagePre: Option<_HookPlayerTakeDamagePre> = None;

/// Revokes the player damage callback and removes its detour.
///
/// # Arguments
/// * `callback` - (function)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn UnhookPlayerTakeDamagePre(callback: DamagePreCallback) -> bool {
    unsafe { __imomoe_native_base_UnhookPlayerTakeDamagePre.expect("UnhookPlayerTakeDamagePre function was not found")(callback) }
}
pub type _UnhookPlayerTakeDamagePre = unsafe extern "C" fn(DamagePreCallback) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_UnhookPlayerTakeDamagePre: Option<_UnhookPlayerTakeDamagePre> = None;

/// Reports whether the shared non-player damage callback prerequisites are available without player-only headshot tracing.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasEntityTakeDamagePre() -> bool {
    unsafe { __imomoe_native_base_HasEntityTakeDamagePre.expect("HasEntityTakeDamagePre function was not found")() }
}
pub type _HasEntityTakeDamagePre = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasEntityTakeDamagePre: Option<_HasEntityTakeDamagePre> = None;

/// Subscribes one synchronous non-player entity damage callback to the shared TakeDamageOld detour; nonzero suppresses native damage.
///
/// # Arguments
/// * `callback` - (function)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HookEntityTakeDamagePre(callback: EntityDamagePreCallback) -> bool {
    unsafe { __imomoe_native_base_HookEntityTakeDamagePre.expect("HookEntityTakeDamagePre function was not found")(callback) }
}
pub type _HookEntityTakeDamagePre = unsafe extern "C" fn(EntityDamagePreCallback) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HookEntityTakeDamagePre: Option<_HookEntityTakeDamagePre> = None;

/// Revokes this entity damage callback and removes the shared detour only when no damage callbacks remain. Returns true when this callback is absent or revoked; other callbacks are untouched.
///
/// # Arguments
/// * `callback` - (function)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn UnhookEntityTakeDamagePre(callback: EntityDamagePreCallback) -> bool {
    unsafe { __imomoe_native_base_UnhookEntityTakeDamagePre.expect("UnhookEntityTakeDamagePre function was not found")(callback) }
}
pub type _UnhookEntityTakeDamagePre = unsafe extern "C" fn(EntityDamagePreCallback) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_UnhookEntityTakeDamagePre: Option<_UnhookEntityTakeDamagePre> = None;

/// Returns the current nested damage-call token, or zero outside a damage call.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn GetCurrentDamageFrameToken() -> u64 {
    unsafe { __imomoe_native_base_GetCurrentDamageFrameToken.expect("GetCurrentDamageFrameToken function was not found")() }
}
pub type _GetCurrentDamageFrameToken = unsafe extern "C" fn() -> u64;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_GetCurrentDamageFrameToken: Option<_GetCurrentDamageFrameToken> = None;

/// Whether the current non-synthetic damage frame contains an original knife trace contact on its player victim.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasCurrentDirectKnifeContact() -> bool {
    unsafe { __imomoe_native_base_HasCurrentDirectKnifeContact.expect("HasCurrentDirectKnifeContact function was not found")() }
}
pub type _HasCurrentDirectKnifeContact = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasCurrentDirectKnifeContact: Option<_HasCurrentDirectKnifeContact> = None;

/// Returns the exact target hitbox group of a direct native firearm trace attached to the current damage frame, or -1 when absent.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn GetCurrentDirectFirearmContactGroup() -> i32 {
    unsafe { __imomoe_native_base_GetCurrentDirectFirearmContactGroup.expect("GetCurrentDirectFirearmContactGroup function was not found")() }
}
pub type _GetCurrentDirectFirearmContactGroup = unsafe extern "C" fn() -> i32;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_GetCurrentDirectFirearmContactGroup: Option<_GetCurrentDirectFirearmContactGroup> = None;

/// Horizontal source bearing in degrees from the current authenticated native firearm ray, or NaN when absent or vertical.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn GetCurrentDirectFirearmSourceBearing() -> f32 {
    unsafe { __imomoe_native_base_GetCurrentDirectFirearmSourceBearing.expect("GetCurrentDirectFirearmSourceBearing function was not found")() }
}
pub type _GetCurrentDirectFirearmSourceBearing = unsafe extern "C" fn() -> f32;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_GetCurrentDirectFirearmSourceBearing: Option<_GetCurrentDirectFirearmSourceBearing> = None;

/// Reports whether CNavPhysicsInterface hitbox trace resolution is available for projectile head checks.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasProjectileHeadTrace() -> bool {
    unsafe { __imomoe_native_base_HasProjectileHeadTrace.expect("HasProjectileHeadTrace function was not found")() }
}
pub type _HasProjectileHeadTrace = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasProjectileHeadTrace: Option<_HasProjectileHeadTrace> = None;

/// Traces along a projectile impact ray through the player hull and reports whether it hits victimPawnHandle's head hitbox.
///
/// # Arguments
/// * `projectileHandle` - (int32)
/// * `victimPawnHandle` - (int32)
/// * `position` - (vec3)
/// * `direction` - (vec3)
/// * `maxDistance` - (float)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn TraceProjectileHeadHit(projectileHandle: i32, victimPawnHandle: i32, position: &Vec3, direction: &Vec3, maxDistance: f32) -> bool {
    unsafe {
        __imomoe_native_base_TraceProjectileHeadHit.expect("TraceProjectileHeadHit function was not found")(
            projectileHandle,
            victimPawnHandle,
            position,
            direction,
            maxDistance,
        )
    }
}
pub type _TraceProjectileHeadHit = unsafe extern "C" fn(i32, i32, &Vec3, &Vec3, f32) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_TraceProjectileHeadHit: Option<_TraceProjectileHeadHit> = None;

/// Applies native damage with an exact ability weapon handle and optional callback-specific rule bypass; returns -1 on execution failure, otherwise the actual non-negative health lost (0 is valid).
///
/// # Arguments
/// * `victimHandle` - (int32)
/// * `inflictorHandle` - (int32)
/// * `attackerHandle` - (int32)
/// * `force` - (vec3)
/// * `position` - (vec3)
/// * `amount` - (float)
/// * `damageType` - (int32)
/// * `weaponHandle` - (int32)
/// * `skipPluginRules` - (bool)
///
/// # Returns - (int32):
/// -1 on execution failure; otherwise actual non-negative health lost, including 0.
#[track_caller]
#[allow(dead_code, non_snake_case, clippy::too_many_arguments)]
pub fn TakeEntityDamageWithWeapon(
    victimHandle: i32,
    inflictorHandle: i32,
    attackerHandle: i32,
    force: &Vec3,
    position: &Vec3,
    amount: f32,
    damageType: i32,
    weaponHandle: i32,
    skipPluginRules: bool,
) -> i32 {
    unsafe {
        __imomoe_native_base_TakeEntityDamageWithWeapon.expect("TakeEntityDamageWithWeapon function was not found")(
            victimHandle,
            inflictorHandle,
            attackerHandle,
            force,
            position,
            amount,
            damageType,
            weaponHandle,
            skipPluginRules,
        )
    }
}
pub type _TakeEntityDamageWithWeapon = unsafe extern "C" fn(i32, i32, i32, &Vec3, &Vec3, f32, i32, i32, bool) -> i32;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_TakeEntityDamageWithWeapon: Option<_TakeEntityDamageWithWeapon> = None;
