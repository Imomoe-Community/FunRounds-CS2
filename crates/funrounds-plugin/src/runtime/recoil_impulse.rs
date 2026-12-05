// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{Runtime, active_combat_phase};
use crate::{
    RUNTIME, callbacks_active,
    capability::Probe,
    contain_failure,
    fault::{Fault, Mechanism},
    game::LivePlayer,
    imomoe_native_base as native,
};
use std::panic::{AssertUnwindSafe, catch_unwind};

pub(super) fn probe(events: &super::EventCapabilities) -> Probe {
    let mut probe = crate::game::bot_takeover_probe();
    let (query, set) = unsafe {
        (
            native::__imomoe_native_base_HasRecoilImpulseSupport,
            native::__imomoe_native_base_SetRecoilImpulseCallback,
        )
    };
    probe.require(events.combat_events, "events:player_spawn/player_death");
    probe.require(events.round_prestart, "event:round_prestart");
    probe.require(query.is_some(), "import:HasRecoilImpulseSupport");
    probe.require(set.is_some(), "import:SetRecoilImpulseCallback");
    if let Some(query) = query {
        probe.require(unsafe { query() }, "native:recoil_impulse");
    }
    probe
}

#[derive(Default, PartialEq, Eq)]
pub(super) enum Hook {
    #[default]
    Off,
    Active,
    Cleanup,
}

impl Hook {
    pub(super) fn is_clean(&self) -> bool {
        *self == Self::Off
    }

    pub(super) fn apply(&mut self, enabled: bool) -> Result<(), Fault> {
        self.apply_with(enabled, |enabled| {
            unsafe { native::__imomoe_native_base_SetRecoilImpulseCallback }.is_some_and(|set| unsafe { set(enabled, factor) })
        })
    }

    fn apply_with(&mut self, enabled: bool, mut set: impl FnMut(bool) -> bool) -> Result<(), Fault> {
        if *self == Self::Cleanup {
            if !set(false) {
                return Err(Fault::mechanism(Mechanism::RecoilImpulse, "native recoil detour cleanup is unconfirmed"));
            }
            *self = Self::Off;
        }
        if enabled == (*self == Self::Active) {
            return Ok(());
        }
        *self = Self::Cleanup;
        if set(enabled) {
            *self = if enabled { Self::Active } else { Self::Off };
            return Ok(());
        }
        if enabled && set(false) {
            *self = Self::Off;
        }
        Err(Fault::mechanism(
            Mechanism::RecoilImpulse,
            if self.is_clean() {
                "could not activate the native recoil detours"
            } else {
                "native recoil detour cleanup is unconfirmed"
            },
        ))
    }
}

impl Runtime {
    fn current_recoil_factor(&self) -> Option<f32> {
        if !self.classic_enabled() || !active_combat_phase(self.controller.phase()) || !self.faults.capabilities().recoil_impulse {
            return None;
        }
        self.controller.current_mode()?.recoil_impulse_factor()
    }

    pub(super) fn sync_recoil_impulse(&mut self) -> Result<(), Fault> {
        self.recoil_impulse.apply(self.current_recoil_factor().is_some())
    }
}

// Native code first binds the exact synchronous shot, firearm, owner and aim service.
unsafe extern "C" fn factor(slot: i32, pawn_handle: i32, controller_handle: i32) -> f32 {
    catch_unwind(AssertUnwindSafe(|| {
        if !callbacks_active() {
            return None;
        }
        let guard = RUNTIME.try_lock().ok()?;
        let runtime = guard.as_ref()?;
        let scale = runtime.current_recoil_factor()?;
        let player = LivePlayer {
            slot,
            controller_handle,
            pawn_handle,
        };
        runtime.combat_task(player)?;
        (LivePlayer::resolve(slot) == Some(player)).then_some(scale)
    }))
    .unwrap_or_else(|_| {
        contain_failure("recoil impulse callback panic contained");
        None
    })
    .unwrap_or(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attach_is_idempotent_and_disable_detaches() {
        let mut hook = Hook::default();
        let mut calls = Vec::new();
        for enabled in [false, true, true, false, false] {
            hook.apply_with(enabled, |value| {
                calls.push(value);
                true
            })
            .unwrap();
        }
        assert_eq!(calls, [true, false]);
        assert!(hook.is_clean());
    }

    #[test]
    fn partial_attach_is_rolled_back_and_dirty_detach_is_retried() {
        let mut hook = Hook::default();
        let mut calls = Vec::new();
        assert!(
            hook.apply_with(true, |value| {
                calls.push(value);
                false
            })
            .is_err()
        );
        assert_eq!(calls, [true, false]);
        assert!(!hook.is_clean());
        hook.apply_with(false, |value| !value).unwrap();
        assert!(hook.is_clean());
    }
}
