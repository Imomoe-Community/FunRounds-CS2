// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::config::{Leaf, OptionalOverride, choose_optional};
use serde::Deserialize;
use std::collections::HashSet;

pub const DEFAULT_CHARGE_PARTICLE: &str = "particles/weapons/cs_weapon_fx/weapon_taser_glow.vpcf";
pub const DEFAULT_FIRE_PARTICLE: &str = "particles/weapons/cs_weapon_fx/weapon_tracers_taser.vpcf";
pub const DEFAULT_CHARGE_PARTICLE_INTERVAL: f32 = 0.1;
pub const DEFAULT_CHARGE_SOUND_CUE: &str = "funrounds.tactical.weapon_charge_start";
pub const DEFAULT_FIRE_SOUND_CUE: &str = "funrounds.tactical.weapon_charge_fire";

#[derive(Clone, Debug, PartialEq)]
pub struct WeaponChargeSettings {
    pub hold_seconds: f32,
    pub particle_feedback: bool,
    pub charge_particle: Option<String>,
    pub fire_particle: Option<String>,
    pub charge_particle_interval: f32,
    pub charge_sound_cue: Option<String>,
    pub fire_sound_cue: Option<String>,
}

impl Default for WeaponChargeSettings {
    fn default() -> Self {
        Self {
            hold_seconds: 0.5,
            particle_feedback: false,
            charge_particle: Some(DEFAULT_CHARGE_PARTICLE.to_owned()),
            fire_particle: Some(DEFAULT_FIRE_PARTICLE.to_owned()),
            charge_particle_interval: DEFAULT_CHARGE_PARTICLE_INTERVAL,
            charge_sound_cue: Some(DEFAULT_CHARGE_SOUND_CUE.to_owned()),
            fire_sound_cue: Some(DEFAULT_FIRE_SOUND_CUE.to_owned()),
        }
    }
}

fn valid_particle_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.chars().any(|c| c.is_whitespace() || c.is_control() || c == '\\')
        && !path.split('/').any(|segment| segment.is_empty() || segment == "." || segment == "..")
        && path.ends_with(".vpcf")
}

fn valid_spatial_cue(cue: &str) -> bool {
    cue.strip_prefix("funrounds.tactical.")
        .or_else(|| cue.strip_prefix("funrounds.flavor."))
        .is_some_and(|name| !name.is_empty() && !name.contains('.') && !name.chars().any(|c| c.is_whitespace() || c.is_control()))
}

