// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use plugify::Str;

pub(crate) const GHOST_BREATH: &str = "funrounds.tactical.ghost_breath";
pub(crate) const SUICIDE_WARNING: &str = "funrounds.tactical.suicide_warning";
pub(crate) const SUICIDE_EXPLOSION: &str = "funrounds.tactical.suicide_explosion";
pub(crate) const PARRY_BLOCK: &str = "funrounds.tactical.parry_block";
pub(crate) const PARRY_DEFLECT: &str = "funrounds.tactical.parry_deflect";
pub(crate) const PARRY_FUMBLE: &str = "funrounds.tactical.parry_fumble";

pub(crate) const WOOD_BUILD_PLACE: &str = "funrounds.tactical.wood_build_place";
pub(crate) const WOOD_BUILD_COMPLETE: &str = "funrounds.tactical.wood_build_complete";
pub(crate) const WOOD_BUILD_TOGGLE: &str = "funrounds.tactical.wood_build_toggle";

type Broadcast = unsafe extern "C" fn(&Str, i32) -> bool;
type Play = unsafe extern "C" fn(&Str, i32) -> bool;
type BroadcastRoundStart = unsafe extern "C" fn(&Str) -> bool;
type PlaySpatial = unsafe extern "C" fn(&Str, i32, f32, bool) -> bool;
type Stop = unsafe extern "C" fn(&Str, i32) -> bool;

// Plugify Rust Module populates these from the optional provider's exports.
#[allow(non_upper_case_globals)]
#[unsafe(no_mangle)]
static mut __imomoe_sounds_BroadcastCue: Option<Broadcast> = None;
#[allow(non_upper_case_globals)]
#[unsafe(no_mangle)]
pub(crate) static mut __imomoe_sounds_PlayCue: Option<Play> = None;
#[allow(non_upper_case_globals)]
#[unsafe(no_mangle)]
static mut __imomoe_sounds_BroadcastRoundStartCue: Option<BroadcastRoundStart> = None;
#[allow(non_upper_case_globals)]
#[unsafe(no_mangle)]
pub(crate) static mut __imomoe_sounds_PlaySpatialCue: Option<PlaySpatial> = None;
#[allow(non_upper_case_globals)]
#[unsafe(no_mangle)]
pub(crate) static mut __imomoe_sounds_StopCue: Option<Stop> = None;

pub(crate) fn play(cue: &str, slot: i32) {
    if let Some(call) = unsafe { __imomoe_sounds_PlayCue } {
        unsafe { call(&Str::from_str(cue), slot) };
    }
}

pub(crate) fn broadcast_round_start(cue: &str) {
    if let Some(call) = unsafe { std::ptr::addr_of!(__imomoe_sounds_BroadcastRoundStartCue).read() } {
        unsafe { call(&Str::from_str(cue)) };
    } else if let Some(call) = unsafe { std::ptr::addr_of!(__imomoe_sounds_BroadcastCue).read() } {
        unsafe { call(&Str::from_str(cue), 0) };
    }
}

pub(crate) fn tactical(cue: &str, handle: i32, cap: f32) -> bool {
    play_spatial(cue, handle, cap, true)
}

pub(crate) fn spatial(cue: &str, handle: i32, cap: f32) -> bool {
    play_spatial(cue, handle, cap, cue.starts_with("funrounds.tactical."))
}

fn play_spatial(cue: &str, handle: i32, cap: f32, tactical: bool) -> bool {
    if let Some(call) = unsafe { std::ptr::addr_of!(__imomoe_sounds_PlaySpatialCue).read() } {
        return unsafe { call(&Str::from_str(cue), handle, cap, tactical) };
    }
    false
}

pub(crate) fn stop(cue: &str, handle: i32) {
    if let Some(call) = unsafe { std::ptr::addr_of!(__imomoe_sounds_StopCue).read() } {
        unsafe { call(&Str::from_str(cue), handle) };
    }
}
