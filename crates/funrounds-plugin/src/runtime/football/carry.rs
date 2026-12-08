// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{BallSample, GROUND_MASK, LivePlayer, discovery, players_clear, s2sdk};
use crate::projectiles::forward;
use funrounds_core::v2::FootballCarrySettings;
use funrounds_core::{PlayerIdentity, PlayerTask, PlayerTracker, RoundGeneration};
use plugify::Vec3;

const IN_USE: u64 = 1 << 5;
const CARRY_YAWS: [f32; 3] = [0.0, -60.0, 60.0];
// Solid map geometry plus debris/physics props; player occupancy is checked separately.
const BALL_OBSTACLES: i32 = GROUND_MASK | (1 << 20) | (1 << 21);
const USE_OBSTACLES: i32 = BALL_OBSTACLES | (1 << 18);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Holder {
    pub(crate) player: LivePlayer,
    pub(crate) task: PlayerTask,
}

impl Holder {
    fn current(self, players: &PlayerTracker, round: RoundGeneration) -> bool {
        players.validates(self.task, round, self.player.pawn_handle as u32)
            && LivePlayer::resolve(self.player.slot) == Some(self.player)
            && self.player.pawn_controller().is_some()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Held {
    holder: Holder,
    until: f64,
    yaw_offset: f32,
    pose: [f32; 3],
    drop: [f32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Motion {
    Hold { next: Held, from: Option<[f32; 3]> },
    Drop { position: [f32; 3], at: f64, cooldown_seconds: f32 },
}

impl Motion {
    pub(crate) fn holder(self) -> Option<Holder> {
        match self {
            Self::Hold { next, .. } => Some(next.holder),
            Self::Drop { .. } => None,
        }
    }

    pub(super) fn destination(self) -> [f32; 3] {
        match self {
            Self::Hold { next, .. } => next.pose,
            Self::Drop { position, .. } => position,
        }
    }

    pub(super) fn safe(self, handle: i32) -> bool {
        let to = Vec3::from(self.destination());
        match self {
            Self::Hold { next, from: Some(from) } => {
                pose_clear(next.holder.player, handle, to) && discovery::ball_hull_clear(Vec3::from(from), to, BALL_OBSTACLES, handle)
            }
            Self::Hold { next, from: None } => pose_clear(next.holder.player, handle, to),
            Self::Drop { position, .. } => players_clear(position) && discovery::ball_hull_clear(to, to, BALL_OBSTACLES, handle),
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    held: Option<Held>,
    cooldown_until: f64,
    buttons: Vec<Option<(PlayerIdentity, bool)>>,
}

impl State {
    pub(super) fn holding(&self) -> bool {
        self.held.is_some()
    }

    pub(super) fn ball_lost(&mut self, now: f64, settings: FootballCarrySettings) {
        if self.held.take().is_some() {
            self.cooldown_until = now + f64::from(settings.cooldown_seconds);
        }
    }

    pub(super) fn plan(
        &mut self,
        ball: BallSample,
        handle: i32,
        round: RoundGeneration,
        players: &PlayerTracker,
        settings: FootballCarrySettings,
    ) -> Option<Motion> {
        let presses = self.presses(round, players);
        if let Some(held) = self.held {
            if ball.time < held.until
                && held.holder.current(players, round)
                && !presses.contains(&held.holder)
                && let Some(pose) = carry_pose(held.holder.player, held.yaw_offset, settings.carry_distance)
                && pose_clear(held.holder.player, handle, pose)
                && discovery::ball_hull_clear(Vec3::from(held.pose), pose, BALL_OBSTACLES, handle)
            {
                return Some(Motion::Hold {
                    next: Held {
                        pose: pose.into(),
                        drop: ground_drop(pose, handle).unwrap_or(held.drop),
                        ..held
                    },
                    from: Some(held.pose),
                });
            }
            return Some(Motion::Drop {
                position: held.drop,
                at: ball.time,
                cooldown_seconds: settings.cooldown_seconds,
            });
        }
        if !self.pickup_ready(ball.time) {
            return None;
        }
        presses.into_iter().find_map(|holder| {
            if !aimed_at_ball(holder.player, handle, Vec3::from(ball.position), settings) {
                return None;
            }
            // The pickup sightline can fit into a gap even when the ball won't
            // fit straight in front of the carrier. Try either side at pickup.
            let (yaw_offset, pose, drop) = CARRY_YAWS.into_iter().find_map(|yaw_offset| {
                let pose = carry_pose(holder.player, yaw_offset, settings.carry_distance)?;
                if !pose_clear(holder.player, handle, pose) {
                    return None;
                }
                Some((yaw_offset, pose, ground_drop(pose, handle)?))
            })?;
            Some(Motion::Hold {
                next: Held {
                    holder,
                    until: ball.time + f64::from(settings.hold_seconds),
                    yaw_offset,
                    pose: pose.into(),
                    drop,
                },
                from: None,
            })
        })
    }

    fn pickup_ready(&self, now: f64) -> bool {
        now >= self.cooldown_until
    }

    pub(super) fn finish(&mut self, motion: Motion) {
        match motion {
            Motion::Hold { next, .. } => self.held = Some(next),
            Motion::Drop { at, cooldown_seconds, .. } => {
                self.held = None;
                self.cooldown_until = at + f64::from(cooldown_seconds);
            }
        }
    }

    fn presses(&mut self, round: RoundGeneration, players: &PlayerTracker) -> Vec<Holder> {
        let max = s2sdk::GetMaxClients();
        self.buttons.resize(max.max(0) as usize, None);
        let mut presses = Vec::new();
        for (slot, previous) in self.buttons.iter_mut().enumerate() {
            let slot = slot as i32;
            let Some((player, identity)) = LivePlayer::resolve(slot)
                .filter(|_| matches!(s2sdk::GetClientTeam(slot), s2sdk::CSTeam::T | s2sdk::CSTeam::CT))
                .zip(players.identity(slot))
                .filter(|(player, identity)| identity.pawn_handle == player.pawn_handle as u32)
            else {
                *previous = None;
                continue;
            };
            if use_pressed(previous, identity, s2sdk::GetClientButtons(slot, 0) & IN_USE != 0) && player.pawn_controller().is_some() {
                presses.push(Holder {
                    player,
                    task: PlayerTask { player: identity, round },
                });
            }
        }
        presses
    }
}

fn use_pressed(previous: &mut Option<(PlayerIdentity, bool)>, identity: PlayerIdentity, down: bool) -> bool {
    previous.replace((identity, down)) == Some((identity, false)) && down
}

pub(super) fn available() -> bool {
    // Older provider surfaces can still run ordinary football.
    unsafe {
        std::ptr::addr_of!(s2sdk::__s2sdk_GetClientButtons).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_GetClientEyePosition).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_GetClientEyeAngles).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_TraceHull).read().is_some()
    }
}

fn carry_pose(player: LivePlayer, yaw_offset: f32, distance: f32) -> Option<Vec3> {
    let eye = s2sdk::GetClientEyePosition(player.slot);
    let yaw = (s2sdk::GetClientEyeAngles(player.slot).y + yaw_offset).to_radians();
    let (sin, cos) = yaw.sin_cos();
    let pose = Vec3::from([eye.x + cos * distance, eye.y + sin * distance, eye.z - 18.0]);
    [pose.x, pose.y, pose.z].into_iter().all(f32::is_finite).then_some(pose)
}

fn pose_clear(player: LivePlayer, handle: i32, to: Vec3) -> bool {
    let eye = s2sdk::GetClientEyePosition(player.slot);
    let chest = Vec3 { z: eye.z - 18.0, ..eye };
    players_clear(to.into()) && discovery::ball_hull_clear(chest, to, BALL_OBSTACLES, handle)
}

fn ground_drop(pose: Vec3, handle: i32) -> Option<[f32; 3]> {
    let bottom = Vec3 { z: pose.z - 96.0, ..pose };
    let center = discovery::ball_center_on_ground(pose, bottom, handle)?;
    let position = center.into();
    (players_clear(position) && discovery::ball_hull_clear(pose, center, BALL_OBSTACLES, handle)).then_some(position)
}

fn aimed_at_ball(player: LivePlayer, handle: i32, center: Vec3, settings: FootballCarrySettings) -> bool {
    let eye = s2sdk::GetClientEyePosition(player.slot);
    let aim = forward(s2sdk::GetClientEyeAngles(player.slot));
    let delta = [center.x - eye.x, center.y - eye.y, center.z - eye.z];
    let Some(distance) = aim_depth(delta, aim, settings) else { return false };
    let end = Vec3::from([eye.x + aim.x * distance, eye.y + aim.y * distance, eye.z + aim.z * distance]);
    let mut pos = Vec3::default();
    let mut fraction = f64::NAN;
    let mut hit = false;
    let mut entity = -1;
    let mut start_solid = false;
    let _ = s2sdk::TraceLine(
        &eye,
        &end,
        USE_OBSTACLES,
        player.pawn_handle,
        &mut pos,
        &mut fraction,
        &mut hit,
        &mut entity,
        &mut start_solid,
    );
    !start_solid && (0.0..=1.0).contains(&fraction) && if hit { entity == handle } else { fraction == 1.0 }
}

fn aim_depth(delta: [f32; 3], aim: Vec3, settings: FootballCarrySettings) -> Option<f32> {
    let projection = delta[0] * aim.x + delta[1] * aim.y + delta[2] * aim.z;
    let lateral_sq: f32 = delta.into_iter().map(|x| x * x).sum::<f32>() - projection * projection;
    ((0.0..=settings.use_range).contains(&projection) && projection > 0.0 && lateral_sq <= settings.aim_radius * settings.aim_radius)
        .then_some(projection)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn use_requires_a_new_press_in_the_current_life() {
        let mut players = PlayerTracker::default();
        assert!(players.connect(1));
        let first = players.spawn(1, 1, 30).unwrap();
        let mut previous = None;
        assert!(!use_pressed(&mut previous, first, true));
        assert!(!use_pressed(&mut previous, first, false));
        assert!(use_pressed(&mut previous, first, true));
        assert!(!use_pressed(&mut previous, first, true));
        let next = players.spawn(1, 2, 31).unwrap();
        assert!(!use_pressed(&mut previous, next, true));
        assert!(!use_pressed(&mut previous, next, false));
        assert!(use_pressed(&mut previous, next, true));
    }

    #[test]
    fn release_cooldown_applies_to_the_ball() {
        let mut state = State::default();
        assert!(state.pickup_ready(10.0));
        state.finish(Motion::Drop {
            position: [0.0; 3],
            at: 10.0,
            cooldown_seconds: FootballCarrySettings::default().cooldown_seconds,
        });
        assert!(!state.holding());
        assert!(!state.pickup_ready(11.99));
        assert!(state.pickup_ready(12.0));
    }

    #[test]
    fn aim_checks_crosshair_and_reach() {
        let direction = Vec3::from([1.0, 0.0, 0.0]);
        let settings = FootballCarrySettings::default();
        assert_eq!(aim_depth([100.0, 16.0, 0.0], direction, settings), Some(100.0));
        assert_eq!(aim_depth([100.0, 19.0, 0.0], direction, settings), None);
        assert_eq!(aim_depth([129.0, 0.0, 0.0], direction, settings), None);
        assert_eq!(aim_depth([-10.0, 0.0, 0.0], direction, settings), None);
    }
}
