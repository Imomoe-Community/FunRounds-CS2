// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use plugify::Str;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicI16, Ordering};

const LEGACY_AWARD_KEYS: &str = include_str!("../assets/legacy_textmsg_award_keys.txt");
const TEXTMSG: &str = "TextMsg";
const PARAM: &str = "param";

static HOOKED: AtomicBool = AtomicBool::new(false);
static FILTER_ENABLED: AtomicBool = AtomicBool::new(false);
static MESSAGE_ID: AtomicI16 = AtomicI16::new(0);

pub(crate) fn set_enabled(enabled: bool) {
    FILTER_ENABLED.store(enabled, Ordering::Release);
}

pub(super) fn hooked() -> bool {
    HOOKED.load(Ordering::Acquire)
}

pub(super) fn install() -> Result<(), &'static str> {
    if HOOKED.load(Ordering::Acquire) {
        return Err("previous TextMsg hook remains");
    }
    if !imports_available() {
        return Err("SDK user-message APIs unavailable; legacy award filtering is disabled");
    }

    let message_id = crate::s2sdk::UserMessageFindMessageIdByName(&Str::from_str(TEXTMSG));
    if message_id <= 0 {
        return Err("TextMsg message ID unavailable; legacy award filtering is disabled");
    }
    if !crate::s2sdk::HookUserMessage(message_id, on_text_msg, crate::s2sdk::HookMode::Pre) {
        return Err("TextMsg pre-hook registration failed; legacy award filtering is disabled");
    }

    MESSAGE_ID.store(message_id, Ordering::Release);
    HOOKED.store(true, Ordering::Release);
    Ok(())
}

pub(super) fn uninstall() -> bool {
    set_enabled(false);
    if !HOOKED.load(Ordering::Acquire) {
        return true;
    }
    if !imports_available() {
        return false;
    }

    let message_id = MESSAGE_ID.load(Ordering::Acquire);
    if !crate::s2sdk::UnhookUserMessage(message_id, on_text_msg, crate::s2sdk::HookMode::Pre) {
        return false;
    }

    HOOKED.store(false, Ordering::Release);
    MESSAGE_ID.store(0, Ordering::Release);
    true
}

fn imports_available() -> bool {
    let imports = unsafe {
        [
            std::ptr::addr_of!(crate::s2sdk::__s2sdk_UserMessageFindMessageIdByName).read().is_some(),
            std::ptr::addr_of!(crate::s2sdk::__s2sdk_HookUserMessage).read().is_some(),
            std::ptr::addr_of!(crate::s2sdk::__s2sdk_UnhookUserMessage).read().is_some(),
            std::ptr::addr_of!(crate::s2sdk::__s2sdk_UserMessageGetRepeatedFieldCount)
                .read()
                .is_some(),
            std::ptr::addr_of!(crate::s2sdk::__s2sdk_PbGetRepeatedString).read().is_some(),
        ]
    };
    imports.iter().all(|available| *available)
}

fn is_legacy_award_key(key: &str) -> bool {
    LEGACY_AWARD_KEYS.lines().any(|candidate| {
        (candidate.starts_with("#Player_Cash_Award_") || candidate.starts_with("#Player_Point_Award_") || candidate.starts_with("#Team_Cash_Award_"))
            && candidate == key
    })
}

fn should_block(enabled: bool, key: &str) -> bool {
    enabled && is_legacy_award_key(key)
}

#[cfg(test)]
pub(crate) fn filter_enabled() -> bool {
    FILTER_ENABLED.load(Ordering::Acquire)
}

