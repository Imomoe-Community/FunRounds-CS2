// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use serde::Deserialize;

const EQUAL_HEALTH_SECONDS: f64 = 6.0;
const INTERRUPT_SECONDS: f64 = 0.5;
// Match the Source SDK default world extent (worldsize.h).
const MAX_STASIS_DISTANCE: f32 = 32_768.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TemporalStasis {
    pub max_distance: f32,
    pub min_duration: f64,
    pub max_duration: f64,
    pub caster_speed_multiplier: f32,
}

impl Default for TemporalStasis {
    fn default() -> Self {
        Self {
            max_distance: 3000.0,
            min_duration: 0.5,
            max_duration: 10.0,
            caster_speed_multiplier: 0.35,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub(crate) struct TemporalStasisInput {
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    max_distance: Option<f32>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    min_duration: Option<f64>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    max_duration: Option<f64>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    caster_speed_multiplier: Option<f32>,
}

impl TemporalStasisInput {
    pub(crate) fn resolve(self, base: Option<TemporalStasis>) -> Result<TemporalStasis, String> {
        let base = base.unwrap_or_default();
        let settings = TemporalStasis {
            max_distance: self.max_distance.unwrap_or(base.max_distance),
            min_duration: self.min_duration.unwrap_or(base.min_duration),
            max_duration: self.max_duration.unwrap_or(base.max_duration),
            caster_speed_multiplier: self.caster_speed_multiplier.unwrap_or(base.caster_speed_multiplier),
        };
        if !settings.max_distance.is_finite() || settings.max_distance <= 0.0 || settings.max_distance > MAX_STASIS_DISTANCE {
            return Err("max_distance must be finite and in (0, 32768]".into());
        }
        if !settings.min_duration.is_finite()
            || !settings.max_duration.is_finite()
            || settings.min_duration <= 0.0
            || settings.min_duration > settings.max_duration
        {
            return Err("require finite durations with 0 < min_duration <= max_duration".into());
        }
        if !settings.caster_speed_multiplier.is_finite() || settings.caster_speed_multiplier <= 0.0 || settings.caster_speed_multiplier > 1.0 {
            return Err("caster_speed_multiplier must be finite and in (0, 1]".into());
        }
        Ok(settings)
    }
}

impl TemporalStasis {
    pub fn duration(self, target_hp: i32, caster_hp: i32) -> Option<f64> {
        (target_hp > 0 && caster_hp > 0)
            .then(|| (EQUAL_HEALTH_SECONDS * f64::from(target_hp) / f64::from(caster_hp)).clamp(self.min_duration, self.max_duration))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ZeusMode {
    #[default]
    Transfer,
    Stasis,
}

/// A held inspect key never creates a fresh press after changing weapons.
#[derive(Default)]
pub struct InspectEdge(Option<bool>);

impl InspectEdge {
    pub fn update(&mut self, down: bool) -> bool {
        self.0.replace(down) == Some(false) && down
    }
}

#[derive(Default)]
pub struct WeaponModeSwitch {
    mode: ZeusMode,
    inspect: InspectEdge,
}

impl WeaponModeSwitch {
    pub fn mode(&self) -> ZeusMode {
        self.mode
    }

    pub fn update(&mut self, inspect: bool, holding_zeus: bool) -> Option<ZeusMode> {
        let rose = self.inspect.update(inspect);
        if !rose || !holding_zeus {
            return None;
        }
        self.mode = match self.mode {
            ZeusMode::Transfer => ZeusMode::Stasis,
            ZeusMode::Stasis => ZeusMode::Transfer,
        };
        Some(self.mode)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StasisClock {
    Channeling { deadline: f64 },
    Recovery { until: f64 },
    Finished,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StasisStep {
    Hold,
    Interrupted,
    Release,
    Complete,
}

impl StasisClock {
    pub fn lock(now: f64, duration: f64) -> Self {
        Self::Channeling { deadline: now + duration }
    }

    /// Identity/weapon invalidation takes priority even during interrupt recovery.
    /// Completion requires a valid hold through the deadline, and is consumed here.
    pub fn advance(&mut self, now: f64, valid: bool, maintained: bool) -> StasisStep {
        if !valid {
            *self = Self::Finished;
            return StasisStep::Release;
        }
        match *self {
            Self::Channeling { .. } if !maintained => {
                *self = Self::Recovery {
                    until: now + INTERRUPT_SECONDS,
                };
                StasisStep::Interrupted
            }
            Self::Channeling { deadline } if now >= deadline => {
                *self = Self::Finished;
                StasisStep::Complete
            }
            Self::Recovery { until } if now >= until => {
                *self = Self::Finished;
                StasisStep::Release
            }
            Self::Finished => StasisStep::Release,
            _ => StasisStep::Hold,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_validates_stasis_limits_and_keeps_existing_transfer_opt_in() {
        use crate::{Config, config::tests::setting};
        use serde_json::json;
        let base = r#"{"modes":[{"id":"time","enabled":true,"name":"Time","description":"Time",
            "loadout":{"weapons":["taser"]}}]}"#;
        let transfer = setting(base, "/modes/0/combat/taser_charge", json!(2));
        let transfer = setting(&transfer, "/modes/0/abilities/chrono", json!(true));
        let both = setting(&transfer, "/modes/0/abilities/weapon_mode_switch", json!(true));
        let stasis = |source, settings| Config::parse(&setting(source, "/modes/0/abilities/temporal_stasis", settings));
        let config = stasis(&both, json!({})).unwrap();
        assert_eq!(config.modes[0].temporal_stasis, Some(TemporalStasis::default()));
        assert_eq!(config.modes[0].temporal_stasis.unwrap().max_distance, 3000.0);
        let custom = stasis(&both, json!({"max_distance": 1200})).unwrap();
        assert_eq!(custom.modes[0].temporal_stasis.unwrap().max_distance, 1200.0);
        for limits in [
            json!({"max_distance":0}),
            json!({"max_distance":-1}),
            json!({"max_distance":"inf"}),
            json!({"max_distance":"nan"}),
            json!({"max_distance":32769}),
            json!({"min_duration":"nan"}),
            json!({"min_duration":0}),
            json!({"max_duration":"inf"}),
            json!({"max_duration":0.25}),
            json!({"caster_speed_multiplier":1.1}),
        ] {
            assert!(stasis(&both, limits.clone()).is_err(), "{limits}");
        }
        let only_transfer = Config::parse(&transfer).unwrap();
        assert!(!only_transfer.modes[0].weapon_mode_switch);
        assert!(only_transfer.modes[0].temporal_stasis.is_none());
        assert!(stasis(&both, json!(false)).is_err());
        assert!(stasis(&transfer, json!({})).is_err());
        assert!(stasis(base, json!({})).is_ok());
    }

    #[test]
    fn only_a_fresh_inspect_edge_while_holding_zeus_switches_mode() {
        let mut input = WeaponModeSwitch::default();
        assert_eq!(input.update(true, true), None);
        assert_eq!(input.update(false, false), None);
        assert_eq!(input.update(true, false), None);
        assert_eq!(input.update(true, true), None);
        assert_eq!(input.mode(), ZeusMode::Transfer);
        assert_eq!(input.update(false, true), None);
        assert_eq!(input.update(true, true), Some(ZeusMode::Stasis));
        assert_eq!(input.update(true, true), None);
        assert_eq!(input.update(false, true), None);
        assert_eq!(input.update(true, true), Some(ZeusMode::Transfer));
    }

    #[test]
    fn health_is_sampled_on_lock_and_completion_is_consumed_once() {
        let config = TemporalStasis::default();
        assert_eq!(config.duration(100, 100), Some(6.0));
        assert_eq!(config.duration(1, 100), Some(0.5));
        assert_eq!(config.duration(100, 1), Some(10.0));
        assert_eq!(config.duration(100, 0), None);
        let mut clock = StasisClock::lock(42.0, config.duration(100, 100).unwrap());
        assert_eq!(config.duration(50, 100), Some(3.0));
        assert_eq!(clock.advance(45.0, true, true), StasisStep::Hold);
        assert_eq!(clock.advance(48.0, true, true), StasisStep::Complete);
        assert_eq!(clock.advance(48.1, true, true), StasisStep::Release);
    }

    #[test]
    fn interrupt_has_its_own_half_second_and_lifecycle_invalidity_releases_it_immediately() {
        let mut clock = StasisClock::lock(0.0, 2.5);
        assert_eq!(clock.advance(2.5, true, false), StasisStep::Interrupted);
        assert_eq!(clock.advance(2.99, true, true), StasisStep::Hold);
        assert_eq!(clock.advance(3.0, true, true), StasisStep::Release);
        let mut clock = StasisClock::lock(0.0, 6.0);
        assert_eq!(clock.advance(1.0, true, false), StasisStep::Interrupted);
        assert_eq!(clock.advance(1.1, false, true), StasisStep::Release);
        let mut clock = StasisClock::lock(0.0, 6.0);
        assert_eq!(clock.advance(6.0, false, true), StasisStep::Release);
    }
}
