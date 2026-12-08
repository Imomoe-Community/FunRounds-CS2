// Generated from imomoe_native_base.pplugin (group: silhouetteglow)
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

/// Reports whether CBaseModelEntity::m_Glow and CGlowProperty schema fields are resolved for non-pawn entities.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasEntityGlowSupport() -> bool {
    unsafe { __imomoe_native_base_HasEntityGlowSupport.expect("HasEntityGlowSupport function was not found")() }
}
pub type _HasEntityGlowSupport = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasEntityGlowSupport: Option<_HasEntityGlowSupport> = None;

/// Configures CGlowProperty fields on a non-pawn model entity by full entity handle and notifies network state.
///
/// # Arguments
/// * `entityHandle` - (int32)
/// * `enabled` - (bool)
/// * `rgba` - (uint32)
/// * `glowType` - (int32)
/// * `range` - (int32)
/// * `rangeMin` - (int32)
/// * `team` - (int32)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetEntityGlow(entityHandle: i32, enabled: bool, rgba: u32, glowType: i32, range: i32, rangeMin: i32, team: i32) -> bool {
    unsafe {
        __imomoe_native_base_SetEntityGlow.expect("SetEntityGlow function was not found")(
            entityHandle,
            enabled,
            rgba,
            glowType,
            range,
            rangeMin,
            team,
        )
    }
}
pub type _SetEntityGlow = unsafe extern "C" fn(i32, bool, u32, i32, i32, i32, i32) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetEntityGlow: Option<_SetEntityGlow> = None;

/// Reports whether CheckTransmit per-viewer entity filtering and safe shutdown hooks are available.
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasEntityViewerTransmitSupport() -> bool {
    unsafe { __imomoe_native_base_HasEntityViewerTransmitSupport.expect("HasEntityViewerTransmitSupport function was not found")() }
}
pub type _HasEntityViewerTransmitSupport = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasEntityViewerTransmitSupport: Option<_HasEntityViewerTransmitSupport> = None;

/// On the game thread, atomically replaces the per-viewer transmit and cross-PVS masks for active non-retired entities.
///
/// # Arguments
/// * `handles` - (int32[])
/// * `viewerMasks` - (uint64[])
/// * `forcePvsMasks` - (uint64[])
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn SetEntityViewerTransmitTable(handles: &Arr<i32>, viewerMasks: &Arr<u64>, forcePvsMasks: &Arr<u64>) -> bool {
    unsafe {
        __imomoe_native_base_SetEntityViewerTransmitTable.expect("SetEntityViewerTransmitTable function was not found")(
            handles,
            viewerMasks,
            forcePvsMasks,
        )
    }
}
pub type _SetEntityViewerTransmitTable = unsafe extern "C" fn(&Arr<i32>, &Arr<u64>, &Arr<u64>) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_SetEntityViewerTransmitTable: Option<_SetEntityViewerTransmitTable> = None;

/// On the game thread, denies an entity from all viewers until engine deletion completes.
///
/// # Arguments
/// * `entityHandle` - (int32)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn RetireEntityViewerTransmit(entityHandle: i32) -> bool {
    unsafe { __imomoe_native_base_RetireEntityViewerTransmit.expect("RetireEntityViewerTransmit function was not found")(entityHandle) }
}
pub type _RetireEntityViewerTransmit = unsafe extern "C" fn(i32) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_RetireEntityViewerTransmit: Option<_RetireEntityViewerTransmit> = None;
