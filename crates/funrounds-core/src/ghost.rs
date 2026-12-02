// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::TeamFilter;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GhostSettings {
    pub team: TeamFilter,
    pub speed_multiplier: f32,
    pub crouch_alpha: u8,
    pub slow_walk_alpha: u8,
    pub normal_alpha: u8,
    pub speed_reveal_start: f32,
    pub speed_reveal_full: f32,
    pub reveal_delay: f32,
    pub breath_interval: f32,
    pub breath_distance: f32,
}

impl Default for GhostSettings {
    fn default() -> Self {
        Self {
            team: TeamFilter::Terrorists,
            speed_multiplier: 1.0,
            crouch_alpha: 0,
            slow_walk_alpha: 13,
            normal_alpha: 127,
            speed_reveal_start: 100.0,
            speed_reveal_full: 200.0,
            reveal_delay: 0.25,
            breath_interval: 10.0,
            breath_distance: 1000.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GhostPose {
    Still,
    Crouching,
    SlowWalking,
    Normal,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GhostFrame {
    pub pose: GhostPose,
    pub horizontal_speed: f32,
    pub grounded: bool,
    pub crouching: bool,
    pub attacking: bool,
    pub reloading: bool,
    pub using: bool,
}

impl Default for GhostFrame {
    fn default() -> Self {
        Self {
            pose: GhostPose::Normal,
            horizontal_speed: 0.0,
            grounded: true,
            crouching: false,
            attacking: false,
            reloading: false,
            using: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct GhostState {
    airborne_hidden: bool,
    reloading: bool,
    reveal_until: f32,
}

impl GhostState {
    pub fn alpha(&mut self, settings: GhostSettings, frame: GhostFrame, now: f32) -> u8 {
        if frame.grounded {
            self.airborne_hidden = false;
        } else if frame.crouching && frame.horizontal_speed.is_finite() && frame.horizontal_speed >= 1.0 {
            self.airborne_hidden = true;
        }
        let reloading = frame.reloading;
        if reloading || self.reloading {
            self.reveal_until = now + settings.reveal_delay;
        }
        self.reloading = reloading;
        if self.airborne_hidden && !reloading && now >= self.reveal_until {
            settings.crouch_alpha
        } else {
            ghost_alpha(settings, frame, reloading, self.reveal_until, now)
        }
    }
}

pub fn ghost_alpha(settings: GhostSettings, frame: GhostFrame, reloading: bool, reveal_until: f32, now: f32) -> u8 {
    if reloading || now < reveal_until {
        return settings.normal_alpha;
    }
    if !frame.horizontal_speed.is_finite() {
        return pose_alpha(settings, frame.pose);
    }
    if frame.horizontal_speed <= settings.speed_reveal_start {
        return settings.crouch_alpha;
    }
    let progress =
        ((frame.horizontal_speed - settings.speed_reveal_start) / (settings.speed_reveal_full - settings.speed_reveal_start)).clamp(0.0, 1.0);
    let start_alpha = settings.crouch_alpha;
    (f32::from(start_alpha) + (f32::from(settings.normal_alpha) - f32::from(start_alpha)) * progress).round() as u8
}

const fn pose_alpha(settings: GhostSettings, pose: GhostPose) -> u8 {
    match pose {
        GhostPose::Still | GhostPose::Crouching => settings.crouch_alpha,
        GhostPose::SlowWalking => settings.slow_walk_alpha,
        GhostPose::Normal => settings.normal_alpha,
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub(crate) struct GhostInput {
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    team: Option<TeamFilter>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    speed_multiplier: Option<f32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    crouch_alpha: Option<u8>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    slow_walk_alpha: Option<u8>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    normal_alpha: Option<u8>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    speed_reveal_start: Option<f32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    speed_reveal_full: Option<f32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    reveal_delay: Option<f32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    breath_interval: Option<f32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    breath_distance: Option<f32>,
}

impl GhostInput {
    pub(crate) fn resolve(self, base: GhostSettings) -> GhostSettings {
        GhostSettings {
            team: self.team.unwrap_or(base.team),
            speed_multiplier: self.speed_multiplier.unwrap_or(base.speed_multiplier),
            crouch_alpha: self.crouch_alpha.unwrap_or(base.crouch_alpha),
            slow_walk_alpha: self.slow_walk_alpha.unwrap_or(base.slow_walk_alpha),
            normal_alpha: self.normal_alpha.unwrap_or(base.normal_alpha),
            speed_reveal_start: self.speed_reveal_start.unwrap_or(base.speed_reveal_start),
            speed_reveal_full: self.speed_reveal_full.unwrap_or(base.speed_reveal_full),
            reveal_delay: self.reveal_delay.unwrap_or(base.reveal_delay),
            breath_interval: self.breath_interval.unwrap_or(base.breath_interval),
            breath_distance: self.breath_distance.unwrap_or(base.breath_distance),
        }
    }
}

impl GhostSettings {
    pub(crate) fn validate(self) -> Result<(), String> {
        if !self.speed_multiplier.is_finite() || self.speed_multiplier <= 0.0 {
            return Err("ghost speed_multiplier must be finite and positive".into());
        }
        if !self.reveal_delay.is_finite() || self.reveal_delay < 0.0 {
            return Err("ghost reveal_delay must be finite and non-negative".into());
        }
        if !self.speed_reveal_start.is_finite()
            || self.speed_reveal_start < 0.0
            || !self.speed_reveal_full.is_finite()
            || self.speed_reveal_full <= self.speed_reveal_start
        {
            return Err("ghost speed_reveal_full must be finite and greater than non-negative speed_reveal_start".into());
        }
        if !self.breath_interval.is_finite() || self.breath_interval < 0.0 {
            return Err("ghost breath_interval must be finite and non-negative".into());
        }
        if !self.breath_distance.is_finite() || self.breath_distance < 0.0 {
            return Err("ghost breath_distance must be finite and non-negative".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pose(pose: GhostPose) -> GhostFrame {
        GhostFrame {
            pose,
            horizontal_speed: 0.0,
            ..GhostFrame::default()
        }
    }

    #[test]
    fn default_ghost_profile_preserves_requested_alpha_levels_and_delay() {
        let settings = GhostSettings::default();
        assert_eq!(settings.crouch_alpha, 0);
        assert_eq!(settings.slow_walk_alpha, 13);
        assert_eq!(settings.normal_alpha, 127);
        assert_eq!(settings.reveal_delay, 0.25);
        assert_eq!(settings.speed_reveal_start, 100.0);
        assert_eq!(settings.speed_reveal_full, 200.0);
        assert_eq!(ghost_alpha(settings, pose(GhostPose::Still), false, 0.0, 1.0), 0);
        assert_eq!(ghost_alpha(settings, pose(GhostPose::Crouching), false, 0.0, 1.0), 0);
        assert_eq!(ghost_alpha(settings, pose(GhostPose::SlowWalking), false, 0.0, 1.0), 0);
        assert_eq!(ghost_alpha(settings, pose(GhostPose::Normal), false, 0.0, 1.0), 0);
    }

    #[test]
    fn reload_and_release_delay_override_the_pose_until_the_delay_expires() {
        let settings = GhostSettings::default();
        assert_eq!(ghost_alpha(settings, pose(GhostPose::Crouching), true, 0.0, 1.0), 127);
        assert_eq!(ghost_alpha(settings, pose(GhostPose::Crouching), false, 1.25, 1.24), 127);
        assert_eq!(ghost_alpha(settings, pose(GhostPose::Crouching), false, 1.25, 1.25), 0);
    }

    #[test]
    fn all_non_bunny_hop_poses_share_the_horizontal_speed_gate() {
        let settings = GhostSettings::default();
        for pose in [GhostPose::Still, GhostPose::Crouching, GhostPose::SlowWalking, GhostPose::Normal] {
            for (speed, expected) in [(0.0, 0), (99.0, 0), (100.0, 0), (101.0, 1), (150.0, 64), (200.0, 127), (250.0, 127)] {
                let frame = GhostFrame {
                    pose,
                    horizontal_speed: speed,
                    ..GhostFrame::default()
                };
                assert_eq!(ghost_alpha(settings, frame, false, 0.0, 1.0), expected, "{frame:?}");
                assert_eq!(ghost_alpha(settings, frame, true, 0.0, 1.0), 127);
                assert_eq!(ghost_alpha(settings, frame, false, 1.25, 1.24), 127);
            }
        }
    }

    #[test]
    fn airborne_crouch_latches_until_landing_but_reload_keeps_priority() {
        let settings = GhostSettings::default();
        let mut state = GhostState::default();
        let airborne = GhostFrame {
            grounded: false,
            horizontal_speed: 250.0,
            ..GhostFrame::default()
        };
        assert_eq!(state.alpha(settings, airborne, 0.0), 127);
        // Neither standing still in midair nor vertical-only movement earns eligibility.
        assert_eq!(
            state.alpha(
                settings,
                GhostFrame {
                    crouching: true,
                    horizontal_speed: 0.0,
                    ..airborne
                },
                0.1
            ),
            0
        );
        assert_eq!(state.alpha(settings, airborne, 0.2), 127);
        assert_eq!(
            state.alpha(
                settings,
                GhostFrame {
                    crouching: true,
                    horizontal_speed: 0.99,
                    ..airborne
                },
                0.3
            ),
            0
        );
        assert_eq!(state.alpha(settings, airborne, 0.4), 127, "0.99 does not latch");
        assert_eq!(
            state.alpha(
                settings,
                GhostFrame {
                    crouching: true,
                    horizontal_speed: 1.0,
                    ..airborne
                },
                0.5
            ),
            0
        );
        assert_eq!(state.alpha(settings, airborne, 0.6), 0, "exactly 1.0 latches");
        state = GhostState::default();
        assert_eq!(state.alpha(settings, GhostFrame { crouching: true, ..airborne }, 1.0), 0);
        assert_eq!(state.alpha(settings, airborne, 1.1), 0);
        assert_eq!(
            state.alpha(
                settings,
                GhostFrame {
                    horizontal_speed: 0.0,
                    ..airborne
                },
                1.2
            ),
            0
        );
        assert_eq!(
            state.alpha(
                settings,
                GhostFrame {
                    crouching: true,
                    reloading: true,
                    ..airborne
                },
                2.0
            ),
            127
        );
        assert_eq!(state.alpha(settings, airborne, 2.1), 127);
        assert_eq!(state.alpha(settings, airborne, 2.34), 127);
        assert_eq!(state.alpha(settings, airborne, 2.36), 0);
        assert_eq!(state.alpha(settings, GhostFrame { grounded: true, ..airborne }, 2.4), 127);
        assert_eq!(state.alpha(settings, airborne, 2.5), 127, "landing clears the latch for the next flight");
        assert_eq!(state.alpha(settings, GhostFrame { crouching: true, ..airborne }, 2.6), 0);
        state = GhostState::default();
        assert_eq!(state.alpha(settings, airborne, 2.7), 127, "identity/reset starts a new flight");
    }

    #[test]
    fn attack_and_use_do_not_reveal_or_extend_the_reload_delay() {
        let settings = GhostSettings::default();
        let mut state = GhostState::default();
        let hidden = GhostFrame {
            pose: GhostPose::Crouching,
            ..GhostFrame::default()
        };
        for (attacking, using) in [(true, false), (false, true), (true, true), (false, false)] {
            assert_eq!(state.alpha(settings, GhostFrame { attacking, using, ..hidden }, 1.0), 0);
        }
        assert_eq!(state.alpha(settings, GhostFrame { reloading: true, ..hidden }, 2.0), 127);
        let attack_and_use = GhostFrame {
            attacking: true,
            using: true,
            ..hidden
        };
        assert_eq!(state.alpha(settings, attack_and_use, 2.1), 127);
        assert_eq!(state.alpha(settings, attack_and_use, 2.34), 127);
        assert_eq!(state.alpha(settings, attack_and_use, 2.36), 0);
    }

    #[test]
    fn a_mode_can_override_one_setting_without_replacing_its_defaults() {
        let input: GhostInput = serde_json::from_str(r#"{"slow_walk_alpha":21,"breath_interval":0.0}"#).unwrap();
        let resolved = input.resolve(GhostSettings::default());
        assert_eq!(resolved.slow_walk_alpha, 21);
        assert_eq!(resolved.crouch_alpha, 0);
        assert_eq!(resolved.normal_alpha, 127);
        assert_eq!(resolved.speed_multiplier, 1.0);
        assert_eq!(resolved.breath_interval, 0.0);
    }

    #[test]
    fn invalid_timing_sound_volume_and_distance_are_rejected() {
        for input in [
            r#"{"reveal_delay":-0.1}"#,
            r#"{"speed_multiplier":0}"#,
            r#"{"speed_multiplier":-1}"#,
            r#"{"breath_distance":-1}"#,
            r#"{"speed_reveal_start":-1}"#,
            r#"{"speed_reveal_start":150,"speed_reveal_full":150}"#,
        ] {
            let setting: GhostInput = serde_json::from_str(input).unwrap();
            assert!(setting.resolve(GhostSettings::default()).validate().is_err(), "{input:?}");
        }
    }
}
