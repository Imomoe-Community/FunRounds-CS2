// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{RUNTIME, callbacks_active, contain_failure};
use std::panic::{AssertUnwindSafe, catch_unwind};

pub(crate) const JUMP: u64 = 1 << 1;
const DUCK: u64 = 1 << 2;
const BACK: u64 = 1 << 4;
const USE: u64 = 1 << 5;
const WALK: u64 = 1 << 16;
pub(crate) const WALK_SPEED: f32 = 6.5;

fn restrict(buttons: u64, grounded: bool, forward: f32, vertical: f32) -> (f32, f32) {
    let speed = if buttons & (WALK | DUCK) != 0 { WALK_SPEED } else { 102.0 };
    let forward = if forward < 0.0 && buttons & (BACK | USE) != (BACK | USE) {
        0.0
    } else {
        forward.clamp(-speed, speed)
    };
    let vertical = if !grounded && buttons & JUMP != 0 {
        vertical.max(-100.0)
    } else {
        vertical
    };
    (forward, vertical)
}

pub(crate) unsafe extern "C" fn assist(
    slot: i32,
    pawn: i32,
    controller: i32,
    buttons: u64,
    grounded: bool,
    forward: &mut f32,
    side: &mut f32,
    vertical: &mut f32,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if !callbacks_active() {
            return false;
        }
        let policy = RUNTIME
            .try_lock()
            .ok()
            .and_then(|guard| guard.as_ref()?.pose_motion_for(slot, pawn, controller));
        let Some((chicken, zero_speed)) = policy else { return false };
        if chicken {
            (*forward, *vertical) = restrict(buttons, grounded, *forward, *vertical);
            *side = 0.0;
        }
        if zero_speed {
            // Suppress directional intent, not velocity: jumps, knockback and grapples survive.
            *forward = 0.0;
            *side = 0.0;
        }
        chicken || zero_speed
    }))
    .unwrap_or_else(|_| {
        contain_failure("player movement callback panic contained");
        false
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_gates_backwards_only_on_use_and_caps_ground_speed() {
        assert_eq!(restrict(BACK, true, -240.0, 0.0).0, 0.0);
        assert_eq!(restrict(USE, true, -240.0, 0.0).0, 0.0);
        assert_eq!(restrict(BACK | USE, true, -240.0, 0.0).0, -102.0);
        assert_eq!(restrict(0, true, 240.0, 0.0).0, 102.0);
        assert_eq!(restrict(WALK, true, 240.0, 0.0).0, 6.5);
        assert_eq!(restrict(DUCK, true, 240.0, 0.0).0, 6.5);
    }

    #[test]
    fn glide_limits_descent_only_while_holding_jump_in_air() {
        assert_eq!(restrict(0, false, 0.0, -240.0).1, -240.0);
        assert_eq!(restrict(JUMP, true, 0.0, -240.0).1, -240.0);
        assert_eq!(restrict(JUMP, false, 0.0, 140.0).1, 140.0);
        assert_eq!(restrict(JUMP, false, 0.0, -240.0).1, -100.0);
    }
}
