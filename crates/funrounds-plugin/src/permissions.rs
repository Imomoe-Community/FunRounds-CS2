// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::preferences::authenticated_id;
use plugify::Str;

// permissions 1.3.1 HasPermission(uint64, string) returns an int32 Status.
// Allow (1) grants access; explicit Disallow (2) denies without fallback;
// PermNotFound (3) falls back to the paired Imomoe-Admin node.
const ALLOW: i32 = 1;
const PERM_NOT_FOUND: i32 = 3;
type HasPermission = unsafe extern "C" fn(u64, &Str) -> i32;

#[allow(non_upper_case_globals)]
#[unsafe(no_mangle)]
pub(crate) static mut __permissions_HasPermission: Option<HasPermission> = None;

pub(crate) fn available() -> bool {
    provider_loaded() && unsafe { __permissions_HasPermission }.is_some()
}

fn provider_loaded() -> bool {
    #[cfg(test)]
    {
        true
    }
    #[cfg(not(test))]
    {
        // Plugify can leave import slots populated after provider unload.
        plugify::is_loaded(plugify::StrView::new("permissions"), plugify::StrView::new(">=1.3.1"))
    }
}

fn admin_fallback(node: &str) -> Option<&'static str> {
    match node {
        "funrounds.admin.next" | "funrounds.admin.enable" => Some("imomoe.admin.match"),
        "funrounds.admin.reload" => Some("imomoe.admin.reload"),
        _ => None,
    }
}

pub(crate) fn authorize(slot: i32, node: &'static str) -> Result<(), &'static str> {
    let query = unsafe { __permissions_HasPermission }
        .filter(|_| provider_loaded())
        .ok_or("command.server_only")?;
    let account = authenticated_id(slot).ok_or("command.permission_denied")?;
    let allowed = match unsafe { query(account, &Str::from_str(node)) } {
        ALLOW => true,
        PERM_NOT_FOUND => admin_fallback(node).is_some_and(|fallback| (unsafe { query(account, &Str::from_str(fallback)) }) == ALLOW),
        _ => false,
    };
    if allowed { Ok(()) } else { Err("command.permission_denied") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{commands::Command, s2sdk};
    use funrounds_core::NextMode;

    unsafe extern "C" fn max() -> i32 {
        5
    }
    unsafe extern "C" fn online(slot: i32) -> bool {
        slot != 0
    }
    unsafe extern "C" fn fake(slot: i32) -> bool {
        slot == 3
    }
    unsafe extern "C" fn authenticated(slot: i32) -> bool {
        slot != 2
    }
    unsafe extern "C" fn steam_id(slot: i32) -> u64 {
        match slot {
            1 => 41,
            4 => 44,
            _ => 42,
        }
    }

    unsafe extern "C" fn query(account: u64, permission: &Str) -> i32 {
        match (account, permission.as_str()) {
            (41, "funrounds.admin.next") => ALLOW,
            (41, "funrounds.admin.reload") => 2, // explicit deny overrides fallback
            (41, "imomoe.admin.reload") => ALLOW,
            (41, "funrounds.admin.enable") => PERM_NOT_FOUND, // falls back cleanly
            (44, "funrounds.admin.next" | "funrounds.admin.enable" | "funrounds.admin.reload") => PERM_NOT_FOUND,
            (44, "imomoe.admin.match" | "imomoe.admin.reload") => ALLOW,
            _ => 39, // unloaded account
        }
    }

    #[test]
    fn requires_both_authenticated_identity_and_the_exact_or_fallback_allow_node() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        let next = Command::Next(NextMode::Random);
        assert!(!available());
        assert_eq!(next.authorize(1), Err("command.server_only"));
        assert_eq!(next.authorize(-1), Ok(()));
        unsafe {
            s2sdk::__s2sdk_GetMaxClients = Some(max);
            s2sdk::__s2sdk_IsClientInGame = Some(online);
            s2sdk::__s2sdk_IsFakeClient = Some(fake);
            s2sdk::__s2sdk_IsClientAuthorized = Some(authenticated);
            s2sdk::__s2sdk_GetClientSteamID64 = Some(steam_id);
            __permissions_HasPermission = Some(query);
        }
        assert_eq!(next.authorize(1), Ok(()));
        assert_eq!(Command::Reload.authorize(1), Err("command.permission_denied"));
        assert_eq!(Command::Enable(false).authorize(1), Err("command.permission_denied"));
        assert_eq!(next.authorize(4), Ok(()));
        assert_eq!(Command::Reload.authorize(4), Ok(()));
        assert_eq!(Command::Enable(false).authorize(4), Ok(()));
        for slot in [0, 2, 3] {
            assert_eq!(next.authorize(slot), Err("command.permission_denied"));
        }
        assert_eq!(Command::Enable(false).authorize(-1), Ok(()));
        unsafe {
            __permissions_HasPermission = None;
            s2sdk::__s2sdk_GetMaxClients = None;
            s2sdk::__s2sdk_IsClientInGame = None;
            s2sdk::__s2sdk_IsFakeClient = None;
            s2sdk::__s2sdk_IsClientAuthorized = None;
            s2sdk::__s2sdk_GetClientSteamID64 = None;
        }
    }
}