impl WeaponChargeSettings {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !self.hold_seconds.is_finite() || self.hold_seconds <= 0.0 || self.hold_seconds > 10.0 {
            return Err("weapon_charge.hold_seconds must be finite and in (0, 10]");
        }
        if !self.charge_particle_interval.is_finite() || self.charge_particle_interval < 0.0 {
            return Err("weapon_charge.charge_particle_interval must be finite and nonnegative");
        }
        if self.charge_particle.as_deref().is_some_and(|path| !valid_particle_path(path)) {
            return Err("weapon_charge.charge_particle must be a relative .vpcf asset path");
        }
        if self.fire_particle.as_deref().is_some_and(|path| !valid_particle_path(path)) {
            return Err("weapon_charge.fire_particle must be a relative .vpcf asset path");
        }
        if self.charge_sound_cue.as_deref().is_some_and(|cue| !valid_spatial_cue(cue)) {
            return Err("weapon_charge.charge_sound_cue must name a funrounds.tactical or funrounds.flavor cue");
        }
        if self.fire_sound_cue.as_deref().is_some_and(|cue| !valid_spatial_cue(cue)) {
            return Err("weapon_charge.fire_sound_cue must name a funrounds.tactical or funrounds.flavor cue");
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub(crate) struct WeaponChargeInput {
    /// Hold duration in seconds before opening a single native shot, in `(0, 10]`.
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    hold_seconds: Option<f32>,
    /// Enable muzzle charge and shot tracer particle feedback (`false` disables both particles).
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    particle_feedback: Option<bool>,
    /// Relative `.vpcf` particle attached to the muzzle while charging (`false`/`null` disables; defaults to stock taser glow).
    #[serde(default)]
    charge_particle: Leaf<OptionalOverride<String>>,
    /// Relative `.vpcf` tracer particle spawned on charged fire (`false`/`null` disables; defaults to stock taser tracer).
    #[serde(default)]
    fire_particle: Leaf<OptionalOverride<String>>,
    /// Charge particle re-emit interval in seconds (`>= 0`; `0` spawns once per charge without re-emission; default `0.1`).
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    #[cfg_attr(feature = "schema", schemars(transform = crate::nonnegative_override))]
    charge_particle_interval: Option<f32>,
    /// Spatial sound-provider cue (`funrounds.tactical.<name>` or `funrounds.flavor.<name>`) played while charging (`false`/`null` silences; default `funrounds.tactical.weapon_charge_start`).
    #[serde(default)]
    charge_sound_cue: Leaf<OptionalOverride<String>>,
    /// Spatial sound-provider cue (`funrounds.tactical.<name>` or `funrounds.flavor.<name>`) played on charged fire (`false`/`null` silences; default `funrounds.tactical.weapon_charge_fire`).
    #[serde(default)]
    fire_sound_cue: Leaf<OptionalOverride<String>>,
}

impl WeaponChargeInput {
    pub(crate) fn resolve(self, base: Option<WeaponChargeSettings>) -> Result<WeaponChargeSettings, String> {
        let base = base.unwrap_or_default();
        let settings = WeaponChargeSettings {
            hold_seconds: self.hold_seconds.unwrap_or(base.hold_seconds),
            particle_feedback: self.particle_feedback.unwrap_or(base.particle_feedback),
            charge_particle: choose_optional(
                self.charge_particle.0,
                base.charge_particle.map(OptionalOverride::Value),
                "charge_particle",
            )?,
            fire_particle: choose_optional(self.fire_particle.0, base.fire_particle.map(OptionalOverride::Value), "fire_particle")?,
            charge_particle_interval: self.charge_particle_interval.unwrap_or(base.charge_particle_interval),
            charge_sound_cue: choose_optional(
                self.charge_sound_cue.0,
                base.charge_sound_cue.map(OptionalOverride::Value),
                "charge_sound_cue",
            )?,
            fire_sound_cue: choose_optional(self.fire_sound_cue.0, base.fire_sound_cue.map(OptionalOverride::Value), "fire_sound_cue")?,
        };
        settings.validate().map_err(str::to_owned)?;
        Ok(settings)
    }
}

impl crate::Config {
    /// Returns deduplicated non-stock `.vpcf` particle paths configured across all modes.
    pub fn custom_weapon_charge_particles(&self) -> Vec<String> {
        let mut seen = HashSet::from([DEFAULT_CHARGE_PARTICLE.to_owned(), DEFAULT_FIRE_PARTICLE.to_owned()]);
        let mut custom = Vec::new();
        for mode in self.modes.iter().chain(self.warmup.iter().map(|warmup| &warmup.mode)) {
            let Some(settings) = &mode.weapon_charge else { continue };
            for particle in [&settings.charge_particle, &settings.fire_particle].into_iter().flatten() {
                if seen.insert(particle.clone()) {
                    custom.push(particle.clone());
                }
            }
        }
        custom
    }
}

/// A firearm whose native primary-fire action can be gated as a single shot.
pub fn chargeable_firearm(name: &str) -> bool {
    matches!(
        crate::item_id(name).and_then(crate::weapon_slot),
        Some(crate::WeaponSlot::Primary | crate::WeaponSlot::Secondary)
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChargeGate {
    Block,
    Open,
}

#[derive(Clone, Copy, Debug, Default)]
enum State {
    #[default]
    AwaitRelease,
    Ready,
    Charging(f64),
}

/// Per-life, per-weapon press state. Reset to `default()` on a weapon change.
#[derive(Debug, Default)]
pub struct WeaponCharge {
    state: State,
    repeat_while_held: bool,
    last_update: Option<f64>,
}

impl WeaponCharge {
    pub fn new(repeat_while_held: bool) -> Self {
        Self {
            repeat_while_held,
            ..Self::default()
        }
    }

    pub fn is_charging(&self) -> bool {
        matches!(self.state, State::Charging(_))
    }

    pub fn remaining(&self, now: f64, settings: &WeaponChargeSettings) -> Option<f64> {
        let State::Charging(start) = self.state else { return None };
        Some((f64::from(settings.hold_seconds) - (now - start)).max(0.0))
    }

    /// Observe a release or an unusable held trigger without advancing charge time.
    pub fn observe_trigger(&mut self, held: bool, can_charge: bool) {
        if !held {
            self.state = State::Ready;
        } else if !can_charge {
            self.state = State::AwaitRelease;
        }
    }

    /// Close the shot window and rearm only weapons that can repeat while held.
    pub fn observe_shot(&mut self) {
        self.state = if self.repeat_while_held { State::Ready } else { State::AwaitRelease };
    }

    /// `shot` reports an observed native shot, rather than an attempted fire.
    /// A shot always closes the gate. Repeatable weapons start a fresh charge
    /// on the next update; invalidation always requires a release.
    pub fn update(&mut self, now: f64, held: bool, can_charge: bool, native_ready: bool, shot: bool, settings: &WeaponChargeSettings) -> ChargeGate {
        let previous = self.last_update.replace(now);
        let usable = held && can_charge && now.is_finite() && previous.is_none_or(|last| now >= last) && settings.validate().is_ok();
        if !usable {
            self.observe_trigger(held, usable);
            return ChargeGate::Block;
        }
        if shot {
            self.observe_shot();
            return ChargeGate::Block;
        }
        match self.state {
            State::AwaitRelease => ChargeGate::Block,
            State::Ready => {
                self.state = State::Charging(now);
                ChargeGate::Block
            }
            State::Charging(start) if now - start >= f64::from(settings.hold_seconds) && native_ready => ChargeGate::Open,
            State::Charging(_) => ChargeGate::Block,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Capabilities, Config};

    const MODE: &str = r#"{
    "modes": [
        {
            "id": "charge",
            "enabled": true,
            "name": "Charge",
            "description": "Charge"
        }
    ]
}"#;

    fn update(state: &mut WeaponCharge, now: f64, held: bool, usable: bool, ready: bool, shot: bool) -> ChargeGate {
        state.update(now, held, usable, ready, shot, &WeaponChargeSettings::default())
    }

    #[test]
    fn one_native_shot_requires_a_new_release_and_full_hold() {
        let mut state = WeaponCharge::default();
        assert_eq!(update(&mut state, 0.0, true, true, true, false), ChargeGate::Block);
        assert_eq!(update(&mut state, 1.0, true, true, true, false), ChargeGate::Block);
        assert_eq!(update(&mut state, 1.1, false, true, true, false), ChargeGate::Block);
        assert_eq!(update(&mut state, 2.0, true, true, true, false), ChargeGate::Block);
        assert_eq!(update(&mut state, 2.49, true, true, true, false), ChargeGate::Block);
        assert_eq!(update(&mut state, 2.5, true, true, true, false), ChargeGate::Open);
        assert_eq!(update(&mut state, 2.51, true, true, true, true), ChargeGate::Block);
        assert_eq!(update(&mut state, 20.0, true, true, true, false), ChargeGate::Block);
        update(&mut state, 21.0, false, true, true, false);
        assert_eq!(update(&mut state, 21.1, true, true, true, false), ChargeGate::Block);
        assert_eq!(update(&mut state, 21.6, true, true, true, false), ChargeGate::Open);
    }

    #[test]
    fn repeatable_shots_reblock_then_start_a_new_full_hold() {
        let mut state = WeaponCharge::new(true);
        assert_eq!(update(&mut state, 0.0, true, true, true, false), ChargeGate::Block);
        assert_eq!(update(&mut state, 1.0, true, true, true, false), ChargeGate::Block);
        assert!(!state.is_charging());
        update(&mut state, 2.0, false, true, true, false);
        for start in [3.0, 4.0, 5.0] {
            assert_eq!(update(&mut state, start, true, true, true, false), ChargeGate::Block);
            assert!(state.is_charging());
            assert_eq!(update(&mut state, start + 0.49, true, true, true, false), ChargeGate::Block);
            assert_eq!(update(&mut state, start + 0.5, true, true, true, false), ChargeGate::Open);
            assert_eq!(update(&mut state, start + 0.51, true, true, true, true), ChargeGate::Block);
            assert!(!state.is_charging());
        }
    }

    #[test]
    fn post_shot_invalidation_cannot_rearm_a_held_trigger() {
        for (shot_time, can_charge) in [(1.6, false), (1.4, true)] {
            let mut state = WeaponCharge::new(true);
            update(&mut state, 0.0, false, true, true, false);
            update(&mut state, 1.0, true, true, true, false);
            assert_eq!(update(&mut state, 1.5, true, true, true, false), ChargeGate::Open);
            assert_eq!(update(&mut state, shot_time, true, can_charge, true, true), ChargeGate::Block);
            assert_eq!(update(&mut state, 2.0, true, true, true, false), ChargeGate::Block);
            assert!(!state.is_charging());
            update(&mut state, 3.0, false, true, true, false);
            update(&mut state, 4.0, true, true, true, false);
            assert_eq!(update(&mut state, 4.5, true, true, true, false), ChargeGate::Open);
        }
    }

    #[test]
    fn cancellation_and_invalidation_require_a_fresh_press() {
        let mut state = WeaponCharge::default();
        update(&mut state, 0.0, false, true, true, false);
        update(&mut state, 1.0, true, true, true, false);
        update(&mut state, 1.3, false, true, true, false);
        assert_eq!(update(&mut state, 1.4, true, true, true, false), ChargeGate::Block);
        assert_eq!(update(&mut state, 1.7, true, true, true, false), ChargeGate::Block);
        assert_eq!(update(&mut state, 1.8, true, false, false, false), ChargeGate::Block);
        assert_eq!(update(&mut state, 3.0, true, true, true, false), ChargeGate::Block);
        update(&mut state, 3.1, false, true, true, false);
        update(&mut state, 4.0, true, true, true, false);
        assert_eq!(update(&mut state, 3.9, true, true, true, false), ChargeGate::Block);
        assert_eq!(update(&mut state, 5.0, true, true, true, false), ChargeGate::Block);
    }

    #[test]
    fn full_charge_waits_for_native_cooldown_without_restarting() {
        let mut state = WeaponCharge::default();
        update(&mut state, 0.0, false, true, true, false);
        update(&mut state, 1.0, true, true, false, false);
        assert_eq!(update(&mut state, 1.6, true, true, false, false), ChargeGate::Block);
        assert_eq!(update(&mut state, 1.7, true, true, true, false), ChargeGate::Open);
        assert_eq!(update(&mut state, 1.8, true, true, false, false), ChargeGate::Block);
        assert_eq!(update(&mut state, 1.9, true, true, true, false), ChargeGate::Open);
    }

    #[test]
    fn config_inherits_overrides_clears_and_capability_filters() {
        let source = r#"{
    "defaults": {
        "abilities": {
            "weapon_charge": {
                "hold_seconds": 1.25,
                "particle_feedback": true
            }
        }
    },
    "modes": [
        {
            "id": "charge",
            "enabled": true,
            "name": "Charge",
            "description": "Charge",
            "loadout": {
                "weapons": [
                    "ak47"
                ]
            }
        },
        {
            "id": "patch",
            "enabled": true,
            "name": "Patch",
            "description": "Patch",
            "abilities": {
                "weapon_charge": {}
            }
        },
        {
            "id": "custom",
            "enabled": true,
            "name": "Custom",
            "description": "Custom",
            "abilities": {
                "weapon_charge": {
                    "hold_seconds": 0.25,
                    "particle_feedback": false
                }
            }
        },
        {
            "id": "off",
            "enabled": true,
            "name": "Off",
            "description": "Off",
            "abilities": {
                "weapon_charge": false
            }
        }
    ]
}"#
        .to_string();
        let config = Config::parse(&source).unwrap();
        assert_eq!(config.modes[0].weapon_charge.as_ref().unwrap().hold_seconds, 1.25);
        assert_eq!(config.modes[1].weapon_charge.as_ref().unwrap().hold_seconds, 1.25);
        assert_eq!(config.modes[2].weapon_charge.as_ref().unwrap().hold_seconds, 0.25);
        assert!(config.modes[0].weapon_charge.as_ref().unwrap().particle_feedback);
        assert!(config.modes[1].weapon_charge.as_ref().unwrap().particle_feedback);
        assert!(!config.modes[2].weapon_charge.as_ref().unwrap().particle_feedback);
        assert_eq!(config.modes[3].weapon_charge, None);
        assert!(Capabilities::default().missing_for(&config.modes[0]).contains(&"weapon_charge"));
        assert!(
            !Capabilities {
                weapon_charge: true,
                ..Capabilities::default()
            }
            .missing_for(&config.modes[0])
            .contains(&"weapon_charge")
        );
        assert!(!Capabilities::default().missing_for(&config.modes[3]).contains(&"weapon_charge"));
        let empty = Config::parse(
            r#"{
    "modes": [
        {
            "id": "charge",
            "enabled": true,
            "name": "Charge",
            "description": "Charge",
            "abilities": {
                "weapon_charge": {}
            }
        }
    ]
}"#,
        )
        .unwrap();
        assert!(empty.modes[0].weapons.is_empty());
        assert_eq!(empty.modes[0].weapon_charge, Some(WeaponChargeSettings::default()));
        assert_eq!(Config::parse(MODE).unwrap().modes[0].weapon_charge, None);
    }

    #[test]
    fn config_validates_charge_and_supports_composed_loadouts() {
        use crate::config::tests::setting;
        use serde_json::json;
        let path = "/modes/0/abilities/weapon_charge";
        for bad in [json!(0), json!(-0.1), json!(10.001), json!("nan"), json!("inf")] {
            assert!(Config::parse(&setting(MODE, path, json!({"hold_seconds":bad}))).is_err());
        }
        assert!(Config::parse(&setting(MODE, path, json!({"hold_seconds":10}))).is_ok());
        let fast_switch = setting(MODE, "/modes/0/loadout", json!({"fast_switch":true}));
        let combined = Config::parse(&setting(&fast_switch, path, json!({}))).unwrap();
        assert!(combined.modes[0].fast_switch);
        assert_eq!(combined.modes[0].weapon_charge, Some(WeaponChargeSettings::default()));
        let single_shot = setting(MODE, "/modes/0/loadout", json!({"ammo":"single_shot"}));
        let combined = Config::parse(&setting(&single_shot, path, json!({}))).unwrap();
        assert_eq!(combined.modes[0].ammo, crate::Ammo::SingleShot);
        assert_eq!(combined.modes[0].weapon_charge, Some(WeaponChargeSettings::default()));
        let weapons = json!(["ak47", "famas", "glock", "revolver", "nova", "awp", "usp_silencer"]);
        let mixed = setting(MODE, "/weapon_groups", json!({"mixed": weapons}));
        let mixed = setting(&mixed, "/modes/0/loadout/weapons", json!("@mixed"));
        let mixed = Config::parse(&setting(&mixed, path, json!({}))).unwrap();
        assert_eq!(
            mixed.modes[0].weapons_candidates().collect::<Vec<_>>(),
            weapons.as_array().unwrap().iter().map(|item| item.as_str().unwrap()).collect::<Vec<_>>()
        );
        for bad in [
            json!({"charge_particle_interval": -0.1}),
            json!({"charge_particle_interval": "nan"}),
            json!({"charge_particle": ""}),
            json!({"charge_particle": "/particles/a.vpcf"}),
            json!({"charge_particle": "particles/../a.vpcf"}),
            json!({"charge_particle": "particles\\a.vpcf"}),
            json!({"charge_particle": "particles/a.vmdl"}),
            json!({"fire_particle": "particles/bad space.vpcf"}),
            json!({"charge_sound_cue": "weapons.ak47"}),
            json!({"charge_sound_cue": "funrounds.tactical."}),
            json!({"charge_sound_cue": "funrounds.tactical.a.b"}),
            json!({"fire_sound_cue": "funrounds.flavor.bad cue"}),
            json!({"charge_sound_cue": true}),
            json!({"fire_particle": true}),
        ] {
            assert!(Config::parse(&setting(MODE, path, bad.clone())).is_err(), "{bad}");
        }
    }

    #[test]
    fn custom_particles_intervals_and_sound_cues_inherit_override_clear_and_collect() {
        let source = r#"{
    "defaults": {
        "abilities": {
            "weapon_charge": {
                "particle_feedback": true,
                "charge_particle": "particles/custom/tesla_charge.vpcf",
                "fire_particle": "particles/custom/tesla_fire.vpcf",
                "charge_particle_interval": 0.0,
                "charge_sound_cue": "funrounds.tactical.tesla_charge",
                "fire_sound_cue": "funrounds.flavor.tesla_fire"
            }
        }
    },
    "modes": [
        { "id": "inherit", "enabled": true, "name": "A", "description": "A" },
        {
            "id": "override",
            "enabled": true,
            "name": "B",
            "description": "B",
            "abilities": {
                "weapon_charge": {
                    "charge_particle": false,
                    "fire_particle": "particles/custom/rail_fire.vpcf",
                    "charge_particle_interval": 0.25,
                    "charge_sound_cue": null,
                    "fire_sound_cue": false
                }
            }
        },
        {
            "id": "stock",
            "enabled": true,
            "name": "C",
            "description": "C",
            "abilities": {
                "weapon_charge": {
                    "charge_particle": "particles/weapons/cs_weapon_fx/weapon_taser_glow.vpcf",
                    "fire_particle": "particles/weapons/cs_weapon_fx/weapon_tracers_taser.vpcf"
                }
            }
        }
    ]
}"#;
        let config = Config::parse(source).unwrap();
        let a = config.modes[0].weapon_charge.as_ref().unwrap();
        assert_eq!(a.charge_particle.as_deref(), Some("particles/custom/tesla_charge.vpcf"));
        assert_eq!(a.fire_particle.as_deref(), Some("particles/custom/tesla_fire.vpcf"));
        assert_eq!(a.charge_particle_interval, 0.0);
        assert_eq!(a.charge_sound_cue.as_deref(), Some("funrounds.tactical.tesla_charge"));
        assert_eq!(a.fire_sound_cue.as_deref(), Some("funrounds.flavor.tesla_fire"));

        let b = config.modes[1].weapon_charge.as_ref().unwrap();
        assert_eq!(b.charge_particle, None);
        assert_eq!(b.fire_particle.as_deref(), Some("particles/custom/rail_fire.vpcf"));
        assert_eq!(b.charge_particle_interval, 0.25);
        assert_eq!(b.charge_sound_cue, None);
        assert_eq!(b.fire_sound_cue, None);

        assert_eq!(
            config.custom_weapon_charge_particles(),
            vec![
                "particles/custom/tesla_charge.vpcf".to_owned(),
                "particles/custom/tesla_fire.vpcf".to_owned(),
                "particles/custom/rail_fire.vpcf".to_owned(),
            ]
        );
    }

    #[test]
    fn firearm_names_are_normalized_and_other_weapons_stay_native() {
        for name in [
            "ak47",
            "weapon_ak47",
            "weapon_deagle",
            "usp_silencer",
            "weapon_famas",
            "weapon_glock",
            "weapon_revolver",
        ] {
            assert!(chargeable_firearm(name), "{name}");
        }
        for name in ["knife", "weapon_taser", "c4", "unknown"] {
            assert!(!chargeable_firearm(name), "{name}");
        }
    }
}
