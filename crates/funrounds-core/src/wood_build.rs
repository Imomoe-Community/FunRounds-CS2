// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use serde::Deserialize;
use std::num::NonZeroU16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct WoodBuild {
    /// Successful placements available to each player per round or warmup, shared across respawns.
    pub placements_per_round: NonZeroU16,
}

// These dimensions are authored into both the visible models and the compiled
// wood collision meshes. Origins are the centre of the common bottom edge.
pub const BUILD_CELL: f32 = 160.0;
pub const BUILD_RISE: f32 = 120.0;
const EDGE_MARGIN: f32 = 28.0;
const CONTACT_STEP: f32 = 16.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WoodPiece {
    #[default]
    Wall,
    Ramp,
}

impl WoodPiece {
    pub fn next(self) -> Self {
        match self {
            Self::Wall => Self::Ramp,
            Self::Ramp => Self::Wall,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BuildPose {
    pub piece: WoodPiece,
    pub base: [f32; 3],
    quarter_turn: i32,
}

impl BuildPose {
    pub fn snap(piece: WoodPiece, mut aim: [f32; 3], yaw: f32) -> Self {
        let quarter_turn = ((yaw / 90.0).round() as i32).rem_euclid(4);
        let axis = (quarter_turn % 2) as usize;
        let across = 1 - axis;
        aim[axis] = (aim[axis] / BUILD_CELL).round() * BUILD_CELL;
        aim[across] = ((aim[across] / BUILD_CELL).floor() + 0.5) * BUILD_CELL;
        Self {
            piece,
            base: aim,
            quarter_turn,
        }
    }

    pub fn near_contact(mut self, target: [f32; 3]) -> Self {
        for (dst, point) in self.base[..2].iter_mut().zip(target) {
            *dst = (point / CONTACT_STEP).round() * CONTACT_STEP;
        }
        self
    }

    pub fn on_rim(self, piece: WoodPiece, high: bool, yaw: f32) -> Option<Self> {
        let quarter_turn = ((yaw / 90.0).round() as i32).rem_euclid(4);
        (self.quarter_turn % 2 == quarter_turn % 2).then(|| Self {
            piece,
            base: if high { self.far_edge() } else { self.base },
            quarter_turn,
        })
    }

    pub fn on_side(self, piece: WoodPiece, mut target: [f32; 3], yaw: f32) -> Option<Self> {
        // An off-grid piece has the same 160u lattice, translated to its real origin.
        let grid = Self::snap(self.piece, self.base, self.yaw()).base;
        let offset = [self.base[0] - grid[0], self.base[1] - grid[1]];
        for (p, off) in target.iter_mut().zip(offset) {
            *p -= off;
        }
        let mut candidate = Self::snap(piece, target, yaw);
        for (p, off) in candidate.base.iter_mut().zip(offset) {
            *p += off;
        }
        candidate.base[2] = self.base[2];
        candidate.shares_side(self).then_some(candidate)
    }

    /// Where the sight segment crosses the base edge's plane, and its squared
    /// miss distance to the full edge (zero anywhere directly on the edge).
    pub fn aim_near_edge(self, eye: [f32; 3], end: [f32; 3]) -> Option<(f32, f32)> {
        let along = (self.quarter_turn % 2) as usize;
        let across = 1 - along;
        let t = (self.base[along] - eye[along]) / (end[along] - eye[along]);
        if !(0.0..=1.0).contains(&t) {
            return None;
        }
        let at = |axis: usize| eye[axis] + t * (end[axis] - eye[axis]);
        let side = ((at(across) - self.base[across]).abs() - BUILD_CELL / 2.0).max(0.0);
        let height = at(2) - self.base[2];
        let miss = side * side + height * height;
        (miss <= EDGE_MARGIN * EDGE_MARGIN).then_some((t, miss))
    }

    pub fn yaw(self) -> f32 {
        self.quarter_turn as f32 * 90.0
    }

    pub fn world(self, along: f32, across: f32, height: f32) -> [f32; 3] {
        let [x, y] = match self.quarter_turn {
            0 => [along, across],
            1 => [-across, along],
            2 => [-along, -across],
            _ => [across, -along],
        };
        [self.base[0] + x, self.base[1] + y, self.base[2] + height]
    }

    pub fn far_edge(self) -> [f32; 3] {
        self.world(if self.piece == WoodPiece::Ramp { BUILD_CELL } else { 0.0 }, 0.0, BUILD_RISE)
    }

    /// Connection in plan view: walls can meet at their tips, and a ramp can
    /// share a whole tile boundary with a wall or the next ramp.
    pub fn shares_side(self, other: Self) -> bool {
        let footprint = |pose: Self| {
            let depth = if pose.piece == WoodPiece::Ramp { BUILD_CELL } else { 0.0 };
            let a = pose.world(0.0, -BUILD_CELL / 2.0, 0.0);
            let b = pose.world(depth, BUILD_CELL / 2.0, 0.0);
            [[a[0].min(b[0]), a[0].max(b[0])], [a[1].min(b[1]), a[1].max(b[1])]]
        };
        let a = footprint(self);
        let b = footprint(other);
        let touches = |axis: usize| a[axis][1] == b[axis][0] || b[axis][1] == a[axis][0];
        if self.piece == WoodPiece::Wall && other.piece == WoodPiece::Wall {
            return touches(0) && touches(1) && self.base[..2] != other.base[..2];
        }
        (0..2).any(|axis| {
            let across = 1 - axis;
            touches(axis) && a[across][1].min(b[across][1]) - a[across][0].max(b[across][0]) == BUILD_CELL
        })
    }

    pub fn same_piece(self, other: Self) -> bool {
        self.piece == other.piece
            && (self.piece == WoodPiece::Wall && self.quarter_turn % 2 == other.quarter_turn % 2 || self.quarter_turn == other.quarter_turn)
            && self.base[0] == other.base[0]
            && self.base[1] == other.base[1]
            && (self.base[2] - other.base[2]).abs() <= 1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wall_and_ramp_snap_to_the_same_edges_and_climb_in_facing_direction() {
        let ramp = BuildPose::snap(WoodPiece::Ramp, [151.0, 90.0, 8.0], 15.0);
        assert_eq!(ramp.base, [160.0, 80.0, 8.0]);
        assert_eq!(ramp.far_edge(), [320.0, 80.0, 128.0]);
        let wall = BuildPose::snap(WoodPiece::Wall, ramp.far_edge(), 180.0);
        assert_eq!(wall.base, ramp.far_edge());
        assert!(wall.same_piece(BuildPose::snap(WoodPiece::Wall, ramp.far_edge(), 0.0)));
        let reverse = BuildPose::snap(WoodPiece::Ramp, ramp.far_edge(), 180.0);
        assert_eq!(reverse.far_edge(), [160.0, 80.0, 248.0]);
        assert!(!ramp.same_piece(reverse));
        assert!(ramp.on_rim(WoodPiece::Ramp, true, 90.0).is_none());
        assert_eq!(
            ramp.on_rim(WoodPiece::Wall, true, 0.0),
            Some(BuildPose::snap(WoodPiece::Wall, ramp.far_edge(), 0.0))
        );
    }

    #[test]
    fn aims_across_the_edge_width_without_requiring_a_mesh_hit() {
        let edge = BuildPose::snap(WoodPiece::Ramp, [160.0, 80.0, 120.0], 0.0);
        assert_eq!(edge.aim_near_edge([0.0, 144.0, 80.0], [320.0, 144.0, 204.0]), Some((0.5, 22.0 * 22.0)));
        assert_eq!(edge.aim_near_edge([0.0, 170.0, 120.0], [320.0, 170.0, 120.0]), Some((0.5, 100.0)));
        assert_eq!(edge.aim_near_edge([0.0, 192.0, 120.0], [320.0, 192.0, 120.0]), None);
        assert_eq!(edge.aim_near_edge([0.0, 80.0, 120.0], [148.0, 80.0, 120.0]), None);

        let rotated = BuildPose::snap(WoodPiece::Wall, [80.0, 160.0, 120.0], -90.0);
        assert_eq!(rotated.aim_near_edge([147.0, 320.0, 120.0], [147.0, 0.0, 120.0]), Some((0.5, 0.0)));
    }

    #[test]
    fn joins_ends_and_tile_sides_but_not_interiors_or_diagonal_ramp_corners() {
        let wall = BuildPose::snap(WoodPiece::Wall, [0.0, 80.0, 0.0], 0.0);
        let corner = BuildPose::snap(WoodPiece::Wall, [80.0, 160.0, 0.0], 90.0);
        let continued = BuildPose::snap(WoodPiece::Wall, [0.0, 240.0, 0.0], 0.0);
        let ramp = BuildPose::snap(WoodPiece::Ramp, [0.0, 80.0, 0.0], 0.0);
        let side_wall = BuildPose::snap(WoodPiece::Wall, [80.0, 0.0, 0.0], 90.0);
        let turned_ramp = BuildPose::snap(WoodPiece::Ramp, [80.0, 160.0, 0.0], 90.0);
        let diagonal = BuildPose::snap(WoodPiece::Ramp, [160.0, 240.0, 0.0], 0.0);
        assert!(corner.shares_side(wall));
        assert!(continued.shares_side(wall));
        assert!(ramp.shares_side(side_wall));
        assert!(ramp.shares_side(turned_ramp));
        assert!(!ramp.shares_side(diagonal));
        assert!(!wall.shares_side(wall));
        assert!(!ramp.shares_side(ramp));
    }

    #[test]
    fn actual_contact_can_anchor_its_own_edges() {
        let ramp = BuildPose::snap(WoodPiece::Ramp, [151.0, 90.0, 8.0], 0.0).near_contact([145.0, 100.0, 8.0]);
        assert_eq!(ramp.base, [144.0, 96.0, 8.0]);
        assert_eq!(ramp.on_rim(WoodPiece::Wall, true, 0.0).unwrap().base, [304.0, 96.0, 128.0]);
        assert!(ramp.on_rim(WoodPiece::Wall, true, 90.0).is_none());
        assert_eq!(ramp.on_side(WoodPiece::Ramp, [140.0, 260.0, 0.0], 0.0).unwrap().base, [144.0, 256.0, 8.0]);
    }
}
