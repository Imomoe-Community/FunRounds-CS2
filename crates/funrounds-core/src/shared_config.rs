// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{item_classname, weapon_slot};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct CashPrices {
    pub c4_cash: u32,
    pub healthshot_cash: u32,
    pub chicken_cash: u32,
    pub c4_score: u32,
    pub healthshot_score: u32,
    pub chicken_score: u32,
}

impl Default for CashPrices {
    fn default() -> Self {
        Self {
            c4_cash: 10_000,
            healthshot_cash: 4_000,
            chicken_cash: 1,
            c4_score: 5,
            healthshot_score: 5,
            chicken_score: 1,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, Eq, PartialEq, Ord, PartialOrd)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
    Critical,
}

impl std::fmt::Display for LogLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Debug => "DEBUG",
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Error => "ERROR",
            Self::Critical => "CRITICAL",
        })
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct LoggingConfig {
    /// Minimum severity written to the daily file. Management audits are always recorded.
    pub file_level: LogLevel,
    /// Minimum console severity. The selected mode is also shown once at round start.
    pub console_level: LogLevel,
    /// Calendar days to retain, including today.
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    pub retention_days: u32,
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            file_level: LogLevel::Info,
            console_level: LogLevel::Warn,
            retention_days: 30,
        }
    }
}

const EXPOSURE_MIN: f64 = 0.5;
const EXPOSURE_MAX: f64 = 2.0;
const FADE_MAX: f64 = 1.0;
const COOLDOWN_MAX: f64 = 3.0;

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct NightVisionSettings {
    /// Minimum exposure.
    #[cfg_attr(feature = "schema", schemars(transform = exposure_bounds))]
    pub exposure_min: f64,
    /// Maximum exposure.
    #[cfg_attr(feature = "schema", schemars(transform = exposure_bounds))]
    pub exposure_max: f64,
    /// Exposure transition time in seconds.
    #[cfg_attr(feature = "schema", schemars(transform = fade_bounds))]
    pub fade_seconds: f64,
    /// Time between successful toggles, in seconds.
    #[cfg_attr(feature = "schema", schemars(transform = cooldown_bounds))]
    pub cooldown_seconds: f64,
    /// Optional game-relative post-processing resource (.vpost, not .vpost_c).
    #[cfg_attr(
        feature = "schema",
        schemars(regex(pattern = r"^(?:[A-Za-z0-9_-][A-Za-z0-9_.-]*/)*[A-Za-z0-9_-][A-Za-z0-9_.-]*\.vpost(?![\s\S])"))
    )]
    pub post_processing_resource: Option<String>,
    /// Optional sound cue played only to the player on activation.
    #[cfg_attr(feature = "schema", schemars(regex(pattern = "\\S")))]
    pub cue_on: Option<String>,
    /// Optional sound cue played only to the player on deactivation.
    #[cfg_attr(feature = "schema", schemars(regex(pattern = "\\S")))]
    pub cue_off: Option<String>,
}

impl Default for NightVisionSettings {
    fn default() -> Self {
        Self {
            exposure_min: 1.5,
            exposure_max: 1.5,
            fade_seconds: 0.0,
            cooldown_seconds: 0.0,
            post_processing_resource: None,
            cue_on: None,
            cue_off: None,
        }
    }
}

impl NightVisionSettings {
    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        if !(EXPOSURE_MIN..=EXPOSURE_MAX).contains(&self.exposure_min) || !(self.exposure_min..=EXPOSURE_MAX).contains(&self.exposure_max) {
            return Err("require 0.5 <= exposure_min <= exposure_max <= 2.0");
        }
        if !(0.0..=FADE_MAX).contains(&self.fade_seconds) {
            return Err("fade_seconds must be in [0, 1]");
        }
        if !(0.0..=COOLDOWN_MAX).contains(&self.cooldown_seconds) {
            return Err("cooldown_seconds must be in [0, 3]");
        }
        if let Some(path) = &self.post_processing_resource
            && !valid_resource_path(path, ".vpost")
        {
            return Err("post_processing_resource must be a game-relative .vpost path");
        }
        if self.cue_on.iter().chain(&self.cue_off).any(|cue| cue.trim().is_empty()) {
            return Err("cue_on and cue_off must be nonempty names or null");
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct QuickDefuseSettings {
    /// Game-relative path to a mounted compiled Panorama layout (.vxml_c).
    #[cfg_attr(
        feature = "schema",
        schemars(regex(pattern = r"^(?!.*\.\.)(?:[A-Za-z0-9_-][A-Za-z0-9_.-]*/)*[A-Za-z0-9_-][A-Za-z0-9_.-]*\.vxml_c(?![\s\S])"))
    )]
    pub layout_resource: String,
}

impl QuickDefuseSettings {
    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        if self.layout_resource.contains("..") || !valid_resource_path(&self.layout_resource, ".vxml_c") {
            return Err("layout_resource must be a game-relative .vxml_c path without '..'");
        }
        Ok(())
    }
}

fn valid_resource_path(path: &str, suffix: &str) -> bool {
    path.strip_suffix(suffix).is_some_and(|stem| {
        stem.split('/').all(|part| {
            let mut bytes = part.bytes();
            let name_byte = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-');
            bytes.next().is_some_and(name_byte) && bytes.all(|byte| name_byte(byte) || byte == b'.')
        })
    })
}

#[cfg(feature = "schema")]
fn number_bounds(schema: &mut schemars::Schema, min: f64, max: f64) {
    schema.insert("minimum".into(), serde_json::json!(min));
    schema.insert("maximum".into(), serde_json::json!(max));
}

#[cfg(feature = "schema")]
fn exposure_bounds(schema: &mut schemars::Schema) {
    number_bounds(schema, EXPOSURE_MIN, EXPOSURE_MAX);
}

#[cfg(feature = "schema")]
fn fade_bounds(schema: &mut schemars::Schema) {
    number_bounds(schema, 0.0, FADE_MAX);
}

#[cfg(feature = "schema")]
fn cooldown_bounds(schema: &mut schemars::Schema) {
    number_bounds(schema, 0.0, COOLDOWN_MAX);
}

pub(crate) fn equipment_input_error(owner: &str, item: &str) -> String {
    if item == "knife" || item == "weapon_knife" {
        return format!("{owner}: knife is configured separately from equipment; use give_knife");
    }
    if let Some(id) = item.strip_prefix("weapon_")
        && item_classname(id).is_some()
    {
        return format!("{owner}: use canonical item ID '{id}' without the 'weapon_' prefix");
    }
    format!("{owner}: equipment item '{item}' is not in the supported CS2 item whitelist")
}

pub(crate) fn supported_equipment_id(item: &str) -> bool {
    weapon_slot(item).is_some() && item != "knife"
}
