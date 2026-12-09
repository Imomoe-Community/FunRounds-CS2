// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    custom_hud::{self, Bridge, OwnerState, PROVIDER_UNLOAD},
    i18n, logging,
};
use funrounds_core::LogLevel;
use plugify::Str;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Mutex,
    time::{Duration, Instant},
};

pub(crate) const BANNER_LAYOUT: &str = "panorama/layout/custom_game/imomoe_ui/round_banner.vxml_c";
pub(crate) const BANNER_STYLE: &str = "panorama/styles/custom_game/imomoe_ui/round_banner.vcss_c";

pub(crate) struct BannerView {
    pub(crate) badge: String,
    pub(crate) meta: String,
    pub(crate) title: String,
    pub(crate) desc: String,
    pub(crate) grant: String,
    pub(crate) hint: String,
}

struct Session {
    hud: u64,
    slot: i32,
    expires_at: Instant,
}

static STATE: Mutex<OwnerState<Session>> = Mutex::new(OwnerState::new());

pub(crate) fn is_available() -> bool {
    Bridge::probe().is_some_and(|bridge| bridge.open_connection.is_some())
        && custom_hud::layout_mounted(&Str::from_str(BANNER_LAYOUT))
        && custom_hud::layout_mounted(&Str::from_str(BANNER_STYLE))
}

pub(crate) fn show(slot: i32, view: &BannerView, duration: Duration) -> bool {
    let Some(bridge) = Bridge::probe() else { return false };
    let Some(open_connection) = bridge.open_connection else {
        return false;
    };
    let resource = Str::from_str(BANNER_LAYOUT);
    if !custom_hud::layout_mounted(&resource) || !custom_hud::layout_mounted(&Str::from_str(BANNER_STYLE)) {
        return false;
    }
    close_slot(slot);
    let Some(owner) = custom_hud::ensure_owner(&STATE, bridge, on_click, on_closed) else {
        return false;
    };
    let hud = unsafe { open_connection(owner, slot, &resource) };
    if hud == 0 {
        logging::event(LogLevel::Warn, "round_banner", &format!("event=round_banner_open_failed slot={slot}"));
        return false;
    }
    STATE.lock().unwrap().entries.push(Session {
        hud,
        slot,
        expires_at: Instant::now() + duration,
    });
    if configure(bridge, hud, view) {
        return true;
    }
    close_matching(|s| s.hud == hud);
    logging::event(
        LogLevel::Warn,
        "round_banner",
        &format!("event=round_banner_config_failed slot={slot} hud={hud}"),
    );
    false
}

fn configure(bridge: Bridge, hud: u64, view: &BannerView) -> bool {
    let text = |panel: &str, var: &str, value: &str| {
        let plain = i18n::plain_text(value);
        unsafe { (bridge.set_text)(hud, &Str::from_str(panel), &Str::from_str(var), &Str::from_str(&plain)) }
    };
    let class = |panel: &str, name: &str, enabled: bool| unsafe { (bridge.set_class)(hud, &Str::from_str(panel), &Str::from_str(name), enabled) };

    if !text("BannerBadge", "banner_badge", &view.badge) || !text("BannerTitle", "banner_title", &view.title) {
        return false;
    }
    for (panel, var, value) in [
        ("BannerMeta", "banner_meta", view.meta.as_str()),
        ("BannerDesc", "banner_desc", view.desc.as_str()),
        ("BannerGrant", "banner_grant", view.grant.as_str()),
        ("BannerHint", "banner_hint", view.hint.as_str()),
    ] {
        let hidden = value.trim().is_empty();
        if (!hidden && !text(panel, var, value)) || !class(panel, "hidden", hidden) {
            return false;
        }
    }
    class("BannerRoot", "hidden", false)
}

pub(crate) fn update_grant(slot: i32, grant: &str) {
    let target = {
        let state = STATE.lock().unwrap();
        let Some((bridge, _)) = state.owner else { return };
        let Some(session) = state.entries.iter().find(|s| s.slot == slot) else {
            return;
        };
        (bridge, session.hud)
    };
    if !custom_hud::provider_loaded() {
        return;
    }
    let (bridge, hud) = target;
    let plain = i18n::plain_text(grant);
    let hidden = plain.trim().is_empty();
    unsafe {
        if !hidden {
            let _ = (bridge.set_text)(hud, &Str::from_str("BannerGrant"), &Str::from_str("banner_grant"), &Str::from_str(&plain));
        }
        let _ = (bridge.set_class)(hud, &Str::from_str("BannerGrant"), &Str::from_str("hidden"), hidden);
    }
}

pub(crate) fn tick() {
    let now = Instant::now();
    close_matching(|s| now >= s.expires_at);
}

pub(crate) fn close_slot(slot: i32) {
    close_matching(|s| s.slot == slot);
}

pub(crate) fn close_all() {
    close_matching(|_| true);
}

pub(crate) fn unregister() {
    custom_hud::unregister(&STATE);
}

fn close_matching(matches: impl Fn(&Session) -> bool) {
    custom_hud::close_matching(&STATE, |s| s.hud, matches);
}

unsafe extern "C" fn on_closed(hud: u64, slot: i32, reason: i32) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let mut state = STATE.lock().unwrap();
        if reason == PROVIDER_UNLOAD {
            state.owner = None;
            state.entries.clear();
        } else {
            state.entries.retain(|s| s.hud != hud || s.slot != slot);
        }
    }));
}

unsafe extern "C" fn on_click(_hud: u64, _slot: i32, _button: &Str) {}
