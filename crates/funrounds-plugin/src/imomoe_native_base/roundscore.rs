// Generated from imomoe_native_base.pplugin (group: roundscore)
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

#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn HasNativeRoundScoreSupport() -> bool {
    unsafe { __imomoe_native_base_HasNativeRoundScoreSupport.expect("HasNativeRoundScoreSupport function was not found")() }
}
pub type _HasNativeRoundScoreSupport = unsafe extern "C" fn() -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_HasNativeRoundScoreSupport: Option<_HasNativeRoundScoreSupport> = None;

/// Records one T (2) or CT (3) win in the native score state and ends the live round.
///
/// # Arguments
/// * `team` - (int32)
/// * `restartDelay` - (float)
#[track_caller]
#[allow(dead_code, non_snake_case)]
pub fn FinishNativeTeamRound(team: i32, restartDelay: f32) -> bool {
    unsafe { __imomoe_native_base_FinishNativeTeamRound.expect("FinishNativeTeamRound function was not found")(team, restartDelay) }
}
pub type _FinishNativeTeamRound = unsafe extern "C" fn(i32, f32) -> bool;
#[allow(dead_code, non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_native_base_FinishNativeTeamRound: Option<_FinishNativeTeamRound> = None;
