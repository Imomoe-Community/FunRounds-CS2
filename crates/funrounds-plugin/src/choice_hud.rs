// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    custom_hud::{self, Bridge, OwnerState, PROVIDER_UNLOAD},
    imomoe_native_base, s2sdk,
};
use funrounds_core::{AbilityTone, PlayerTask};
use plugify::Str;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Mutex,
};

pub(super) struct Card {
    pub tone: AbilityTone,
    pub badge: String,
    pub title: String,
    pub description: String,
    pub hint: String,
}

pub(super) struct View {
    pub header: [String; 3],
    pub cards: Vec<Card>,
    pub skip: Option<String>,
    pub passive_hint: Option<String>,
    pub release: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pick {
    Card(usize),
    Random,
}

impl Pick {
    fn from_button(button: &str) -> Option<Self> {
        match button {
            "Card1" => Some(Self::Card(0)),
            "Card2" => Some(Self::Card(1)),
            "Card3" => Some(Self::Card(2)),
            "Card4" => Some(Self::Card(3)),
            "Skip" => Some(Self::Random),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CaptureToggleResult {
    NotOpen,
    Acquired,
    Released,
    BusyOtherHud,
    Unavailable,
}

#[derive(Clone)]
struct Lease {
    hud: u64,
    task: PlayerTask,
    base_subtitle: String,
    last_seconds: Option<u32>,
    passive_capable: bool,
    captured: bool,
}

static STATE: Mutex<OwnerState<Lease>> = Mutex::new(OwnerState::new());

pub(super) fn open(layout: &str, task: PlayerTask, view: &View, start_passive: bool) -> bool {
    let resource = Str::from_str(layout);
    let Some(bridge) = Bridge::probe().filter(|_| custom_hud::layout_mounted(&resource)) else {
        return false;
    };
    let Some(owner) = custom_hud::ensure_owner(&STATE, bridge, on_click, on_closed) else {
        return false;
    };
    let slot = task.player.slot;
    close_slot(slot);
    let hud = unsafe { (bridge.open)(owner, slot, &resource) };
    if hud == 0 {
        return false;
    }
    STATE.lock().unwrap().entries.push(Lease {
        hud,
        task,
        base_subtitle: crate::i18n::plain_text(&view.header[2]),
        last_seconds: None,
        passive_capable: start_passive || view.release.is_some(),
        captured: !start_passive,
    });
    if configure(bridge, hud, view, start_passive) {
        return true;
    }
    close_slot(slot);
    crate::logging::emit!(Warn, "choice_card", "HUD configuration failed slot={slot} hud={hud}");
    false
}

fn configure(bridge: Bridge, hud: u64, view: &View, start_passive: bool) -> bool {
    let class = |panel: &str, class: &str, enabled| unsafe { (bridge.set_class)(hud, &Str::from_str(panel), &Str::from_str(class), enabled) };
    let text = |panel: &str, name: &str, value: &str| unsafe {
        (bridge.set_text)(
            hud,
            &Str::from_str(panel),
            &Str::from_str(name),
            &Str::from_str(&crate::i18n::plain_text(value)),
        )
    };
    for ((panel, name), value) in [
        ("HeaderBadge", "header_badge"),
        ("HeaderTitle", "header_title"),
        ("HeaderSubtitle", "header_subtitle"),
    ]
    .into_iter()
    .zip(&view.header)
    {
        if !text(panel, name, value) {
            return false;
        }
    }
    for index in 1..=4 {
        let panel = format!("Card{index}");
        let Some(card) = view.cards.get(index - 1) else {
            if !class(&panel, "hidden", true) {
                return false;
            }
            continue;
        };
        for (label, variable, value) in [
            ("Badge", "badge", &card.badge),
            ("Title", "title", &card.title),
            ("Desc", "desc", &card.description),
            ("Hint", "hint", &card.hint),
        ] {
            if !text(&format!("Card{label}{index}"), &format!("card_{variable}_{index}"), value) {
                return false;
            }
        }
        let tone = match card.tone {
            AbilityTone::Positive => Some("tone-positive"),
            AbilityTone::Negative => Some("tone-negative"),
            AbilityTone::Wild => Some("tone-wild"),
            AbilityTone::Neutral => None,
        };
        if !tone.is_none_or(|tone| class(&panel, tone, true)) || !class(&panel, "hidden", false) {
            return false;
        }
    }
    let skip_ok = match &view.skip {
        Some(skip) => text("SkipText", "skip", skip) && class("Skip", "hidden", false),
        None => class("Skip", "hidden", true),
    };
    if !skip_ok {
        return false;
    }
    let release_ok = match &view.release {
        Some(release) => text("ReleaseText", "release", release) && class("Release", "hidden", false),
        None => class("Release", "hidden", true),
    };
    if !release_ok {
        return false;
    }
    let hint_ok = match &view.passive_hint {
        Some(hint) => text("PassiveHint", "passive_hint", hint) && class("PassiveHint", "hidden", false),
        None => class("PassiveHint", "hidden", true),
    };
    if !hint_ok {
        return false;
    }
    class("ChoiceRoot", "passive", start_passive) && class("ChoiceRoot", "hidden", false) && unsafe { (bridge.set_capture)(hud, !start_passive) }
}

fn close_where(matches: impl Fn(&Lease) -> bool) {
    custom_hud::close_matching(&STATE, |lease| lease.hud, matches);
}

pub(super) fn update_countdown(slot: i32, seconds: u32) {
    let update = {
        let mut state = STATE.lock().unwrap();
        state.owner.and_then(|(bridge, _)| {
            let lease = state.entries.iter_mut().find(|lease| lease.task.player.slot == slot)?;
            if lease.last_seconds == Some(seconds) {
                return None;
            }
            lease.last_seconds = Some(seconds);
            let base = custom_hud::strip_sentence_punct(&lease.base_subtitle);
            Some((bridge, lease.hud, format!("{base} · {seconds}s")))
        })
    };
    if let Some((bridge, hud, text)) = update
        && custom_hud::provider_loaded()
    {
        unsafe {
            (bridge.set_text)(
                hud,
                &Str::from_str("HeaderSubtitle"),
                &Str::from_str("header_subtitle"),
                &Str::from_str(&text),
            );
        }
    }
}

#[cfg(test)]
pub(super) fn is_open(slot: i32) -> bool {
    STATE.lock().unwrap().entries.iter().any(|lease| lease.task.player.slot == slot)
}

pub(super) fn is_captured(slot: i32) -> bool {
    let tracked = STATE
        .lock()
        .unwrap()
        .entries
        .iter()
        .find(|lease| lease.task.player.slot == slot)
        .is_some_and(|lease| lease.captured);
    if !tracked {
        return false;
    }
    if custom_hud::provider_072_loaded()
        && let Some(check) = unsafe { imomoe_native_base::__imomoe_native_base_HasHudCapture }
    {
        return unsafe { check(slot) };
    }
    true
}

pub(crate) fn has_passive_hud(slot: i32) -> bool {
    STATE
        .lock()
        .unwrap()
        .entries
        .iter()
        .any(|lease| lease.task.player.slot == slot && lease.passive_capable)
}

fn set_passive_capture(bridge: Bridge, hud: u64, slot: i32, captured: bool) -> bool {
    if !custom_hud::provider_loaded() {
        return false;
    }
    let ok =
        unsafe { (bridge.set_capture)(hud, captured) && (bridge.set_class)(hud, &Str::from_str("ChoiceRoot"), &Str::from_str("passive"), !captured) };
    if ok {
        let mut state = STATE.lock().unwrap();
        if let Some(lease) = state.entries.iter_mut().find(|lease| lease.hud == hud && lease.task.player.slot == slot) {
            lease.captured = captured;
        }
    }
    ok
}

pub(crate) fn toggle_passive_capture(slot: i32, acquire_only: bool) -> CaptureToggleResult {
    let (bridge, hud, tracked_captured) = {
        let state = STATE.lock().unwrap();
        let Some((bridge, _)) = state.owner else {
            return CaptureToggleResult::NotOpen;
        };
        let Some(lease) = state.entries.iter().find(|lease| lease.task.player.slot == slot && lease.passive_capable) else {
            return CaptureToggleResult::NotOpen;
        };
        (bridge, lease.hud, lease.captured)
    };
    if !custom_hud::provider_loaded() {
        return CaptureToggleResult::Unavailable;
    }
    let has_capture = if custom_hud::provider_072_loaded()
        && let Some(check) = unsafe { imomoe_native_base::__imomoe_native_base_HasHudCapture }
    {
        unsafe { check(slot) }
    } else {
        tracked_captured
    };

    if has_capture && tracked_captured {
        if acquire_only {
            return CaptureToggleResult::Acquired;
        }
        return if set_passive_capture(bridge, hud, slot, false) {
            CaptureToggleResult::Released
        } else {
            CaptureToggleResult::Unavailable
        };
    }
    if has_capture && !tracked_captured {
        let current_menu = unsafe { s2sdk::__s2sdk_GetClientMenu }.map_or(0, |get| unsafe { get(slot) });
        if !acquire_only || current_menu == 0 || crate::quick_defuse_hud::is_open(slot) {
            return CaptureToggleResult::BusyOtherHud;
        }
    }
    if crate::quick_defuse_hud::is_open(slot) {
        return CaptureToggleResult::BusyOtherHud;
    }
    if set_passive_capture(bridge, hud, slot, true) {
        CaptureToggleResult::Acquired
    } else {
        CaptureToggleResult::Unavailable
    }
}

pub(super) fn close_slot(slot: i32) {
    close_where(|lease| lease.task.player.slot == slot);
}

pub(super) fn close_all() {
    close_where(|_| true);
}

pub(super) fn unregister() {
    custom_hud::unregister(&STATE);
}

unsafe extern "C" fn on_closed(hud: u64, slot: i32, reason: i32) {
    if catch_unwind(AssertUnwindSafe(|| {
        let mut state = STATE.lock().unwrap();
        if reason == PROVIDER_UNLOAD {
            state.owner = None;
            state.entries.clear();
        } else {
            state.entries.retain(|lease| lease.hud != hud || lease.task.player.slot != slot);
        }
    }))
    .is_err()
    {
        crate::logging::emit!(Warn, "choice_card", "HUD close callback failed slot={slot} hud={hud}");
    }
}

unsafe extern "C" fn on_click(hud: u64, slot: i32, button: &Str) {
    if catch_unwind(AssertUnwindSafe(|| {
        if !crate::callbacks_active() {
            return;
        }
        if button.as_str() == "Release" {
            let passive_hud = {
                let state = STATE.lock().unwrap();
                state.owner.and_then(|(bridge, _)| {
                    state
                        .entries
                        .iter()
                        .any(|lease| lease.hud == hud && lease.task.player.slot == slot && lease.passive_capable)
                        .then_some(bridge)
                })
            };
            if let Some(bridge) = passive_hud {
                set_passive_capture(bridge, hud, slot, false);
            }
            return;
        }
        let Some(pick) = Pick::from_button(button.as_str()) else { return };
        let task = STATE
            .lock()
            .unwrap()
            .entries
            .iter()
            .find(|lease| lease.hud == hud && lease.task.player.slot == slot)
            .map(|lease| lease.task);
        if let Some(task) = task
            && let Ok(mut guard) = crate::RUNTIME.try_lock()
            && let Some(runtime) = guard.as_mut().filter(|runtime| runtime.on_game_thread())
        {
            runtime.choose_card(slot, task, pick);
        }
    }))
    .is_err()
    {
        crate::logging::emit!(Warn, "choice_card", "HUD click callback failed slot={slot} hud={hud}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    #[test]
    fn passive_capture_toggle_self_heals_and_respects_other_hud_capture() {
        let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        static CLIENT_MENU: AtomicU32 = AtomicU32::new(0);
        static REAL_CAPTURE: AtomicBool = AtomicBool::new(false);
        static PASSIVE_CLASS: AtomicBool = AtomicBool::new(false);
        static RELEASE_HIDDEN: AtomicBool = AtomicBool::new(true);
        static HINT_HIDDEN: AtomicBool = AtomicBool::new(true);

        unsafe extern "C" fn provider_loaded(_: plugify::StrView, _: plugify::StrView) -> bool {
            true
        }
        unsafe extern "C" fn read_vpk(path: &Str, search_path: &Str) -> Str {
            if search_path.as_str() == "GAME" && path.as_str() == "panorama/layout/custom_game/imomoe_ui/choice_card.vxml_c" {
                Str::from_str("compiled")
            } else {
                Str::new()
            }
        }
        unsafe extern "C" fn register(_: imomoe_native_base::HudClickCallback, _: imomoe_native_base::HudClosedCallback) -> u64 {
            11
        }
        unsafe extern "C" fn unregister_owner(_: u64) {}
        unsafe extern "C" fn open_hud(_: u64, slot: i32, _: &Str) -> u64 {
            if slot == 2 { 22 } else { 0 }
        }
        unsafe extern "C" fn close_hud(_: u64) {}
        unsafe extern "C" fn set_class(hud: u64, panel: &Str, class: &Str, enabled: bool) -> bool {
            if hud != 22 {
                return false;
            }
            match (panel.as_str(), class.as_str()) {
                ("ChoiceRoot", "passive") => PASSIVE_CLASS.store(enabled, Ordering::Relaxed),
                ("Release", "hidden") => RELEASE_HIDDEN.store(enabled, Ordering::Relaxed),
                ("PassiveHint", "hidden") => HINT_HIDDEN.store(enabled, Ordering::Relaxed),
                _ => {}
            }
            true
        }
        unsafe extern "C" fn set_text(hud: u64, _: &Str, _: &Str, _: &Str) -> bool {
            hud == 22
        }
        unsafe extern "C" fn set_capture(hud: u64, enabled: bool) -> bool {
            if hud == 22 {
                REAL_CAPTURE.store(enabled, Ordering::Relaxed);
                true
            } else {
                false
            }
        }
        unsafe extern "C" fn has_hud_capture(slot: i32) -> bool {
            slot == 2 && REAL_CAPTURE.load(Ordering::Relaxed)
        }
        unsafe extern "C" fn get_client_menu(slot: i32) -> s2sdk::MenuId {
            if slot == 2 { CLIENT_MENU.load(Ordering::Relaxed) } else { 0 }
        }

        struct Restore(bool);
        impl Drop for Restore {
            fn drop(&mut self) {
                unregister();
                crate::ACTIVE.store(self.0, Ordering::Relaxed);
                unsafe {
                    s2sdk::__s2sdk_ReadFileVPK = None;
                    s2sdk::__s2sdk_GetClientMenu = None;
                    imomoe_native_base::__imomoe_native_base_HudRegisterOwner = None;
                    imomoe_native_base::__imomoe_native_base_HudUnregisterOwner = None;
                    imomoe_native_base::__imomoe_native_base_HudOpen = None;
                    imomoe_native_base::__imomoe_native_base_HudClose = None;
                    imomoe_native_base::__imomoe_native_base_HudSetClass = None;
                    imomoe_native_base::__imomoe_native_base_HudSetText = None;
                    imomoe_native_base::__imomoe_native_base_HudSetCapture = None;
                    imomoe_native_base::__imomoe_native_base_HasHudCapture = None;
                }
            }
        }

        crate::test_support::init_plugify_strings();
        plugify::init_is_loaded(provider_loaded as *const () as usize);
        CLIENT_MENU.store(0, Ordering::Relaxed);
        REAL_CAPTURE.store(false, Ordering::Relaxed);
        PASSIVE_CLASS.store(false, Ordering::Relaxed);
        RELEASE_HIDDEN.store(true, Ordering::Relaxed);
        HINT_HIDDEN.store(true, Ordering::Relaxed);
        let prev_active = crate::ACTIVE.swap(true, Ordering::Relaxed);
        let _restore = Restore(prev_active);
        unsafe {
            s2sdk::__s2sdk_ReadFileVPK = Some(read_vpk);
            s2sdk::__s2sdk_GetClientMenu = Some(get_client_menu);
            imomoe_native_base::__imomoe_native_base_HudRegisterOwner = Some(register);
            imomoe_native_base::__imomoe_native_base_HudUnregisterOwner = Some(unregister_owner);
            imomoe_native_base::__imomoe_native_base_HudOpen = Some(open_hud);
            imomoe_native_base::__imomoe_native_base_HudClose = Some(close_hud);
            imomoe_native_base::__imomoe_native_base_HudSetClass = Some(set_class);
            imomoe_native_base::__imomoe_native_base_HudSetText = Some(set_text);
            imomoe_native_base::__imomoe_native_base_HudSetCapture = Some(set_capture);
            imomoe_native_base::__imomoe_native_base_HasHudCapture = Some(has_hud_capture);
        }
        let mut tracker = funrounds_core::PlayerTracker::default();
        tracker.connect(2);
        let task = PlayerTask {
            player: tracker.spawn(2, 1, 200).unwrap(),
            round: funrounds_core::v2::RoundController::new(None, funrounds_core::Capabilities::default())
                .unwrap()
                .generation(),
        };
        let view = View {
            header: ["ROUND CHOICE".into(), "Clutch comeback pick".into(), "Pick one".into()],
            cards: vec![
                Card {
                    tone: AbilityTone::Positive,
                    badge: "BONUS".into(),
                    title: "Card A".into(),
                    description: "Desc A".into(),
                    hint: "Click".into(),
                },
                Card {
                    tone: AbilityTone::Wild,
                    badge: "WILD".into(),
                    title: "Card B".into(),
                    description: "Desc B".into(),
                    hint: "Click".into(),
                },
            ],
            skip: Some("Skip".into()),
            passive_hint: Some("Press MOUSE3/F3/F4 or !pick".into()),
            release: Some("Release".into()),
        };

        assert!(open("panorama/layout/custom_game/imomoe_ui/choice_card.vxml_c", task, &view, true));
        assert!(is_open(2));
        assert!(has_passive_hud(2));
        assert!(!is_captured(2));
        assert!(PASSIVE_CLASS.load(Ordering::Relaxed));
        assert!(!RELEASE_HIDDEN.load(Ordering::Relaxed));
        assert!(!HINT_HIDDEN.load(Ordering::Relaxed));
        assert!(!REAL_CAPTURE.load(Ordering::Relaxed));

        // External non-menu HUD holds capture -> BusyOtherHud without stealing capture.
        REAL_CAPTURE.store(true, Ordering::Relaxed);
        assert_eq!(toggle_passive_capture(2, false), CaptureToggleResult::BusyOtherHud);
        assert_eq!(toggle_passive_capture(2, true), CaptureToggleResult::BusyOtherHud);

        // Free -> Acquire -> Self-heal after untracked NativeBase release -> Toggle back to passive.
        REAL_CAPTURE.store(false, Ordering::Relaxed);
        assert_eq!(toggle_passive_capture(2, false), CaptureToggleResult::Acquired);
        assert!(REAL_CAPTURE.load(Ordering::Relaxed));
        assert!(!PASSIVE_CLASS.load(Ordering::Relaxed));
        REAL_CAPTURE.store(false, Ordering::Relaxed);
        assert_eq!(toggle_passive_capture(2, false), CaptureToggleResult::Acquired);
        assert!(REAL_CAPTURE.load(Ordering::Relaxed));
        assert!(!PASSIVE_CLASS.load(Ordering::Relaxed));
        assert_eq!(toggle_passive_capture(2, false), CaptureToggleResult::Released);
        assert!(!REAL_CAPTURE.load(Ordering::Relaxed));
        assert!(PASSIVE_CLASS.load(Ordering::Relaxed));

        // S2SDK menu (!fr/!vote) holds capture: hotkey refuses (BusyOtherHud), explicit !pick takes over (Acquired).
        REAL_CAPTURE.store(true, Ordering::Relaxed);
        CLIENT_MENU.store(99, Ordering::Relaxed);
        assert_eq!(toggle_passive_capture(2, false), CaptureToggleResult::BusyOtherHud);
        assert_eq!(toggle_passive_capture(2, true), CaptureToggleResult::Acquired);
        assert!(!PASSIVE_CLASS.load(Ordering::Relaxed));
        CLIENT_MENU.store(0, Ordering::Relaxed);

        // Clicking Release folds back into compact passive mode without closing the offer.
        unsafe { on_click(22, 2, &Str::from_str("Release")) };
        assert!(is_open(2));
        assert!(!is_captured(2));
        assert!(!REAL_CAPTURE.load(Ordering::Relaxed));
        assert!(PASSIVE_CLASS.load(Ordering::Relaxed));

        // Retired HUD removes the lease cleanly.
        unsafe { on_closed(22, 2, 1) };
        assert!(!is_open(2));
        assert_eq!(toggle_passive_capture(2, false), CaptureToggleResult::NotOpen);
    }
}