pub(super) unsafe extern "C" fn on_text_msg(user_message: usize) -> crate::s2sdk::ResultType {
    let result = catch_unwind(AssertUnwindSafe(|| {
        if !crate::callbacks_active() || !FILTER_ENABLED.load(Ordering::Acquire) || user_message == 0 {
            return crate::s2sdk::ResultType::Continue;
        }

        let param = Str::from_str(PARAM);
        if crate::s2sdk::UserMessageGetRepeatedFieldCount(user_message, &param) <= 0 {
            return crate::s2sdk::ResultType::Continue;
        }

        let mut first_param = Str::default();
        if !crate::s2sdk::PbGetRepeatedString(user_message, &param, 0, &mut first_param) {
            return crate::s2sdk::ResultType::Continue;
        }

        if should_block(true, first_param.as_str()) {
            crate::s2sdk::ResultType::Stop
        } else {
            crate::s2sdk::ResultType::Continue
        }
    }));

    match result {
        Ok(result) => result,
        Err(_) => {
            crate::contain_failure("TextMsg callback panic contained");
            crate::s2sdk::ResultType::Continue
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::s2sdk;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicI32, AtomicUsize};

    static TEST_MESSAGE_ID: AtomicI16 = AtomicI16::new(52);
    static TEST_HOOK_RESULT: AtomicBool = AtomicBool::new(true);
    static TEST_UNHOOK_RESULT: AtomicBool = AtomicBool::new(true);
    static TEST_COUNT: AtomicI32 = AtomicI32::new(1);
    static TEST_GET_RESULT: AtomicBool = AtomicBool::new(true);
    static TEST_PARAM: Mutex<&'static str> = Mutex::new("");
    static TEST_COUNT_CALLS: AtomicUsize = AtomicUsize::new(0);
    static TEST_GET_CALLS: AtomicUsize = AtomicUsize::new(0);
    static TEST_CALLBACK_MATCH: AtomicBool = AtomicBool::new(false);
    static TEST_MODE_MATCH: AtomicBool = AtomicBool::new(false);
    static TEST_MESSAGE_ID_MATCH: AtomicBool = AtomicBool::new(false);
    static TEST_NAME_MATCH: AtomicBool = AtomicBool::new(false);
    static TEST_FIELD_MATCH: AtomicBool = AtomicBool::new(false);
    static TEST_INDEX_ZERO: AtomicBool = AtomicBool::new(false);

    unsafe extern "C" fn find_message_id(name: &Str) -> i16 {
        TEST_NAME_MATCH.store(name.as_str() == TEXTMSG, Ordering::Release);
        TEST_MESSAGE_ID.load(Ordering::Acquire)
    }

    unsafe extern "C" fn hook_user_message(id: i16, callback: s2sdk::UserMessageCallback, mode: s2sdk::HookMode) -> bool {
        TEST_MESSAGE_ID_MATCH.store(id == TEST_MESSAGE_ID.load(Ordering::Acquire), Ordering::Release);
        TEST_CALLBACK_MATCH.store(
            std::ptr::fn_addr_eq(callback, on_text_msg as s2sdk::UserMessageCallback),
            Ordering::Release,
        );
        TEST_MODE_MATCH.store(mode == s2sdk::HookMode::Pre, Ordering::Release);
        TEST_HOOK_RESULT.load(Ordering::Acquire)
    }

    unsafe extern "C" fn unhook_user_message(id: i16, callback: s2sdk::UserMessageCallback, mode: s2sdk::HookMode) -> bool {
        TEST_MESSAGE_ID_MATCH.store(id == TEST_MESSAGE_ID.load(Ordering::Acquire), Ordering::Release);
        TEST_CALLBACK_MATCH.store(
            std::ptr::fn_addr_eq(callback, on_text_msg as s2sdk::UserMessageCallback),
            Ordering::Release,
        );
        TEST_MODE_MATCH.store(mode == s2sdk::HookMode::Pre, Ordering::Release);
        TEST_UNHOOK_RESULT.load(Ordering::Acquire)
    }

    unsafe extern "C" fn repeated_count(_: usize, field: &Str) -> i32 {
        TEST_COUNT_CALLS.fetch_add(1, Ordering::AcqRel);
        TEST_FIELD_MATCH.store(field.as_str() == PARAM, Ordering::Release);
        TEST_COUNT.load(Ordering::Acquire)
    }

    unsafe extern "C" fn get_repeated_string(_: usize, field: &Str, index: i32, out: &mut Str) -> bool {
        TEST_GET_CALLS.fetch_add(1, Ordering::AcqRel);
        TEST_FIELD_MATCH.store(field.as_str() == PARAM, Ordering::Release);
        TEST_INDEX_ZERO.store(index == 0, Ordering::Release);
        if !TEST_GET_RESULT.load(Ordering::Acquire) {
            return false;
        }
        *out = Str::from_str(*TEST_PARAM.lock().unwrap());
        true
    }

    struct TestImports {
        find: Option<s2sdk::_UserMessageFindMessageIdByName>,
        hook: Option<s2sdk::_HookUserMessage>,
        unhook: Option<s2sdk::_UnhookUserMessage>,
        count: Option<s2sdk::_UserMessageGetRepeatedFieldCount>,
        get: Option<s2sdk::_PbGetRepeatedString>,
        active: bool,
        panic_pending: bool,
        filter_enabled: bool,
        hooked: bool,
        message_id: i16,
    }

    impl TestImports {
        fn install() -> Self {
            crate::test_support::init_plugify_strings();
            let state = Self {
                find: unsafe { std::ptr::addr_of!(s2sdk::__s2sdk_UserMessageFindMessageIdByName).read() },
                hook: unsafe { std::ptr::addr_of!(s2sdk::__s2sdk_HookUserMessage).read() },
                unhook: unsafe { std::ptr::addr_of!(s2sdk::__s2sdk_UnhookUserMessage).read() },
                count: unsafe { std::ptr::addr_of!(s2sdk::__s2sdk_UserMessageGetRepeatedFieldCount).read() },
                get: unsafe { std::ptr::addr_of!(s2sdk::__s2sdk_PbGetRepeatedString).read() },
                active: crate::ACTIVE.swap(true, Ordering::AcqRel),
                panic_pending: crate::PANIC_PENDING.swap(false, Ordering::AcqRel),
                filter_enabled: FILTER_ENABLED.swap(false, Ordering::AcqRel),
                hooked: HOOKED.swap(false, Ordering::AcqRel),
                message_id: MESSAGE_ID.swap(0, Ordering::AcqRel),
            };
            unsafe {
                s2sdk::__s2sdk_UserMessageFindMessageIdByName = Some(find_message_id);
                s2sdk::__s2sdk_HookUserMessage = Some(hook_user_message);
                s2sdk::__s2sdk_UnhookUserMessage = Some(unhook_user_message);
                s2sdk::__s2sdk_UserMessageGetRepeatedFieldCount = Some(repeated_count);
                s2sdk::__s2sdk_PbGetRepeatedString = Some(get_repeated_string);
            }
            TEST_MESSAGE_ID.store(52, Ordering::Release);
            TEST_HOOK_RESULT.store(true, Ordering::Release);
            TEST_UNHOOK_RESULT.store(true, Ordering::Release);
            TEST_COUNT.store(1, Ordering::Release);
            TEST_GET_RESULT.store(true, Ordering::Release);
            TEST_COUNT_CALLS.store(0, Ordering::Release);
            TEST_GET_CALLS.store(0, Ordering::Release);
            TEST_CALLBACK_MATCH.store(false, Ordering::Release);
            TEST_MODE_MATCH.store(false, Ordering::Release);
            TEST_MESSAGE_ID_MATCH.store(false, Ordering::Release);
            TEST_NAME_MATCH.store(false, Ordering::Release);
            TEST_FIELD_MATCH.store(false, Ordering::Release);
            TEST_INDEX_ZERO.store(false, Ordering::Release);
            state
        }
    }

    impl Drop for TestImports {
        fn drop(&mut self) {
            unsafe {
                s2sdk::__s2sdk_UserMessageFindMessageIdByName = self.find;
                s2sdk::__s2sdk_HookUserMessage = self.hook;
                s2sdk::__s2sdk_UnhookUserMessage = self.unhook;
                s2sdk::__s2sdk_UserMessageGetRepeatedFieldCount = self.count;
                s2sdk::__s2sdk_PbGetRepeatedString = self.get;
            }
            crate::ACTIVE.store(self.active, Ordering::Release);
            crate::PANIC_PENDING.store(self.panic_pending, Ordering::Release);
            FILTER_ENABLED.store(self.filter_enabled, Ordering::Release);
            HOOKED.store(self.hooked, Ordering::Release);
            MESSAGE_ID.store(self.message_id, Ordering::Release);
        }
    }

    #[test]
    fn source_list_contains_the_39_legacy_award_keys() {
        let keys = LEGACY_AWARD_KEYS
            .lines()
            .filter(|line| line.starts_with("#Player_") || line.starts_with("#Team_"))
            .collect::<Vec<_>>();
        assert_eq!(keys.len(), 39);
        let unique = keys.iter().copied().collect::<std::collections::HashSet<_>>();
        assert_eq!(unique.len(), 39);
        assert!(keys.iter().all(|key| is_legacy_award_key(key)));
    }

    #[test]
    fn only_enabled_exact_legacy_award_keys_are_blocked() {
        let award = "#Team_Cash_Award_Loser_Bonus";
        assert!(should_block(true, award));
        assert!(!should_block(false, award));
        assert!(!should_block(
            true,
            "# TextMsg award and score keys matched against the first param string."
        ));
        assert!(!should_block(
            true,
            "# Compare these exact values against TextMsg's first repeated string argument."
        ));
        assert!(!should_block(
            true,
            "# SourceMod names that field \"params\"; the pinned CS2 protobuf field is \"param\"."
        ));
        assert!(!should_block(
            true,
            "# These are award/score notices only; no purchase-failure key was found in this source."
        ));
        assert!(!should_block(true, "#team_Cash_Award_Loser_Bonus"));
        assert!(!should_block(true, "#Team_Cash_Award_Loser_Bonus_extra"));
        assert!(!should_block(true, "#Team_Cash_Award_Loser_Bonus\0suffix"));
        assert!(!should_block(true, "#Cstrike_TitlesTXT_CT_cant_buy"));
        assert!(!should_block(true, ""));
    }

    #[test]
    fn callback_reads_only_param_zero_and_stops_only_exact_enabled_awards() {
        let _callbacks = crate::CALLBACK_TEST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let _stubs = TestImports::install();

        *TEST_PARAM.lock().unwrap() = "#Team_Cash_Award_Loser_Bonus";
        set_enabled(true);
        assert_eq!(unsafe { on_text_msg(0x1234) }, s2sdk::ResultType::Stop);
        assert_eq!(TEST_COUNT_CALLS.load(Ordering::Acquire), 1);
        assert_eq!(TEST_GET_CALLS.load(Ordering::Acquire), 1);
        assert!(TEST_FIELD_MATCH.load(Ordering::Acquire));
        assert!(TEST_INDEX_ZERO.load(Ordering::Acquire));

        for pass_key in [
            "# TextMsg award and score keys matched against the first param string.",
            "# Compare these exact values against TextMsg's first repeated string argument.",
            "# SourceMod names that field \"params\"; the pinned CS2 protobuf field is \"param\".",
            "# These are award/score notices only; no purchase-failure key was found in this source.",
            "#team_Cash_Award_Loser_Bonus",
            "#Team_Cash_Award_Loser_Bonus_extra",
            "#Team_Cash_Award_Loser_Bonus\0suffix",
            "#Cstrike_TitlesTXT_CT_cant_buy",
        ] {
            *TEST_PARAM.lock().unwrap() = pass_key;
            assert_eq!(unsafe { on_text_msg(0x1234) }, s2sdk::ResultType::Continue, "{pass_key:?}");
        }

        set_enabled(false);
        *TEST_PARAM.lock().unwrap() = "#Team_Cash_Award_Loser_Bonus";
        let get_calls = TEST_GET_CALLS.load(Ordering::Acquire);
        let count_calls = TEST_COUNT_CALLS.load(Ordering::Acquire);
        assert_eq!(unsafe { on_text_msg(0x1234) }, s2sdk::ResultType::Continue);
        assert_eq!(TEST_GET_CALLS.load(Ordering::Acquire), get_calls);
        assert_eq!(TEST_COUNT_CALLS.load(Ordering::Acquire), count_calls);

        set_enabled(true);
        TEST_COUNT.store(0, Ordering::Release);
        let get_calls = TEST_GET_CALLS.load(Ordering::Acquire);
        assert_eq!(unsafe { on_text_msg(0x1234) }, s2sdk::ResultType::Continue);
        assert_eq!(TEST_GET_CALLS.load(Ordering::Acquire), get_calls);
        TEST_COUNT.store(1, Ordering::Release);
        TEST_GET_RESULT.store(false, Ordering::Release);
        assert_eq!(unsafe { on_text_msg(0x1234) }, s2sdk::ResultType::Continue);
    }

    #[test]
    fn optional_import_and_hook_lifecycle_failures_preserve_recovery_state() {
        let _callbacks = crate::CALLBACK_TEST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let stubs = TestImports::install();

        unsafe { s2sdk::__s2sdk_PbGetRepeatedString = None };
        assert!(install().is_err(), "missing optional APIs must disable only this feature");
        assert!(!hooked());

        unsafe { s2sdk::__s2sdk_PbGetRepeatedString = Some(get_repeated_string) };
        TEST_HOOK_RESULT.store(false, Ordering::Release);
        assert!(install().is_err());
        assert!(!hooked());

        TEST_HOOK_RESULT.store(true, Ordering::Release);
        assert!(install().is_ok());
        assert!(hooked());
        assert_eq!(MESSAGE_ID.load(Ordering::Acquire), 52);
        assert!(TEST_NAME_MATCH.load(Ordering::Acquire));
        assert!(TEST_MESSAGE_ID_MATCH.load(Ordering::Acquire));
        assert!(TEST_CALLBACK_MATCH.load(Ordering::Acquire));
        assert!(TEST_MODE_MATCH.load(Ordering::Acquire));

        TEST_UNHOOK_RESULT.store(false, Ordering::Release);
        assert!(!uninstall());
        assert!(hooked());
        assert_eq!(MESSAGE_ID.load(Ordering::Acquire), 52);
        assert!(!FILTER_ENABLED.load(Ordering::Acquire));

        TEST_UNHOOK_RESULT.store(true, Ordering::Release);
        assert!(uninstall());
        assert!(!hooked());
        assert_eq!(MESSAGE_ID.load(Ordering::Acquire), 0);
        assert!(TEST_CALLBACK_MATCH.load(Ordering::Acquire));
        assert!(TEST_MODE_MATCH.load(Ordering::Acquire));
        drop(stubs);
    }
}
