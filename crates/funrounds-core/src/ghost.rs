// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::TeamFilter;
#[cfg(feature = "legacy-v1-migrate")]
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
    pub reloading: bool,
}

impl Default for GhostFrame {
    fn default() -> Self {
        Self {
            pose: GhostPose::Normal,
            horizontal_speed: 0.0,
            grounded: true,
            crouching: false,
            reloading: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GhostHopInput {
    pub grounded: bool,
    pub crouching: bool,
    pub wish_forward: f32,
    pub wish_right: f32,
    pub yaw_degrees: f32,
    pub vx: f32,
    pub vy: f32,
    pub vz: f32,
    pub can_boost: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct GhostState {
    airborne_hidden: bool,
    landing_grace_until: f32,
    reloading: bool,
    reveal_until: f32,
    was_grounded: Option<bool>,
    was_crouching: bool,
    hop_stealth_eligible: bool,
    last_landed_at: Option<f32>,
    last_air_speed: f32,
}

impl GhostState {
    /// Evaluate v2 visual ghost settings without routing plugin runtime state through v1 config.
    pub fn alpha_v2(&mut self, settings: crate::v2::GhostSettings, frame: GhostFrame, now: f32) -> u8 {
        if !settings.air_crouch_stealth {
            self.airborne_hidden = false;
            self.landing_grace_until = 0.0;
        } else if frame.grounded {
            if self.airborne_hidden && frame.crouching && settings.landing_stealth_grace_seconds > 0.0 {
                self.landing_grace_until = now + settings.landing_stealth_grace_seconds;
            } else if !frame.crouching || settings.landing_stealth_grace_seconds <= 0.0 {
                self.landing_grace_until = 0.0;
            }
            self.airborne_hidden = false;
        } else {
            self.landing_grace_until = 0.0;
            let hop_allowed = settings.hop_direction == crate::v2::GhostHopDirection::Any || self.hop_stealth_eligible;
            if !hop_allowed {
                self.airborne_hidden = false;
            } else if frame.crouching && frame.horizontal_speed.is_finite() && frame.horizontal_speed >= 1.0 {
                self.airborne_hidden = true;
            }
        }
        let reloading = frame.reloading;
        if reloading || self.reloading {
            self.reveal_until = now + settings.reveal_delay;
        }
        self.reloading = reloading;
        let grace_hidden = frame.grounded && frame.crouching && now < self.landing_grace_until;
        if (self.airborne_hidden || grace_hidden) && !reloading && now >= self.reveal_until {
            settings.crouch_alpha
        } else {
            ghost_alpha(settings, frame, reloading, self.reveal_until, now)
        }
    }

    /// Compute horizontal crouch-hop takeoff boost and enforce hop-direction stealth eligibility.
    pub fn hop_velocity_v2(&mut self, settings: crate::v2::GhostSettings, input: GhostHopInput, now: f32) -> Option<(f32, f32)> {
        let horiz_speed = if input.vx.is_finite() && input.vy.is_finite() {
            input.vx.hypot(input.vy)
        } else {
            0.0
        };
        if !input.grounded && self.was_grounded == Some(false) {
            self.last_air_speed = horiz_speed;
        }
        if self.was_grounded == Some(false) && input.grounded {
            self.last_landed_at = Some(now);
        }

        let mut boost = None;
        if input.grounded {
            self.hop_stealth_eligible = false;
        } else if self.was_grounded == Some(true) {
            let jump_takeoff = input.vz.is_finite() && input.vz > 50.0 && (input.crouching || self.was_crouching);
            let dir_ok = settings.hop_direction.allows_wish(input.wish_forward, input.wish_right);
            self.hop_stealth_eligible = jump_takeoff && dir_ok;
            if self.hop_stealth_eligible
                && input.can_boost
                && settings.hop_boost_speed > 0.0
                && input.yaw_degrees.is_finite()
                && horiz_speed <= settings.hop_max_speed
            {
                let (sin_y, cos_y) = input.yaw_degrees.to_radians().sin_cos();
                let dx = input.wish_forward * cos_y + input.wish_right * sin_y;
                let dy = input.wish_forward * sin_y - input.wish_right * cos_y;
                let len = dx.hypot(dy);
                if len > 0.0 {
                    let chain_window = settings.landing_stealth_grace_seconds.max(0.20);
                    let chained = self.last_landed_at.is_some_and(|t| now >= t && now - t <= chain_window);
                    let base = if chained {
                        self.last_air_speed.max(settings.hop_boost_speed) + settings.hop_chain_gain
                    } else {
                        settings.hop_boost_speed
                    };
                    let target = base.min(settings.hop_max_speed);
                    self.last_air_speed = target;
                    boost = Some((dx / len * target, dy / len * target));
                }
            }
        } else if self.hop_stealth_eligible && horiz_speed >= 10.0 && input.yaw_degrees.is_finite() {
            let (sin_y, cos_y) = input.yaw_degrees.to_radians().sin_cos();
            let cos_angle = (input.vx * cos_y + input.vy * sin_y) / horiz_speed;
            if !settings.hop_direction.allows_air_facing(cos_angle) {
                self.hop_stealth_eligible = false;
            }
        }
        self.was_grounded = Some(input.grounded);
        self.was_crouching = input.crouching;
        boost
    }
}

fn ghost_alpha(settings: crate::v2::GhostSettings, frame: GhostFrame, reloading: bool, reveal_until: f32, now: f32) -> u8 {
    if reloading || now < reveal_until {
        return settings.normal_alpha;
    }
    if !frame.horizontal_speed.is_finite() {
        return pose_alpha(settings, frame.pose);
    }
    if frame.horizontal_speed <= 0.0 {
        return settings.crouch_alpha;
    }
    let progress = (frame.horizontal_speed / settings.speed_reveal_full).clamp(0.0, 1.0);
    let start_alpha = settings.crouch_alpha;
    (f32::from(start_alpha) + (f32::from(settings.normal_alpha) - f32::from(start_alpha)) * progress).round() as u8
}

const fn pose_alpha(settings: crate::v2::GhostSettings, pose: GhostPose) -> u8 {
    match pose {
        GhostPose::Still | GhostPose::Crouching | GhostPose::SlowWalking => settings.crouch_alpha,
        GhostPose::Normal => settings.normal_alpha,
    }
}

#[cfg(feature = "legacy-v1-migrate")]
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct GhostInput {
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    team: Option<TeamFilter>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    speed_multiplier: Option<f32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    crouch_alpha: Option<u8>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    slow_walk_alpha: Option<u8>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    normal_alpha: Option<u8>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    speed_reveal_start: Option<f32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    speed_reveal_full: Option<f32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    reveal_delay: Option<f32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    breath_interval: Option<f32>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    breath_distance: Option<f32>,
}

#[cfg(feature = "legacy-v1-migrate")]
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
    #[cfg(feature = "legacy-v1-migrate")]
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
        let settings = crate::v2::GhostSettings::default();
        assert_eq!(settings.crouch_alpha, 0);
        assert_eq!(settings.normal_alpha, 127);
        assert_eq!(settings.reveal_delay, 0.25);
        assert_eq!(settings.speed_reveal_full, 200.0);
        assert_eq!(settings.hop_direction, crate::v2::GhostHopDirection::Backwards);
        let mut state = GhostState::default();
        for stance in [GhostPose::Still, GhostPose::Crouching, GhostPose::SlowWalking, GhostPose::Normal] {
            assert_eq!(state.alpha_v2(settings, pose(stance), 1.0), 0);
        }
    }

    #[test]
    fn reload_and_release_delay_override_the_pose_until_the_delay_expires() {
        let settings = crate::v2::GhostSettings::default();
        let mut state = GhostState::default();
        let crouched = pose(GhostPose::Crouching);
        assert_eq!(state.alpha_v2(settings, GhostFrame { reloading: true, ..crouched }, 0.75), 127);
        assert_eq!(state.alpha_v2(settings, crouched, 1.0), 127);
        assert_eq!(state.alpha_v2(settings, crouched, 1.24), 127);
        assert_eq!(state.alpha_v2(settings, crouched, 1.25), 0);
    }

    #[test]
    fn all_non_bunny_hop_poses_reveal_linearly_from_zero_horizontal_speed() {
        let settings = crate::v2::GhostSettings::default();
        for pose in [GhostPose::Still, GhostPose::Crouching, GhostPose::SlowWalking, GhostPose::Normal] {
            for (speed, expected) in [(0.0, 0), (50.0, 32), (100.0, 64), (150.0, 95), (200.0, 127), (250.0, 127)] {
                let frame = GhostFrame {
                    pose,
                    horizontal_speed: speed,
                    ..GhostFrame::default()
                };
                assert_eq!(GhostState::default().alpha_v2(settings, frame, 1.0), expected, "{frame:?}");
            }
        }
    }

    #[test]
    fn airborne_crouch_latches_until_landing_but_reload_keeps_priority() {
        let settings = crate::v2::GhostSettings {
            hop_direction: crate::v2::GhostHopDirection::Any,
            ..Default::default()
        };
        let mut state = GhostState::default();
        let airborne = GhostFrame {
            grounded: false,
            horizontal_speed: 250.0,
            ..GhostFrame::default()
        };
        assert_eq!(state.alpha_v2(settings, airborne, 0.0), 127);
        // Neither standing still in midair nor vertical-only movement earns eligibility.
        assert_eq!(
            state.alpha_v2(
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
        assert_eq!(state.alpha_v2(settings, airborne, 0.2), 127);
        assert_eq!(
            state.alpha_v2(
                settings,
                GhostFrame {
                    crouching: true,
                    horizontal_speed: 0.99,
                    ..airborne
                },
                0.3
            ),
            1
        );
        assert_eq!(state.alpha_v2(settings, airborne, 0.4), 127, "0.99 does not latch");
        assert_eq!(
            state.alpha_v2(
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
        assert_eq!(state.alpha_v2(settings, airborne, 0.6), 0, "exactly 1.0 latches");
        state = GhostState::default();
        assert_eq!(state.alpha_v2(settings, GhostFrame { crouching: true, ..airborne }, 1.0), 0);
        assert_eq!(state.alpha_v2(settings, airborne, 1.1), 0);
        assert_eq!(
            state.alpha_v2(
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
            state.alpha_v2(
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
        assert_eq!(state.alpha_v2(settings, airborne, 2.1), 127);
        assert_eq!(state.alpha_v2(settings, airborne, 2.34), 127);
        assert_eq!(state.alpha_v2(settings, airborne, 2.36), 0);
        assert_eq!(state.alpha_v2(settings, GhostFrame { grounded: true, ..airborne }, 2.4), 127);
        assert_eq!(
            state.alpha_v2(settings, airborne, 2.5),
            127,
            "landing clears the latch for the next flight"
        );
        assert_eq!(state.alpha_v2(settings, GhostFrame { crouching: true, ..airborne }, 2.6), 0);
        state = GhostState::default();
        assert_eq!(state.alpha_v2(settings, airborne, 2.7), 127, "identity/reset starts a new flight");
    }

    #[cfg(feature = "legacy-v1-migrate")]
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

    #[cfg(feature = "legacy-v1-migrate")]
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

    #[test]
    fn crouched_landing_holds_stealth_for_grace_window_then_reveals_or_chains_into_next_hop() {
        let settings = crate::v2::GhostSettings {
            hop_direction: crate::v2::GhostHopDirection::Any,
            ..Default::default()
        };
        let mut state = GhostState::default();
        let air_crouched = GhostFrame {
            grounded: false,
            crouching: true,
            horizontal_speed: 260.0,
            pose: GhostPose::Crouching,
            ..GhostFrame::default()
        };
        let land_crouched = GhostFrame {
            grounded: true,
            crouching: true,
            horizontal_speed: 220.0,
            pose: GhostPose::Crouching,
            ..GhostFrame::default()
        };

        assert_eq!(state.alpha_v2(settings, air_crouched, 1.0), 0);
        // Landing while holding crouch triggers 0.15s stealth grace without flashing.
        assert_eq!(state.alpha_v2(settings, land_crouched, 1.10), 0);
        assert_eq!(state.alpha_v2(settings, land_crouched, 1.24), 0);
        // Taking off again inside the grace window transitions straight back to airborne stealth.
        assert_eq!(state.alpha_v2(settings, air_crouched, 1.245), 0);

        // Landing and staying on the ground past grace reveals once the grace expires.
        assert_eq!(state.alpha_v2(settings, land_crouched, 2.00), 0);
        assert_eq!(state.alpha_v2(settings, land_crouched, 2.14), 0);
        assert_eq!(state.alpha_v2(settings, land_crouched, 2.15), settings.normal_alpha);

        // Releasing crouch or reloading immediately breaks grace stealth.
        state = GhostState::default();
        assert_eq!(state.alpha_v2(settings, air_crouched, 3.0), 0);
        assert_eq!(state.alpha_v2(settings, land_crouched, 3.05), 0);
        assert_eq!(
            state.alpha_v2(
                settings,
                GhostFrame {
                    crouching: false,
                    ..land_crouched
                },
                3.06
            ),
            settings.normal_alpha
        );
        assert_eq!(state.alpha_v2(settings, air_crouched, 4.0), 0);
        assert_eq!(state.alpha_v2(settings, land_crouched, 4.05), 0);
        assert_eq!(
            state.alpha_v2(
                settings,
                GhostFrame {
                    reloading: true,
                    ..land_crouched
                },
                4.06
            ),
            settings.normal_alpha
        );

        // Setting grace = 0 disables crouched landing grace cleanly.
        let mut no_grace = settings;
        no_grace.landing_stealth_grace_seconds = 0.0;
        state = GhostState::default();
        assert_eq!(state.alpha_v2(no_grace, air_crouched, 5.0), 0);
        assert_eq!(state.alpha_v2(no_grace, land_crouched, 5.05), settings.normal_alpha);
    }

    #[test]
    fn ghost_hop_boosts_allowed_directions_and_chains_up_to_cap() {
        let settings = crate::v2::GhostSettings {
            hop_direction: crate::v2::GhostHopDirection::Any,
            ..Default::default()
        };
        let mut state = GhostState::default();

        // Grounded tick establishes takeoff baseline.
        assert_eq!(
            state.hop_velocity_v2(
                settings,
                GhostHopInput {
                    grounded: true,
                    crouching: true,
                    can_boost: true,
                    ..GhostHopInput::default()
                },
                1.00
            ),
            None
        );

        // Cold backwards crouch-hop along yaw=0 produces (-260, 0).
        let (vx, vy) = state
            .hop_velocity_v2(
                settings,
                GhostHopInput {
                    grounded: false,
                    crouching: true,
                    wish_forward: -1.0,
                    yaw_degrees: 0.0,
                    vx: -40.0,
                    vy: 0.0,
                    vz: 240.0,
                    can_boost: true,
                    ..GhostHopInput::default()
                },
                1.02,
            )
            .expect("first backwards crouch-hop boosts");
        assert!((vx + 260.0).abs() < 1e-3 && vy.abs() < 1e-3, "got ({vx}, {vy})");

        // Airborne continuation preserves live speed without re-boosting.
        assert_eq!(
            state.hop_velocity_v2(
                settings,
                GhostHopInput {
                    grounded: false,
                    crouching: true,
                    vx,
                    vy,
                    vz: 120.0,
                    can_boost: true,
                    ..GhostHopInput::default()
                },
                1.10
            ),
            None
        );

        // Land at 1.40s then jump immediately at 1.44s -> chains 260 + 25 = 285 (strafe left yaw=0 -> (0, 285)).
        assert_eq!(
            state.hop_velocity_v2(
                settings,
                GhostHopInput {
                    grounded: true,
                    crouching: true,
                    vx: 250.0,
                    vy: 0.0,
                    can_boost: true,
                    ..GhostHopInput::default()
                },
                1.40
            ),
            None
        );
        let (sx, sy) = state
            .hop_velocity_v2(
                settings,
                GhostHopInput {
                    grounded: false,
                    crouching: true,
                    wish_right: -1.0,
                    yaw_degrees: 0.0,
                    vx: 0.0,
                    vy: 180.0,
                    vz: 220.0,
                    can_boost: true,
                    ..GhostHopInput::default()
                },
                1.44,
            )
            .expect("chained strafe crouch-hop boosts");
        assert!(sx.abs() < 1e-3 && (sy - 285.0).abs() < 1e-3, "got ({sx}, {sy})");

        // Simulate subsequent chained hops ramping 310 -> 320 cap.
        assert_eq!(
            state.hop_velocity_v2(
                settings,
                GhostHopInput {
                    grounded: true,
                    crouching: true,
                    can_boost: true,
                    ..GhostHopInput::default()
                },
                1.70
            ),
            None
        );
        let (dx, dy) = state
            .hop_velocity_v2(
                settings,
                GhostHopInput {
                    grounded: false,
                    crouching: true,
                    wish_forward: 1.0,
                    wish_right: 1.0,
                    yaw_degrees: 0.0,
                    vz: 200.0,
                    can_boost: true,
                    ..GhostHopInput::default()
                },
                1.74,
            )
            .expect("diagonal hop normalized");
        assert!((dx.hypot(dy) - 310.0).abs() < 1e-3);

        assert_eq!(
            state.hop_velocity_v2(
                settings,
                GhostHopInput {
                    grounded: true,
                    crouching: true,
                    can_boost: true,
                    ..GhostHopInput::default()
                },
                2.00
            ),
            None
        );
        let (cx, cy) = state
            .hop_velocity_v2(
                settings,
                GhostHopInput {
                    grounded: false,
                    crouching: true,
                    wish_forward: -1.0,
                    yaw_degrees: 0.0,
                    vz: 200.0,
                    can_boost: true,
                    ..GhostHopInput::default()
                },
                2.05,
            )
            .expect("capped hop boosts");
        assert!((cx + 320.0).abs() < 1e-3 && cy.abs() < 1e-3);

        // Waiting beyond chain window resets back to base 260.
        assert_eq!(
            state.hop_velocity_v2(
                settings,
                GhostHopInput {
                    grounded: true,
                    crouching: true,
                    can_boost: true,
                    ..GhostHopInput::default()
                },
                3.00
            ),
            None
        );
        let (rx, ry) = state
            .hop_velocity_v2(
                settings,
                GhostHopInput {
                    grounded: false,
                    crouching: true,
                    wish_forward: -1.0,
                    yaw_degrees: 0.0,
                    vz: 200.0,
                    can_boost: true,
                    ..GhostHopInput::default()
                },
                3.50,
            )
            .expect("stale chain resets to base boost");
        assert!((rx + 260.0).abs() < 1e-3 && ry.abs() < 1e-3);

        // Edge rejections: walking off ledge, standing jump, no WASD, disabled boost, external high impulse, boost=0.
        for bad in [
            GhostHopInput {
                grounded: false,
                crouching: true,
                wish_forward: -1.0,
                vz: 20.0,
                can_boost: true,
                ..GhostHopInput::default()
            },
            GhostHopInput {
                grounded: false,
                crouching: false,
                wish_forward: -1.0,
                vz: 200.0,
                can_boost: true,
                ..GhostHopInput::default()
            },
            GhostHopInput {
                grounded: false,
                crouching: true,
                wish_forward: 0.0,
                wish_right: 0.0,
                vz: 200.0,
                can_boost: true,
                ..GhostHopInput::default()
            },
            GhostHopInput {
                grounded: false,
                crouching: true,
                wish_forward: -1.0,
                vz: 200.0,
                can_boost: false,
                ..GhostHopInput::default()
            },
            GhostHopInput {
                grounded: false,
                crouching: true,
                wish_forward: -1.0,
                vx: 500.0,
                vz: 200.0,
                can_boost: true,
                ..GhostHopInput::default()
            },
        ] {
            let mut s = GhostState::default();
            s.hop_velocity_v2(
                settings,
                GhostHopInput {
                    grounded: true,
                    crouching: bad.crouching,
                    can_boost: true,
                    ..GhostHopInput::default()
                },
                1.0,
            );
            assert_eq!(s.hop_velocity_v2(settings, bad, 1.05), None, "{bad:?}");
        }

        let mut no_boost = settings;
        no_boost.hop_boost_speed = 0.0;
        let mut s = GhostState::default();
        s.hop_velocity_v2(
            no_boost,
            GhostHopInput {
                grounded: true,
                crouching: true,
                can_boost: true,
                ..GhostHopInput::default()
            },
            1.0,
        );
        assert_eq!(
            s.hop_velocity_v2(
                no_boost,
                GhostHopInput {
                    grounded: false,
                    crouching: true,
                    wish_forward: -1.0,
                    vz: 200.0,
                    can_boost: true,
                    ..GhostHopInput::default()
                },
                1.05,
            ),
            None
        );
    }

    #[test]
    fn hop_direction_enforces_backwards_keys_and_reveals_when_facing_travel_direction_in_air() {
        use crate::v2::GhostHopDirection;

        // Backwards (default): S / S+A / S+D boost and latch stealth; W / W+A / W+D / A / D / W+S do not.
        let backwards = crate::v2::GhostSettings::default();
        for (wf, wr, allowed) in [
            (-1.0, 0.0, true),
            (-1.0, -1.0, true),
            (-1.0, 1.0, true),
            (1.0, 0.0, false),
            (1.0, -1.0, false),
            (1.0, 1.0, false),
            (0.0, -1.0, false),
            (0.0, 1.0, false),
            (0.0, 0.0, false),
        ] {
            let mut s = GhostState::default();
            s.hop_velocity_v2(
                backwards,
                GhostHopInput {
                    grounded: true,
                    crouching: true,
                    can_boost: true,
                    ..GhostHopInput::default()
                },
                1.0,
            );
            let boosted = s.hop_velocity_v2(
                backwards,
                GhostHopInput {
                    grounded: false,
                    crouching: true,
                    wish_forward: wf,
                    wish_right: wr,
                    yaw_degrees: 0.0,
                    vx: 0.0,
                    vy: 0.0,
                    vz: 220.0,
                    can_boost: true,
                },
                1.02,
            );
            assert_eq!(boosted.is_some(), allowed, "backwards wf={wf} wr={wr}");
            let (vx, vy) = boosted.unwrap_or((160.0, 0.0));
            let alpha = s.alpha_v2(
                backwards,
                GhostFrame {
                    grounded: false,
                    crouching: true,
                    horizontal_speed: vx.hypot(vy),
                    pose: GhostPose::Crouching,
                    reloading: false,
                },
                1.02,
            );
            assert_eq!(alpha, if allowed { 0 } else { 102 }, "alpha wf={wf} wr={wr}");
        }

        // NonForward: permits sideways A/D and S/S+A/S+D, blocks forward W.
        let mut non_forward = backwards;
        non_forward.hop_direction = GhostHopDirection::NonForward;
        for (wf, wr, allowed) in [(0.0, 1.0, true), (-1.0, 1.0, true), (1.0, 0.0, false), (1.0, -1.0, false)] {
            let mut s = GhostState::default();
            s.hop_velocity_v2(
                non_forward,
                GhostHopInput {
                    grounded: true,
                    crouching: true,
                    can_boost: true,
                    ..GhostHopInput::default()
                },
                1.0,
            );
            assert_eq!(
                s.hop_velocity_v2(
                    non_forward,
                    GhostHopInput {
                        grounded: false,
                        crouching: true,
                        wish_forward: wf,
                        wish_right: wr,
                        vz: 220.0,
                        can_boost: true,
                        ..GhostHopInput::default()
                    },
                    1.02
                )
                .is_some(),
                allowed,
                "non_forward wf={wf} wr={wr}"
            );
        }

        // Scheme B: backwards crouch-hop at yaw=0° stays invisible when looking back/sideways,
        // then immediately reveals when spinning 180° in mid-air to face the travel vector (-260, 0).
        let mut s = GhostState::default();
        s.hop_velocity_v2(
            backwards,
            GhostHopInput {
                grounded: true,
                crouching: true,
                can_boost: true,
                ..GhostHopInput::default()
            },
            1.0,
        );
        let (vx, vy) = s
            .hop_velocity_v2(
                backwards,
                GhostHopInput {
                    grounded: false,
                    crouching: true,
                    wish_forward: -1.0,
                    yaw_degrees: 0.0,
                    vz: 240.0,
                    can_boost: true,
                    ..GhostHopInput::default()
                },
                1.02,
            )
            .unwrap();
        let air_frame = GhostFrame {
            grounded: false,
            crouching: true,
            horizontal_speed: vx.hypot(vy),
            pose: GhostPose::Crouching,
            reloading: false,
        };
        assert_eq!(s.alpha_v2(backwards, air_frame, 1.02), 0);

        // Turn 30 degrees (still travelling mostly backwards relative to crosshair) -> stays hidden.
        s.hop_velocity_v2(
            backwards,
            GhostHopInput {
                grounded: false,
                crouching: true,
                yaw_degrees: 30.0,
                vx,
                vy,
                vz: 180.0,
                can_boost: true,
                ..GhostHopInput::default()
            },
            1.05,
        );
        assert_eq!(s.alpha_v2(backwards, air_frame, 1.05), 0);

        // Spin 180 degrees (now facing straight along (-260, 0)) -> stealth drops immediately.
        s.hop_velocity_v2(
            backwards,
            GhostHopInput {
                grounded: false,
                crouching: true,
                yaw_degrees: 180.0,
                vx,
                vy,
                vz: 120.0,
                can_boost: true,
                ..GhostHopInput::default()
            },
            1.08,
        );
        assert_eq!(s.alpha_v2(backwards, air_frame, 1.08), 127);

        // Landing while holding crouch after an unrevealed backwards hop still honors grace window.
        let mut g = GhostState::default();
        g.hop_velocity_v2(
            backwards,
            GhostHopInput {
                grounded: true,
                crouching: true,
                can_boost: true,
                ..GhostHopInput::default()
            },
            1.0,
        );
        let (gvx, gvy) = g
            .hop_velocity_v2(
                backwards,
                GhostHopInput {
                    grounded: false,
                    crouching: true,
                    wish_forward: -1.0,
                    yaw_degrees: 0.0,
                    vz: 240.0,
                    can_boost: true,
                    ..GhostHopInput::default()
                },
                1.02,
            )
            .unwrap();
        assert_eq!(
            g.alpha_v2(
                backwards,
                GhostFrame {
                    grounded: false,
                    crouching: true,
                    horizontal_speed: gvx.hypot(gvy),
                    pose: GhostPose::Crouching,
                    reloading: false,
                },
                1.02
            ),
            0
        );
        g.hop_velocity_v2(
            backwards,
            GhostHopInput {
                grounded: true,
                crouching: true,
                vx: gvx,
                vy: gvy,
                can_boost: true,
                ..GhostHopInput::default()
            },
            1.30,
        );
        assert_eq!(
            g.alpha_v2(
                backwards,
                GhostFrame {
                    grounded: true,
                    crouching: true,
                    horizontal_speed: 220.0,
                    pose: GhostPose::Crouching,
                    reloading: false,
                },
                1.30
            ),
            0
        );
    }
}
