// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    bombs::WireColor,
    custom_hud::{self, Bridge, OwnerState, PROVIDER_UNLOAD},
    i18n, imomoe_native_base, logging,
};
use funrounds_core::{LogLevel, PlayerTask, QuickDefuseSettings};
use plugify::Str;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Mutex,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum View {
    Plant,
    Defuse { bomb: i32, kit: bool },
}

impl View {
    fn texts(self) -> [&'static str; 3] {
        match self {
            Self::Plant => ["wire.hud.plant.badge", "wire.hud.plant.title", "wire.hud.plant.subtitle"],
            Self::Defuse { kit, .. } => [
                "wire.hud.defuse.badge",
                "wire.hud.defuse.title",
                if kit {
                    "wire.hud.defuse.subtitle_kit"
                } else {
                    "wire.hud.defuse.subtitle_no_kit"
                },
            ],
        }
    }
}

#[derive(Clone)]
struct Session {
    hud: u64,
    task: PlayerTask,
    view: View,
    base_subtitle: String,
    last_seconds: Option<u32>,
}

// HudClose and HudSetCapture can synchronously retire a lease while RUNTIME is
// locked. Never hold the separate lease lock across a NativeBase call.
static STATE: Mutex<OwnerState<Session>> = Mutex::new(OwnerState::new());

