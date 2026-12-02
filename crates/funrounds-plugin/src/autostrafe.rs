// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::fault::{Fault, Mechanism};
use crate::{RUNTIME, callbacks_active, contain_failure, imomoe_native_base};
use std::panic::{AssertUnwindSafe, catch_unwind};

pub fn available() -> bool {
    unsafe {
        match (
            imomoe_native_base::__imomoe_native_base_HasAirMoveSupport,
            imomoe_native_base::__imomoe_native_base_SetAirMoveAssist,
        ) {
            (Some(query), Some(_)) => query(),
            _ => false,
        }
    }
}

pub(crate) fn player_bunnyhop_available() -> bool {
    unsafe {
        match (
            imomoe_native_base::__imomoe_native_base_HasPlayerAutoJumpSupport,
            imomoe_native_base::__imomoe_native_base_SetPlayerAutoJump,
        ) {
            (Some(query), Some(_)) => query(),
            _ => false,
        }
    }
}

pub(crate) fn player_ground_support_available() -> bool {
    unsafe {
        match (
            imomoe_native_base::__imomoe_native_base_HasPlayerGroundSupport,
            imomoe_native_base::__imomoe_native_base_SetPlayerGroundSupport,
        ) {
            (Some(query), Some(_)) => query(),
            _ => false,
        }
    }
}

#[derive(Default, PartialEq, Eq)]
pub enum MovementAssist {
    #[default]
    Detached,
    Attached,
    CleanupPending,
}

impl MovementAssist {
    pub fn is_clean(&self) -> bool {
        *self == Self::Detached
    }

    pub fn retry_cleanup(&mut self) {
        if *self == Self::CleanupPending {
            *self = Self::Attached;
        }
    }

    pub fn apply(&mut self, active: bool) -> Result<(), Fault> {
        self.apply_with(active, Mechanism::Autostrafe, "AirMove", |active| {
            imomoe_native_base::SetAirMoveAssist(active, assist)
        })
    }

    pub fn apply_pose(&mut self, active: bool) -> Result<(), Fault> {
        self.apply_with(active, Mechanism::ChickenPose, "PoseMove", |active| {
            imomoe_native_base::SetPoseMoveAssist(active, crate::chicken_motion::assist)
        })
    }

    pub(crate) fn apply_player_bunnyhop(&mut self, active: bool) -> Result<(), Fault> {
        self.apply_with(active, Mechanism::PlayerBunnyhop, "PlayerAutoJump", |active| {
            imomoe_native_base::SetPlayerAutoJump(active, auto_jump_eligible)
        })
    }

    pub(crate) fn apply_player_ground_support(&mut self, active: bool) -> Result<(), Fault> {
        self.apply_with(active, Mechanism::PlayerGroundAsWorld, "PlayerGroundSupport", |active| {
            imomoe_native_base::SetPlayerGroundSupport(active)
        })
    }

    fn apply_with(&mut self, active: bool, mechanism: Mechanism, name: &'static str, mut set: impl FnMut(bool) -> bool) -> Result<(), Fault> {
        if *self == Self::CleanupPending || active == (*self == Self::Attached) {
            return Ok(());
        }
        if active && set(true) {
            *self = Self::Attached;
            return Ok(());
        }
        if set(false) {
            *self = Self::Detached;
            return if active {
                Err(Fault::mechanism(mechanism, format!("{name} hook activation failed")))
            } else {
                Ok(())
            };
        }
        *self = Self::CleanupPending;
        // The native hook may still call into Rust after a failed detach.
        Err(Fault::global(format!("{name} hook detach unconfirmed")))
    }
}

unsafe extern "C" fn auto_jump_eligible(slot: i32, pawn: i32, controller: i32) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        callbacks_active()
            && RUNTIME.try_lock().is_ok_and(|guard| {
                guard
                    .as_ref()
                    .is_some_and(|runtime| runtime.player_bunnyhop_allowed(slot, pawn, controller))
            })
    }))
    .unwrap_or_else(|_| {
        contain_failure("Player auto-jump callback panic contained");
        false
    })
}

unsafe extern "C" fn assist(slot: i32, pawn: i32, controller: i32, yaw: f32, vx: f32, vy: f32, forward: &mut f32, left: &mut f32) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if !callbacks_active()
            || !RUNTIME
                .try_lock()
                .is_ok_and(|guard| guard.as_ref().is_some_and(|runtime| runtime.air_strafe_allowed(slot, pawn, controller)))
        {
            return false;
        }
        if let Some((f, l)) = funrounds_core::air_strafe_input(yaw, vx, vy) {
            (*forward, *left) = (f, l);
            true
        } else {
            false
        }
    }))
    .unwrap_or_else(|_| {
        contain_failure("AirMove assist callback panic contained");
        false
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fault::Scope;

    #[test]
    fn a_partial_activation_is_rolled_back_or_blocks_unload_until_detach_is_confirmed() {
        let mut state = MovementAssist::default();
        assert_eq!(
            state
                .apply_with(true, Mechanism::Autostrafe, "AirMove", |active| !active)
                .unwrap_err()
                .scope,
            Scope::Mechanism(Mechanism::Autostrafe)
        );
        assert!(state.is_clean());

        state.apply_with(true, Mechanism::Autostrafe, "AirMove", |active| active).unwrap();
        assert_eq!(
            state.apply_with(false, Mechanism::Autostrafe, "AirMove", |_| false).unwrap_err().scope,
            Scope::Global
        );
        assert!(!state.is_clean());
        state
            .apply_with(false, Mechanism::Autostrafe, "AirMove", |_| panic!("do not retry every tick"))
            .unwrap();
        state.retry_cleanup();
        state.apply_with(false, Mechanism::Autostrafe, "AirMove", |active| !active).unwrap();
        assert!(state.is_clean());
    }
}
