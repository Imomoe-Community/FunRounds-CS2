// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::primitives::{BoolOrStruct, OptionalOverride};
use crate::ThirdPersonSettings;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum GhostTeamFilter {
    #[default]
    All,
    Terrorists,
    CounterTerrorists,
}

impl GhostTeamFilter {
    pub const fn matches_team(self, team: i32) -> bool {
        match self {
            Self::All => matches!(team, 2 | 3),
            Self::Terrorists => team == 2,
            Self::CounterTerrorists => team == 3,
        }
    }

    pub const fn matches_cs_team(self, is_t: bool) -> bool {
        match self {
            Self::All => true,
            Self::Terrorists => is_t,
            Self::CounterTerrorists => !is_t,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum GhostHopDirection {
    #[default]
    Backwards,
    NonForward,
    Any,
}

impl GhostHopDirection {
    pub const fn allows_wish(self, wish_forward: f32, wish_right: f32) -> bool {
        match self {
            Self::Backwards => wish_forward < 0.0,
            Self::NonForward => wish_forward <= 0.0 && (wish_forward != 0.0 || wish_right != 0.0),
            Self::Any => wish_forward != 0.0 || wish_right != 0.0,
        }
    }

    pub const fn allows_auto_jump_wish(self, wish_forward: f32, wish_right: f32) -> bool {
        match self {
            Self::Backwards | Self::NonForward => self.allows_wish(wish_forward, wish_right),
            Self::Any => true,
        }
    }

    pub const fn allows_air_facing(self, cos_vel_to_forward: f32) -> bool {
        match self {
            Self::Backwards | Self::NonForward => cos_vel_to_forward <= 0.25,
            Self::Any => true,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct GhostSettings {
    pub team_filter: GhostTeamFilter,
    pub speed_multiplier: f32,
    pub crouch_alpha: u8,
    pub normal_alpha: u8,
    pub speed_reveal_full: f32,
    pub reveal_delay: f32,
    pub breath_interval: f32,
    pub breath_distance: f32,
    pub air_crouch_stealth: bool,
    pub landing_stealth_grace_seconds: f32,
    pub hop_direction: GhostHopDirection,
    pub hop_boost_speed: f32,
    pub hop_chain_gain: f32,
    pub hop_max_speed: f32,
    pub hop_auto_jump: bool,
    pub hide_on_radar: bool,
    pub suppress_passive_sounds: bool,
}

impl Default for GhostSettings {
    fn default() -> Self {
        Self {
            team_filter: GhostTeamFilter::All,
            speed_multiplier: 1.0,
            crouch_alpha: 0,
            normal_alpha: 127,
            speed_reveal_full: 200.0,
            reveal_delay: 0.25,
            breath_interval: 10.0,
            breath_distance: 1000.0,
            air_crouch_stealth: true,
            landing_stealth_grace_seconds: 0.15,
            hop_direction: GhostHopDirection::Backwards,
            hop_boost_speed: 260.0,
            hop_chain_gain: 25.0,
            hop_max_speed: 320.0,
            hop_auto_jump: true,
            hide_on_radar: true,
            suppress_passive_sounds: true,
        }
    }
}

impl GhostSettings {
    pub fn validate(self, owner: &str) -> Result<(), String> {
        if !self.speed_multiplier.is_finite() || self.speed_multiplier <= 0.0 || self.speed_multiplier > 10.0 {
            return Err(format!("{owner}.visual.ghost.speed_multiplier must be in (0, 10]"));
        }
        if !self.speed_reveal_full.is_finite() || self.speed_reveal_full <= 0.0 {
            return Err(format!("{owner}.visual.ghost.speed_reveal_full must be finite and > 0"));
        }
        if !self.reveal_delay.is_finite() || self.reveal_delay < 0.0 {
            return Err(format!("{owner}.visual.ghost.reveal_delay must be finite and >= 0"));
        }
        if !self.breath_interval.is_finite() || self.breath_interval < 0.0 || !self.breath_distance.is_finite() || self.breath_distance < 0.0 {
            return Err(format!(
                "{owner}.visual.ghost: breath_interval and breath_distance must be finite and >= 0"
            ));
        }
        if !self.landing_stealth_grace_seconds.is_finite() || !(0.0..=2.0).contains(&self.landing_stealth_grace_seconds) {
            return Err(format!("{owner}.visual.ghost.landing_stealth_grace_seconds must be in [0, 2]"));
        }
        if !self.hop_boost_speed.is_finite() || !(0.0..=1000.0).contains(&self.hop_boost_speed) {
            return Err(format!("{owner}.visual.ghost.hop_boost_speed must be in [0, 1000]"));
        }
        if !self.hop_chain_gain.is_finite() || !(0.0..=200.0).contains(&self.hop_chain_gain) {
            return Err(format!("{owner}.visual.ghost.hop_chain_gain must be in [0, 200]"));
        }
        if !self.hop_max_speed.is_finite() || !(0.0..=1200.0).contains(&self.hop_max_speed) {
            return Err(format!("{owner}.visual.ghost.hop_max_speed must be in [0, 1200]"));
        }
        if self.hop_boost_speed > 0.0 && self.hop_max_speed < self.hop_boost_speed {
            return Err(format!("{owner}.visual.ghost.hop_max_speed must be >= hop_boost_speed"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct HudPolicyInput {
    pub hide_all: Option<bool>,
    pub hide_radar: Option<bool>,
    pub hide_crosshair: Option<bool>,
    pub hide_player_identification: Option<bool>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HudPolicy {
    pub hide_all: bool,
    pub hide_radar: bool,
    pub hide_radar_override: Option<bool>,
    pub hide_crosshair: bool,
    pub hide_player_identification: Option<bool>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct ThirdPersonPatch {
    #[cfg_attr(feature = "schema", schemars(range(min = 15.0, max = 150.0)))]
    pub distance: Option<f32>,
    pub follow_eyes: Option<bool>,
    pub clip_camera_offset: Option<bool>,
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::positive))]
    pub return_strength: Option<f32>,
}

const fn default_t_glow_rgba() -> [u8; 4] {
    [230, 148, 61, 255]
}

const fn default_ct_glow_rgba() -> [u8; 4] {
    [88, 166, 255, 255]
}

const fn default_silhouette_max_distance_u() -> f32 {
    5000.0
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SilhouetteGlowColor {
    Team {
        #[serde(default = "default_t_glow_rgba")]
        t: [u8; 4],
        #[serde(default = "default_ct_glow_rgba")]
        ct: [u8; 4],
    },
    Custom {
        rgba: [u8; 4],
    },
}

impl Default for SilhouetteGlowColor {
    fn default() -> Self {
        Self::Team {
            t: default_t_glow_rgba(),
            ct: default_ct_glow_rgba(),
        }
    }
}

impl SilhouetteGlowColor {
    pub const fn resolve(self, team: i32) -> [u8; 4] {
        match self {
            Self::Team { t, ct } => match team {
                2 => t,
                3 => ct,
                _ => [255, 255, 255, 255],
            },
            Self::Custom { rgba } => rgba,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SilhouetteGlowAudience {
    #[default]
    Enemies,
    Allies,
    All,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SilhouetteGlowSpectators {
    #[default]
    Off,
    FollowTarget,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SilhouetteGlowHiddenTargets {
    #[default]
    RespectVisibility,
    Reveal,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct SilhouetteGlowSettings {
    pub color: SilhouetteGlowColor,
    pub audience: SilhouetteGlowAudience,
    #[serde(default = "default_silhouette_max_distance_u")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::positive, range(max = 32768.0)))]
    pub max_distance_u: f32,
    #[cfg_attr(feature = "schema", schemars(range(min = 0.0, max = 32768.0)))]
    pub min_distance_u: f32,
    pub spectators: SilhouetteGlowSpectators,
    pub hidden_targets: SilhouetteGlowHiddenTargets,
}

impl Default for SilhouetteGlowSettings {
    fn default() -> Self {
        Self {
            color: SilhouetteGlowColor::default(),
            audience: SilhouetteGlowAudience::Enemies,
            max_distance_u: default_silhouette_max_distance_u(),
            min_distance_u: 0.0,
            spectators: SilhouetteGlowSpectators::Off,
            hidden_targets: SilhouetteGlowHiddenTargets::RespectVisibility,
        }
    }
}

impl SilhouetteGlowSettings {
    pub fn validate(self, owner: &str) -> Result<(), String> {
        if !self.max_distance_u.is_finite() || self.max_distance_u <= 0.0 || self.max_distance_u > 32768.0 {
            return Err(format!("{owner}.visual.silhouette_glow.max_distance_u must be in (0, 32768]"));
        }
        if !self.min_distance_u.is_finite() || self.min_distance_u < 0.0 || self.min_distance_u >= self.max_distance_u {
            return Err(format!("{owner}.visual.silhouette_glow.min_distance_u must be in [0, max_distance_u)"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct VisualPackInput {
    pub rgba: OptionalOverride<[u8; 4]>,
    #[cfg_attr(feature = "schema", schemars(range(min = 1, max = 179)))]
    pub fov: OptionalOverride<i32>,
    pub hud: Option<HudPolicyInput>,
    pub ghost: BoolOrStruct<GhostSettings>,
    pub third_person: BoolOrStruct<ThirdPersonPatch>,
    pub silhouette_glow: BoolOrStruct<SilhouetteGlowSettings>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VisualLayer {
    pub rgba: OptionalOverride<[u8; 4]>,
    pub fov: OptionalOverride<i32>,
    pub hud: HudPolicyInput,
    pub ghost: BoolOrStruct<GhostSettings>,
    pub third_person: OptionalOverride<ThirdPersonSettings>,
    pub silhouette_glow: BoolOrStruct<SilhouetteGlowSettings>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VisualPack {
    pub rgba: Option<[u8; 4]>,
    pub fov: Option<i32>,
    pub hud: HudPolicy,
    /// Winning Ghost settings (already selected highest-priority winner, including explicit clear).
    /// When `team_filter` does not match the live player's team, callers must NOT fall back to lower layers.
    pub ghost: Option<GhostSettings>,
    pub third_person: Option<ThirdPersonSettings>,
    pub silhouette_glow: Option<SilhouetteGlowSettings>,
}

impl VisualPackInput {
    pub fn resolve(self, owner: &str) -> Result<VisualLayer, String> {
        if let OptionalOverride::Value(fov) = self.fov
            && !(1..=179).contains(&fov)
        {
            return Err(format!("{owner}.visual.fov must be between 1 and 179"));
        }
        if let BoolOrStruct::Value(ghost) = self.ghost {
            ghost.validate(owner)?;
        }
        if let BoolOrStruct::Value(glow) = self.silhouette_glow {
            glow.validate(owner)?;
        }
        let third_person = match self.third_person {
            BoolOrStruct::Unset => OptionalOverride::Unset,
            BoolOrStruct::Clear => OptionalOverride::Clear,
            BoolOrStruct::Value(patch) => {
                let d = ThirdPersonSettings::default();
                let s = ThirdPersonSettings {
                    distance: patch.distance.unwrap_or(d.distance),
                    follow_eyes: patch.follow_eyes.unwrap_or(d.follow_eyes),
                    clip_camera_offset: patch.clip_camera_offset.unwrap_or(d.clip_camera_offset),
                    return_strength: patch.return_strength.unwrap_or(d.return_strength),
                };
                s.validate().map_err(|error| format!("{owner}.visual.{error}"))?;
                OptionalOverride::Value(s)
            }
        };
        Ok(VisualLayer {
            rgba: self.rgba,
            fov: self.fov,
            hud: self.hud.unwrap_or_default(),
            ghost: self.ghost,
            third_person,
            silhouette_glow: self.silhouette_glow,
        })
    }
}

impl VisualLayer {
    pub fn compose(&mut self, overlay: Self) {
        if !overlay.rgba.is_unset() {
            self.rgba = overlay.rgba;
        }
        if !overlay.fov.is_unset() {
            self.fov = overlay.fov;
        }
        if let Some(v) = overlay.hud.hide_all {
            self.hud.hide_all = Some(v);
        }
        if let Some(v) = overlay.hud.hide_radar {
            self.hud.hide_radar = Some(v);
        }
        if let Some(v) = overlay.hud.hide_crosshair {
            self.hud.hide_crosshair = Some(v);
        }
        if let Some(v) = overlay.hud.hide_player_identification {
            self.hud.hide_player_identification = Some(v);
        }
        // Highest-priority Ghost (Value OR explicit Clear) suppresses lower layers without fallback.
        if !overlay.ghost.is_unset() {
            self.ghost = overlay.ghost;
        }
        if !overlay.third_person.is_unset() {
            self.third_person = overlay.third_person;
        }
        if !overlay.silhouette_glow.is_unset() {
            self.silhouette_glow = overlay.silhouette_glow;
        }
    }

    pub fn materialize(self) -> VisualPack {
        VisualPack {
            rgba: self.rgba.apply(None),
            fov: self.fov.apply(None),
            hud: HudPolicy {
                hide_all: self.hud.hide_all.unwrap_or(false),
                hide_radar: self.hud.hide_radar.unwrap_or(false),
                hide_radar_override: self.hud.hide_radar,
                hide_crosshair: self.hud.hide_crosshair.unwrap_or(false),
                hide_player_identification: self.hud.hide_player_identification,
            },
            ghost: self.ghost.apply(None),
            third_person: self.third_person.apply(None),
            silhouette_glow: self.silhouette_glow.apply(None),
        }
    }
}