pub(super) fn open(bridge: Bridge, settings: &QuickDefuseSettings, task: PlayerTask, view: View, text: impl Fn(&'static str) -> String) {
    let slot = task.player.slot;
    let resource = Str::from_str(&settings.layout_resource);
    if !custom_hud::layout_mounted(&resource) {
        logging::event(
            LogLevel::Warn,
            "quick_defuse",
            &format!(
                "event=quick_defuse_layout_unavailable slot={slot} layout={} (not mounted in GAME)",
                settings.layout_resource
            ),
        );
        return;
    }
    close_slot(slot);
    let Some(owner) = custom_hud::ensure_owner(&STATE, bridge, on_click, on_closed) else {
        warn(slot, 0, "register owner");
        return;
    };
    let hud = unsafe { (bridge.open)(owner, slot, &resource) };
    if hud == 0 {
        warn(slot, hud, "open");
        return;
    }
    let base_subtitle = i18n::plain_text(&text(view.texts()[2]));
    STATE.lock().unwrap().entries.push(Session {
        hud,
        task,
        view,
        base_subtitle,
        last_seconds: None,
    });

    if let Err(step) = configure(bridge, hud, view, text) {
        close_matching(|session| session.hud == hud);
        warn(slot, hud, step);
    }
}

fn configure(bridge: Bridge, hud: u64, view: View, text: impl Fn(&'static str) -> String) -> Result<(), &'static str> {
    let [badge, title, subtitle] = view.texts();
    for (panel, variable, key) in [
        ("Badge", "badge", badge),
        ("Title", "title", title),
        ("Subtitle", "subtitle", subtitle),
        ("WireBlueText", "wire_blue", WireColor::Blue.text_key()),
        ("WireYellowText", "wire_yellow", WireColor::Yellow.text_key()),
        ("WireRedText", "wire_red", WireColor::Red.text_key()),
        ("WireGreenText", "wire_green", WireColor::Green.text_key()),
        ("IgnoreText", "ignore", "wire.hud.ignore"),
    ] {
        let value = i18n::plain_text(&text(key));
        if !unsafe { (bridge.set_text)(hud, &Str::from_str(panel), &Str::from_str(variable), &Str::from_str(&value)) } {
            return Err(panel);
        }
    }
    let root = Str::from_str("QuickDefuseRoot");
    for (class, enabled) in [
        ("mode-plant", view == View::Plant),
        ("mode-defuse", matches!(view, View::Defuse { .. })),
        ("has-kit", matches!(view, View::Defuse { kit: true, .. })),
        ("no-kit", matches!(view, View::Defuse { kit: false, .. })),
        ("hidden", false),
    ] {
        if !unsafe { (bridge.set_class)(hud, &root, &Str::from_str(class), enabled) } {
            return Err(class);
        }
    }
    if !unsafe { (bridge.set_capture)(hud, true) } {
        return Err("capture");
    }
    Ok(())
}

fn warn(slot: i32, hud: u64, step: &str) {
    logging::event(
        LogLevel::Warn,
        "quick_defuse",
        &format!("event=quick_defuse_hud_failed slot={slot} hud={hud} step={step}"),
    );
}

fn close_matching(matches: impl Fn(&Session) -> bool) {
    custom_hud::close_matching(&STATE, |session| session.hud, matches);
}

pub(super) fn close_slot(slot: i32) {
    close_matching(|session| session.task.player.slot == slot);
}

pub(super) fn close_defuse_for_slot(slot: i32) {
    close_matching(|session| session.task.player.slot == slot && matches!(session.view, View::Defuse { .. }));
}

pub(super) fn update_countdown(slot: i32, seconds: u32) {
    let update = {
        let mut state = STATE.lock().unwrap();
        let Some((bridge, _)) = state.owner else { return };
        let Some(session) = state
            .entries
            .iter_mut()
            .find(|session| session.task.player.slot == slot && matches!(session.view, View::Plant | View::Defuse { .. }))
        else {
            return;
        };
        if session.last_seconds == Some(seconds) {
            return;
        }
        session.last_seconds = Some(seconds);
        let base = custom_hud::strip_sentence_punct(&session.base_subtitle);
        (bridge, session.hud, format!("{base} · {seconds}s"))
    };
    if custom_hud::provider_loaded() {
        let (bridge, hud, text) = update;
        unsafe {
            (bridge.set_text)(hud, &Str::from_str("Subtitle"), &Str::from_str("subtitle"), &Str::from_str(&text));
        }
    }
}

pub(super) fn is_open(slot: i32) -> bool {
    STATE.lock().unwrap().entries.iter().any(|session| session.task.player.slot == slot)
}

pub(super) fn close_plant_for_slot(slot: i32) {
    close_matching(|session| session.task.player.slot == slot && session.view == View::Plant);
}

pub(super) fn close_bomb(handle: i32) {
    close_matching(|session| matches!(session.view, View::Defuse { bomb, .. } if bomb == handle));
}

pub(super) fn close_all() {
    close_matching(|_| true);
}

pub(super) fn unregister() {
    custom_hud::unregister(&STATE);
}

fn take_session(hud: u64, slot: i32) -> Option<(imomoe_native_base::_HudClose, Session)> {
    let mut state = STATE.lock().unwrap();
    let close = state.owner?.0.close;
    let index = state
        .entries
        .iter()
        .position(|session| session.hud == hud && session.task.player.slot == slot)?;
    Some((close, state.entries.swap_remove(index)))
}

fn select(hud: u64, slot: i32, button: &str) -> Option<(Session, Option<WireColor>)> {
    let wire = match button {
        "WireBlue" => Some(WireColor::Blue),
        "WireYellow" => Some(WireColor::Yellow),
        "WireRed" => Some(WireColor::Red),
        "WireGreen" => Some(WireColor::Green),
        "Ignore" => None,
        _ => return None,
    };
    let (close, session) = take_session(hud, slot)?;
    unsafe { close(hud) };
    Some((session, wire))
}

unsafe extern "C" fn on_closed(hud: u64, slot: i32, reason: i32) {
    if catch_unwind(AssertUnwindSafe(|| {
        if take_session(hud, slot).is_some() && reason == PROVIDER_UNLOAD {
            let mut state = STATE.lock().unwrap();
            state.owner = None;
            state.entries.clear();
        }
    }))
    .is_err()
    {
        crate::contain_failure("QuickDefuse HUD close callback panic contained");
    }
}

unsafe extern "C" fn on_click(hud: u64, slot: i32, button: &Str) {
    if catch_unwind(AssertUnwindSafe(|| {
        if !crate::callbacks_active() {
            return;
        }
        let Some((session, wire)) = select(hud, slot, button.as_str()) else {
            return;
        };
        let Ok(mut guard) = crate::RUNTIME.try_lock() else {
            warn(slot, hud, "dispatch click while runtime is busy");
            return;
        };
        if let Some(runtime) = guard.as_mut() {
            assert!(runtime.on_game_thread(), "QuickDefuse callback is not on the game thread");
            runtime.quick_defuse_click(session.task, session.view, wire, hud);
        }
    }))
    .is_err()
    {
        crate::contain_failure("QuickDefuse HUD click callback panic contained");
    }
}
