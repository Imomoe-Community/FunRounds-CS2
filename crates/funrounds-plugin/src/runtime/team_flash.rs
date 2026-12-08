// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{Runtime, active_combat_phase};
use crate::{
    capability::Probe,
    fault::{Fault, Mechanism},
    imomoe_native_base as native,
};

pub(super) fn probe() -> Probe {
    let mut probe = Probe::default();
    let (query, set) = unsafe {
        (
            native::__imomoe_native_base_HasTeamFlashProtectionSupport,
            native::__imomoe_native_base_SetTeamFlashProtection,
        )
    };
    probe.require(query.is_some(), "import:HasTeamFlashProtectionSupport");
    probe.require(set.is_some(), "import:SetTeamFlashProtection");
    if let (Some(query), Some(_)) = (query, set) {
        probe.require(unsafe { query() }, "native:team_flash");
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
        self.apply_with(enabled, |active| {
            unsafe { native::__imomoe_native_base_SetTeamFlashProtection }.is_some_and(|set| unsafe { set(active) })
        })
    }

    fn apply_with(&mut self, enabled: bool, mut set: impl FnMut(bool) -> bool) -> Result<(), Fault> {
        let unconfirmed = || Fault::mechanism(Mechanism::TeamFlash, "native team flash cleanup is unconfirmed");
        if *self == Self::Cleanup {
            if !set(false) {
                return Err(unconfirmed());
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
            return Err(Fault::mechanism(Mechanism::TeamFlash, "could not activate native team flash protection"));
        }
        Err(unconfirmed())
    }
}

impl Runtime {
    pub(super) fn sync_team_flash(&mut self) -> Result<(), Fault> {
        let active = self.classic_enabled()
            && self.faults.capabilities().team_flash
            && active_combat_phase(self.controller.phase())
            && self.controller.current_mode().is_some_and(funrounds_core::v2::Mode::no_team_flash);
        self.team_flash.apply(active)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fault::Scope;

    #[test]
    fn enabled_is_idempotent_and_disable_releases() {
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
    fn failed_activation_rolls_back_and_unconfirmed_cleanup_retries_before_enabling() {
        let mut hook = Hook::default();
        let mut calls = Vec::new();
        let error = hook
            .apply_with(true, |value| {
                calls.push(value);
                !value
            })
            .unwrap_err();
        assert_eq!(error.scope, Scope::Mechanism(Mechanism::TeamFlash));
        assert_eq!(calls, [true, false]);
        assert!(hook.is_clean());

        calls.clear();
        assert!(hook.apply_with(true, |_| false).is_err());
        assert!(!hook.is_clean());
        assert!(hook.apply_with(false, |_| false).is_err());
        hook.apply_with(true, |value| {
            calls.push(value);
            true
        })
        .unwrap();
        assert_eq!(calls, [false, true]);
    }
}
