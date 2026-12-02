// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    fault::{Fault, Mechanism},
    imomoe_native_base,
};

pub(crate) fn sync_supported() -> bool {
    supports(unsafe { imomoe_native_base::__imomoe_native_base_HasReloadSyncSupport })
}

pub(crate) fn full_magazine_supported() -> bool {
    supports(unsafe { imomoe_native_base::__imomoe_native_base_HasFullMagazineReloadSupport })
}

fn supports(query: Option<unsafe extern "C" fn() -> bool>) -> bool {
    let setter = unsafe { imomoe_native_base::__imomoe_native_base_UpdateReloadPolicy };
    setter.is_some() && query.is_some_and(|query| unsafe { query() })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Policy {
    pub synchronize: bool,
    pub allow_full_magazine: bool,
}

impl Policy {
    pub(crate) const OFF: Self = Self {
        synchronize: false,
        allow_full_magazine: false,
    };
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Update {
    Failed,
    Settled,
    Draining,
}

fn set_native(policy: Policy, immediate: bool) -> Update {
    let setter = unsafe { imomoe_native_base::__imomoe_native_base_UpdateReloadPolicy };
    match setter.map(|set| unsafe { set(policy.synchronize, policy.allow_full_magazine, immediate) }) {
        Some(1) => Update::Settled,
        Some(2) => Update::Draining,
        _ => Update::Failed,
    }
}

/// Polls only during normal native drain; failed detach requires an explicit retry.
#[derive(Default)]
pub(crate) struct Reload {
    active: Policy,
    cleanup_pending: bool,
    draining: bool,
    retry_suppressed: bool,
}

impl Reload {
    pub(crate) fn is_clean(&self) -> bool {
        !self.cleanup_pending
    }

    pub(crate) fn retry_cleanup(&mut self) {
        self.retry_suppressed = false;
    }

    pub(crate) fn apply(&mut self, desired: Policy) -> Result<(), Fault> {
        self.apply_with(desired, set_native)
    }

    pub(crate) fn shutdown(&mut self) -> Result<(), Fault> {
        self.shutdown_with(set_native)
    }

    fn shutdown_with(&mut self, mut set: impl FnMut(Policy, bool) -> Update) -> Result<(), Fault> {
        if self.is_clean() || set(Policy::OFF, true) == Update::Settled {
            *self = Self::default();
            return Ok(());
        }
        self.retry_suppressed = true;
        // Native callbacks may still point into the plugin during unload.
        Err(Fault::global("weapon reload shutdown could not detach all callbacks"))
    }

    fn apply_with(&mut self, desired: Policy, mut set: impl FnMut(Policy, bool) -> Update) -> Result<(), Fault> {
        if self.retry_suppressed {
            // A prior native detach failed; don't republish policy over the old callbacks.
            return Err(Fault::global("weapon reload hook cleanup is unconfirmed"));
        }
        if !self.draining && desired == self.active && (desired != Policy::OFF || !self.cleanup_pending) {
            return Ok(());
        }
        self.active = Policy::OFF;
        self.cleanup_pending = true;
        match set(desired, false) {
            update @ (Update::Settled | Update::Draining) => {
                self.active = desired;
                self.draining = update == Update::Draining;
                self.cleanup_pending = desired != Policy::OFF || self.draining;
                return Ok(());
            }
            Update::Failed => self.draining = false,
        }
        if desired != Policy::OFF
            && let update @ (Update::Settled | Update::Draining) = set(Policy::OFF, false)
        {
            self.draining = update == Update::Draining;
            self.cleanup_pending = self.draining;
            let mechanism = if desired.allow_full_magazine {
                Mechanism::FullMagazineReload
            } else {
                Mechanism::ReloadSync
            };
            return Err(Fault::mechanism(mechanism, "native weapon reload policy could not be activated"));
        }
        self.retry_suppressed = true;
        // The off policy has not detached every callback.
        Err(Fault::global("weapon reload hook cleanup is unconfirmed"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fault::Scope;

    const SYNC: Policy = Policy {
        synchronize: true,
        allow_full_magazine: false,
    };
    const FULL: Policy = Policy {
        synchronize: false,
        allow_full_magazine: true,
    };

    #[test]
    fn policy_switches_independently_and_unchanged_policy_does_not_register_again() {
        let mut state = Reload::default();
        let mut calls = Vec::new();
        for desired in [SYNC, SYNC, FULL, Policy::OFF, Policy::OFF] {
            state
                .apply_with(desired, |policy, immediate| {
                    assert!(!immediate);
                    calls.push(policy);
                    Update::Settled
                })
                .unwrap();
        }
        assert_eq!(calls, [SYNC, FULL, Policy::OFF]);
        assert!(state.is_clean());
    }

    #[test]
    fn failed_activation_rolls_back_and_excludes_only_the_requested_capability() {
        for (policy, mechanism) in [(SYNC, Mechanism::ReloadSync), (FULL, Mechanism::FullMagazineReload)] {
            let mut state = Reload::default();
            let mut calls = Vec::new();
            let error = state
                .apply_with(policy, |next, _| {
                    calls.push(next);
                    if next == Policy::OFF { Update::Settled } else { Update::Failed }
                })
                .unwrap_err();
            assert_eq!(error.scope, Scope::Mechanism(mechanism));
            assert_eq!(calls, [policy, Policy::OFF]);
            assert!(state.is_clean());
        }
    }

    #[test]
    fn failed_detach_is_suppressed_until_explicit_cleanup_retry() {
        let mut state = Reload::default();
        state.apply_with(SYNC, |_, _| Update::Settled).unwrap();
        assert_eq!(state.apply_with(Policy::OFF, |_, _| Update::Failed).unwrap_err().scope, Scope::Global);
        assert!(!state.is_clean());
        state.apply_with(Policy::OFF, |_, _| panic!("must not retry each frame")).unwrap_err();
        state.retry_cleanup();
        state.apply_with(Policy::OFF, |_, _| Update::Settled).unwrap();
        assert!(state.is_clean());
    }

    #[test]
    fn normal_disable_polls_drain_but_shutdown_forces_detach() {
        let mut state = Reload::default();
        state.apply_with(FULL, |_, _| Update::Settled).unwrap();
        state.apply_with(Policy::OFF, |_, _| Update::Draining).unwrap();
        assert!(!state.is_clean());
        state.apply_with(Policy::OFF, |_, _| Update::Settled).unwrap();
        assert!(state.is_clean());
        state.apply_with(FULL, |_, _| Update::Settled).unwrap();
        state.apply_with(Policy::OFF, |_, _| Update::Draining).unwrap();
        state
            .shutdown_with(|policy, immediate| {
                assert_eq!(policy, Policy::OFF);
                assert!(immediate);
                Update::Settled
            })
            .unwrap();
        assert!(state.is_clean());
    }
}
