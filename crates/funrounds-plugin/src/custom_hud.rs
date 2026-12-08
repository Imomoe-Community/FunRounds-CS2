// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{choice_hud, imomoe_native_base, menu, quick_defuse_hud, s2sdk};
use plugify::{Str, StrView};
use std::sync::Mutex;

pub(super) const PROVIDER_UNLOAD: i32 = 8;

#[derive(Clone, Copy)]
pub(super) struct Bridge {
    pub(super) register: imomoe_native_base::_HudRegisterOwner,
    pub(super) unregister: imomoe_native_base::_HudUnregisterOwner,
    pub(super) open: imomoe_native_base::_HudOpen,
    pub(super) open_connection: Option<imomoe_native_base::_HudOpenConnection>,
    pub(super) close: imomoe_native_base::_HudClose,
    pub(super) set_class: imomoe_native_base::_HudSetClass,
    pub(super) set_text: imomoe_native_base::_HudSetText,
    pub(super) set_capture: imomoe_native_base::_HudSetCapture,
}

impl Bridge {
    pub(super) fn probe() -> Option<Self> {
        // Plugify binds imports before gameplay starts; reads stay on the game thread.
        let (register, unregister, open, close, set_class, set_text, set_capture) = unsafe {
            (
                imomoe_native_base::__imomoe_native_base_HudRegisterOwner?,
                imomoe_native_base::__imomoe_native_base_HudUnregisterOwner?,
                imomoe_native_base::__imomoe_native_base_HudOpen?,
                imomoe_native_base::__imomoe_native_base_HudClose?,
                imomoe_native_base::__imomoe_native_base_HudSetClass?,
                imomoe_native_base::__imomoe_native_base_HudSetText?,
                imomoe_native_base::__imomoe_native_base_HudSetCapture?,
            )
        };
        if !provider_loaded() {
            return None;
        }
        let open_connection = if provider_072_loaded() {
            unsafe { imomoe_native_base::__imomoe_native_base_HudOpenConnection }
        } else {
            None
        };
        Some(Self {
            register,
            unregister,
            open,
            open_connection,
            close,
            set_class,
            set_text,
            set_capture,
        })
    }
}

pub(super) fn provider_loaded() -> bool {
    // The Rust module can leave import slots populated after provider unload.
    plugify::is_loaded(StrView::new("imomoe_native_base"), StrView::new(">=0.7.0"))
}

pub(super) fn provider_072_loaded() -> bool {
    plugify::is_loaded(StrView::new("imomoe_native_base"), StrView::new(">=0.7.2"))
}

pub(super) fn layout_mounted(resource: &Str) -> bool {
    unsafe { s2sdk::__s2sdk_ReadFileVPK }.is_some_and(|read| !unsafe { read(resource, &Str::from_str("GAME")) }.is_empty())
}

pub(super) fn has_hud_capture(slot: i32) -> bool {
    if let Some(check) = unsafe { imomoe_native_base::__imomoe_native_base_HasHudCapture }
        && provider_072_loaded()
    {
        return unsafe { check(slot) };
    }
    quick_defuse_hud::is_open(slot) || choice_hud::is_captured(slot) || menu::is_open(slot)
}

pub(super) fn strip_sentence_punct(text: &str) -> &str {
    text.trim_end().trim_end_matches(['。', '.']).trim_end()
}

pub(super) struct OwnerState<T> {
    pub(super) owner: Option<(Bridge, u64)>,
    pub(super) entries: Vec<T>,
}

impl<T> OwnerState<T> {
    pub(super) const fn new() -> Self {
        Self {
            owner: None,
            entries: Vec::new(),
        }
    }
}

pub(super) fn ensure_owner<T>(
    state: &Mutex<OwnerState<T>>,
    bridge: Bridge,
    on_click: imomoe_native_base::HudClickCallback,
    on_closed: imomoe_native_base::HudClosedCallback,
) -> Option<u64> {
    if let Some((_, owner)) = state.lock().unwrap().owner {
        return Some(owner);
    }
    let owner = unsafe { (bridge.register)(on_click, on_closed) };
    if owner == 0 {
        return None;
    }
    let mut guard = state.lock().unwrap();
    if let Some((_, existing)) = guard.owner {
        return Some(existing);
    }
    guard.owner = Some((bridge, owner));
    Some(owner)
}

pub(super) fn close_matching<T>(state: &Mutex<OwnerState<T>>, hud_of: impl Fn(&T) -> u64, matches: impl Fn(&T) -> bool) {
    let (close, huds) = {
        let mut guard = state.lock().unwrap();
        let close = guard.owner.map(|(bridge, _)| bridge.close);
        let huds = guard
            .entries
            .extract_if(.., |entry| matches(entry))
            .map(|entry| hud_of(&entry))
            .collect::<Vec<_>>();
        (close, huds)
    };
    if let Some(close) = close
        && !huds.is_empty()
        && provider_loaded()
    {
        for hud in huds {
            unsafe { close(hud) };
        }
    }
}

pub(super) fn unregister<T>(state: &Mutex<OwnerState<T>>) {
    let owner = state.lock().unwrap().owner.take();
    if let Some((bridge, owner)) = owner {
        if provider_loaded() {
            unsafe { (bridge.unregister)(owner) };
        }
        let mut guard = state.lock().unwrap();
        guard.owner = None;
        guard.entries.clear();
    }
}
