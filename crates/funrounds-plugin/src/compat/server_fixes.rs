// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::sync::OnceLock;

pub const CHAT: u32 = 1;
pub const HOSTAGES: u32 = 2;
static OWNERS: OnceLock<u32> = OnceLock::new();

// Optional provider. Query only at startup: provider unload must not invoke a stale
// function pointer or silently reactivate an explicitly disabled external module.
#[allow(non_upper_case_globals)]
#[unsafe(no_mangle)]
pub static mut __imomoe_server_fixes_GetOwnedFixes: Option<unsafe extern "C" fn() -> u32> = None;

pub fn initialize() {
    OWNERS.get_or_init(|| unsafe { __imomoe_server_fixes_GetOwnedFixes }.map_or(0, |query| unsafe { query() }));
}

pub fn external_owns(fix: u32) -> bool {
    OWNERS.get().copied().unwrap_or(0) & fix != 0
}
