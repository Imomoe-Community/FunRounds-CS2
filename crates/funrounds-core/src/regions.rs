// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::PlayerIdentity;

pub const MEDICAL_SMOKE_RADIUS: f32 = 160.0;
pub const MEDICAL_SMOKE_HEAL: i32 = 5;
pub const MEDICAL_SMOKE_INTERVAL_SECONDS: f64 = 1.0;

pub const TRAMPOLINE_RADIUS: f32 = 130.0;
pub const TRAMPOLINE_HALF_HEIGHT: f32 = 32.0;
pub const TRAMPOLINE_REARM_MARGIN: f32 = 16.0;
pub const TRAMPOLINE_LAUNCH_Z: f32 = 700.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Position {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Position {
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }

    pub fn within_sphere(self, center: Self, radius: f32) -> bool {
        if !self.is_finite() || !center.is_finite() || !radius.is_finite() || radius < 0.0 {
            return false;
        }
        let dx = f64::from(self.x) - f64::from(center.x);
        let dy = f64::from(self.y) - f64::from(center.y);
        let dz = f64::from(self.z) - f64::from(center.z);
        let radius = f64::from(radius);
        dx * dx + dy * dy + dz * dz <= radius * radius
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrampolineRegion {
    pub center: Position,
}

impl TrampolineRegion {
    pub fn contains_with(self, position: Position, radius: f32, half_height: f32) -> bool {
        if !position.is_finite() || !self.center.is_finite() {
            return false;
        }
        if !radius.is_finite() || radius < 0.0 || !half_height.is_finite() || half_height < 0.0 {
            return false;
        }
        let dx = f64::from(position.x) - f64::from(self.center.x);
        let dy = f64::from(position.y) - f64::from(self.center.y);
        dx * dx + dy * dy <= f64::from(radius).powi(2) && (position.z - self.center.z).abs() <= half_height
    }

    pub fn outside_rearm_with(self, position: Position, radius: f32, half_height: f32) -> bool {
        if !position.is_finite() || !self.center.is_finite() {
            return false;
        }
        if !radius.is_finite() || radius < 0.0 || !half_height.is_finite() || half_height < 0.0 {
            return false;
        }
        let dx = f64::from(position.x) - f64::from(self.center.x);
        let dy = f64::from(position.y) - f64::from(self.center.y);
        let radius = f64::from(radius + TRAMPOLINE_REARM_MARGIN);
        dx * dx + dy * dy > radius * radius || (position.z - self.center.z).abs() > half_height + TRAMPOLINE_REARM_MARGIN
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TrampolineStep {
    pub rearmed: bool,
    pub triggered: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TrampolineLatch {
    identity: Option<PlayerIdentity>,
    armed: bool,
}

impl TrampolineLatch {
    /// Preserve a launch across control transfer of the same live pawn.
    pub fn rebind(&mut self, identity: PlayerIdentity) -> bool {
        if self.identity.is_none_or(|previous| previous.pawn_handle != identity.pawn_handle) {
            return false;
        }
        self.identity = Some(identity);
        true
    }

    /// Observe one live player's sampled state. A new life starts armed only outside the region.
    pub fn observe_with(
        &mut self,
        identity: PlayerIdentity,
        position: Position,
        grounded: bool,
        region: TrampolineRegion,
        radius: f32,
        half_height: f32,
    ) -> TrampolineStep {
        if self.identity != Some(identity) {
            self.identity = Some(identity);
            self.armed = !region.contains_with(position, radius, half_height);
            return TrampolineStep::default();
        }

        let rearmed = !self.armed && grounded && region.outside_rearm_with(position, radius, half_height);
        if rearmed {
            self.armed = true;
        }
        let triggered = self.armed && grounded && region.contains_with(position, radius, half_height);
        if triggered {
            self.armed = false;
        }
        TrampolineStep { rearmed, triggered }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// Teammate healing needs a real CS team and is intentionally unavailable in FFA modes.
pub const fn medical_smoke_team(team: i32, teammates_are_enemies: bool) -> Option<i32> {
    if !teammates_are_enemies && matches!(team, 2 | 3) {
        Some(team)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(slot: i32, life: u64, pawn_handle: u32) -> PlayerIdentity {
        let mut tracker = crate::PlayerTracker::default();
        assert!(tracker.connect(slot));
        tracker.spawn(slot, life, pawn_handle).unwrap()
    }

    #[test]
    fn smoke_team_is_captured_only_for_supported_team_play() {
        assert_eq!(medical_smoke_team(2, false), Some(2));
        assert_eq!(medical_smoke_team(3, false), Some(3));
        assert_eq!(medical_smoke_team(1, false), None);
        assert_eq!(medical_smoke_team(2, true), None);
    }

    #[test]
    fn smoke_radius_is_a_finite_three_dimensional_sphere() {
        let center = Position { x: 0.0, y: 0.0, z: 0.0 };
        assert!(Position { x: 160.0, y: 0.0, z: 0.0 }.within_sphere(center, MEDICAL_SMOKE_RADIUS));
        assert!(!Position { x: 160.01, y: 0.0, z: 0.0 }.within_sphere(center, MEDICAL_SMOKE_RADIUS));
        assert!(!Position { x: 0.0, y: 0.0, z: 160.01 }.within_sphere(center, MEDICAL_SMOKE_RADIUS));
        assert!(!Position { x: f32::NAN, y: 0.0, z: 0.0 }.within_sphere(center, MEDICAL_SMOKE_RADIUS));
    }

    #[test]
    fn trampoline_triggers_once_until_grounded_outside_the_hysteresis_band() {
        let (radius, half_height) = (TRAMPOLINE_RADIUS, TRAMPOLINE_HALF_HEIGHT);
        let region = TrampolineRegion {
            center: Position { x: 0.0, y: 0.0, z: 0.0 },
        };
        let player = identity(2, 1, 55);
        let inside = region.center;
        let outside = Position {
            x: region.center.x + radius + 20.0,
            ..inside
        };
        let mut latch = TrampolineLatch::default();

        assert_eq!(
            latch.observe_with(player, outside, true, region, radius, half_height),
            TrampolineStep::default()
        );
        assert!(latch.observe_with(player, inside, true, region, radius, half_height).triggered);
        assert!(
            !latch
                .observe_with(
                    player,
                    Position {
                        z: inside.z + 40.0,
                        ..inside
                    },
                    false,
                    region,
                    radius,
                    half_height,
                )
                .triggered
        );
        assert!(!latch.observe_with(player, inside, true, region, radius, half_height).triggered);
        assert!(!latch.observe_with(player, outside, false, region, radius, half_height).rearmed);
        assert!(latch.observe_with(player, outside, true, region, radius, half_height).rearmed);
        assert!(latch.observe_with(player, inside, true, region, radius, half_height).triggered);
        let takeover = identity(5, 1, 55);
        assert!(latch.rebind(takeover));
        assert!(!latch.observe_with(takeover, outside, false, region, radius, half_height).rearmed);
        assert!(!latch.observe_with(takeover, inside, true, region, radius, half_height).triggered);
        assert!(latch.observe_with(takeover, outside, true, region, radius, half_height).rearmed);
        assert!(latch.observe_with(takeover, inside, true, region, radius, half_height).triggered);
    }

    #[test]
    fn new_life_inside_region_does_not_inherit_old_bounce_latch() {
        let (radius, half_height) = (TRAMPOLINE_RADIUS, TRAMPOLINE_HALF_HEIGHT);
        let region = TrampolineRegion {
            center: Position { x: 0.0, y: 0.0, z: 0.0 },
        };
        let mut latch = TrampolineLatch::default();
        assert!(
            !latch
                .observe_with(identity(2, 1, 55), region.center, true, region, radius, half_height)
                .triggered
        );
        assert!(
            !latch
                .observe_with(identity(2, 2, 56), region.center, true, region, radius, half_height)
                .triggered
        );
    }

    #[test]
    fn configured_trampoline_dimensions_drive_collision_and_rearming() {
        let region = TrampolineRegion {
            center: Position { x: 0.0, y: 0.0, z: 0.0 },
        };
        let player = identity(2, 1, 55);
        let mut latch = TrampolineLatch::default();
        let inside = Position { x: 39.0, y: 0.0, z: 9.0 };
        let outside = Position { x: 57.0, y: 0.0, z: 0.0 };

        assert_eq!(latch.observe_with(player, outside, true, region, 40.0, 10.0), TrampolineStep::default());
        assert!(latch.observe_with(player, inside, true, region, 40.0, 10.0).triggered);
        assert!(!latch.observe_with(player, inside, true, region, 40.0, 10.0).triggered);
        assert!(latch.observe_with(player, outside, true, region, 40.0, 10.0).rearmed);
    }
}
