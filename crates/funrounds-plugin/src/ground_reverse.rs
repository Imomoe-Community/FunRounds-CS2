// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::fault::{Fault, Mechanism};

pub fn available() -> bool {
    unsafe {
        match (
            crate::imomoe_native_base::__imomoe_native_base_HasGroundReverseSupport,
            crate::imomoe_native_base::__imomoe_native_base_SetGroundReverseActive,
        ) {
            (Some(query), Some(_)) => query(),
            _ => false,
        }
    }
}

fn set_native(active: bool, acceleration: f32) -> bool {
    unsafe { crate::imomoe_native_base::__imomoe_native_base_SetGroundReverseActive }.is_some_and(|set| unsafe { set(active, acceleration) })
}

#[derive(Default)]
pub struct GroundReverse {
    acceleration: Option<f32>,
    cleanup_pending: bool,
    retry_suppressed: bool,
}

impl GroundReverse {
    pub fn is_clean(&self) -> bool {
        !self.cleanup_pending
    }

    pub fn retry_cleanup(&mut self) {
        self.retry_suppressed = false;
    }

    pub fn apply(&mut self, acceleration: Option<f32>) -> Result<(), Fault> {
        self.apply_with(acceleration, set_native)
    }

    fn apply_with(&mut self, acceleration: Option<f32>, mut set: impl FnMut(bool, f32) -> bool) -> Result<(), Fault> {
        if self.retry_suppressed {
            // The last detach was unconfirmed; an old native callback may still be live.
            return Err(Fault::global("ground-reverse hook detach unconfirmed"));
        }
        if acceleration == self.acceleration && (acceleration.is_some() || !self.cleanup_pending) {
            return Ok(());
        }
        if let Some(value) = acceleration {
            // A failed registration can retain a partial native detour.
            self.cleanup_pending = true;
            if set(true, value) {
                self.acceleration = Some(value);
                return Ok(());
            }
            self.acceleration = None;
            if set(false, value) {
                self.cleanup_pending = false;
                return Err(Fault::mechanism(Mechanism::GroundReverse, "ground-reverse hook activation failed"));
            }
        } else {
            self.acceleration = None;
            if set(false, 5.5) {
                self.cleanup_pending = false;
                return Ok(());
            }
        }
        // The native callback may still be live. Retry only at an explicit disable/unload boundary.
        self.retry_suppressed = true;
        Err(Fault::global("ground-reverse hook detach unconfirmed"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fault::Scope;

    #[test]
    fn activation_changes_coefficient_without_repeating_unchanged_registration() {
        let mut state = GroundReverse::default();
        let mut calls = Vec::new();
        for desired in [Some(5.5), Some(5.5), Some(10.0), None, None] {
            state
                .apply_with(desired, |active, value| {
                    calls.push((active, value));
                    true
                })
                .unwrap();
        }
        assert_eq!(calls, [(true, 5.5), (true, 10.0), (false, 5.5)]);
        assert!(state.is_clean());
    }

    #[test]
    fn failed_activation_rolls_back_and_quarantines_only_the_reverse_capability() {
        let mut state = GroundReverse::default();
        let error = state.apply_with(Some(5.5), |active, _| !active).unwrap_err();
        assert_eq!(error.scope, Scope::Mechanism(Mechanism::GroundReverse));
        assert!(state.is_clean());
    }

    #[test]
    fn unconfirmed_detach_retains_ownership_until_explicit_retry_succeeds() {
        let mut state = GroundReverse::default();
        state.apply_with(Some(5.5), |_, _| true).unwrap();
        assert_eq!(state.apply_with(None, |_, _| false).unwrap_err().scope, Scope::Global);
        assert!(!state.is_clean());
        state
            .apply_with(None, |_, _| panic!("unchanged detach must not be retried per frame"))
            .unwrap_err();
        state.retry_cleanup();
        state.apply_with(None, |active, _| !active).unwrap();
        assert!(state.is_clean());
    }
}
