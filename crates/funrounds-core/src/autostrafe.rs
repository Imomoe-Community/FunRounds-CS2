// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::f32::consts::{PI, TAU};

/// The native AirMove step consumes forward and left input relative to aim.
pub fn air_strafe_input(yaw: f32, vx: f32, vy: f32) -> Option<(f32, f32)> {
    let aim = yaw.to_radians();
    let speed = vx.hypot(vy);
    if !aim.is_finite() || !speed.is_finite() {
        return None;
    }
    let heading = vy.atan2(vx);
    let turn = (aim - heading + PI).rem_euclid(TAU) - PI;
    let wish = if speed < 30.0 {
        aim
    } else {
        heading + (20.0 / speed).acos().copysign(turn)
    };
    let (left, forward) = (wish - aim).sin_cos();
    Some((200.0 * forward, 200.0 * left))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_view_gets_lateral_input_at_aligned_velocity() {
        for (yaw, vx) in [(0.0, 200.0), (-180.0, -200.0)] {
            for offset in [-1.0, 0.0, 1.0] {
                let (forward, left) = air_strafe_input(yaw + offset, vx, 0.0).unwrap();
                assert!(forward > 0.0 && left.abs() > 190.0);
            }
        }
    }

    #[test]
    fn assist_turns_toward_aim_in_engine_left_coordinates() {
        assert_eq!(air_strafe_input(0.0, 0.0, 0.0), Some((200.0, 0.0)));
        let (forward, left) = air_strafe_input(45.0, 200.0, 0.0).unwrap();
        let (reverse_forward, right) = air_strafe_input(-45.0, 200.0, 0.0).unwrap();
        assert!(forward > 0.0 && left > 0.0);
        assert!((forward - reverse_forward).abs() < 0.001 && (left + right).abs() < 0.001);
        assert_eq!(air_strafe_input(f32::NAN, 100.0, 0.0), None);
    }
}
