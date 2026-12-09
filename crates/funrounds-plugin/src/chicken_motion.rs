// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{RUNTIME, callbacks_active, contain_failure};
use funrounds_core::v2::mechanisms::ChickenPoseSettings;
use std::panic::{AssertUnwindSafe, catch_unwind};

pub(crate) const JUMP: u64 = 1 << 1;
const DUCK: u64 = 1 << 2;
const BACK: u64 = 1 << 4;
const USE: u64 = 1 << 5;
const WALK: u64 = 1 << 16;
fn restrict(settings: ChickenPoseSettings, buttons: u64, grounded: bool, forward: f32, vertical: f32) -> (f32, f32) {
    let speed = if buttons & (WALK | DUCK) != 0 {
        settings.walk_speed
    } else {
        settings.run_speed
    };
    let forward = if forward < 0.0 && buttons & (BACK | USE) != (BACK | USE) {
        0.0
    } else {
        forward.clamp(-speed, speed)
    };
    let vertical = if !grounded && buttons & JUMP != 0 {
        vertical.max(-settings.air_glide_max_fall_speed)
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
        if let Some(settings) = chicken {
            (*forward, *vertical) = restrict(settings, buttons, grounded, *forward, *vertical);
            if settings.disable_strafe {
                *side = 0.0;
            }
        }
        if zero_speed {
            // Suppress directional intent, not velocity: jumps, knockback and grapples survive.
            *forward = 0.0;
            *side = 0.0;
        }
        chicken.is_some() || zero_speed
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
        assert_eq!(restrict(ChickenPoseSettings::default(), BACK, true, -240.0, 0.0).0, 0.0);
        assert_eq!(restrict(ChickenPoseSettings::default(), USE, true, -240.0, 0.0).0, 0.0);
        assert_eq!(restrict(ChickenPoseSettings::default(), BACK | USE, true, -240.0, 0.0).0, -102.0);
        assert_eq!(restrict(ChickenPoseSettings::default(), 0, true, 240.0, 0.0).0, 102.0);
        assert_eq!(restrict(ChickenPoseSettings::default(), WALK, true, 240.0, 0.0).0, 6.5);
        assert_eq!(restrict(ChickenPoseSettings::default(), DUCK, true, 240.0, 0.0).0, 6.5);
    }

    #[test]
    fn glide_limits_descent_only_while_holding_jump_in_air() {
        assert_eq!(restrict(ChickenPoseSettings::default(), 0, false, 0.0, -240.0).1, -240.0);
        assert_eq!(restrict(ChickenPoseSettings::default(), JUMP, true, 0.0, -240.0).1, -240.0);
        assert_eq!(restrict(ChickenPoseSettings::default(), JUMP, false, 0.0, 140.0).1, 140.0);
        assert_eq!(restrict(ChickenPoseSettings::default(), JUMP, false, 0.0, -240.0).1, -100.0);
        let configured = ChickenPoseSettings {
            walk_speed: 21.0,
            air_glide_max_fall_speed: 32.0,
            ..Default::default()
        };
        assert_eq!(restrict(configured, WALK | JUMP, false, 100.0, -200.0), (21.0, -32.0));
    }
}
