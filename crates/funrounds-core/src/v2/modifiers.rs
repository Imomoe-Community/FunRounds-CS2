// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::primitives::{FloatNumericMod, IntNumericMod, NullableOverride, NumericBounds, NumericMod, OptionalOverride, evaluate_sampled_numeric};
use crate::{HelmetValue, LifeAttributes, MAX_NATIVE_ARMOR, MAX_SETTLED_HEALTH, RandomDamageSettings, RandomHelmet};
use rand::Rng;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum HelmetPolicyKeyword {
    Random,
    FromArmor,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum HelmetPolicy {
    Fixed(bool),
    Keyword(HelmetPolicyKeyword),
}

impl Default for HelmetPolicy {
    fn default() -> Self {
        Self::Keyword(HelmetPolicyKeyword::FromArmor)
    }
}

impl HelmetPolicy {
    pub const fn to_v1(self) -> HelmetValue {
        match self {
            Self::Fixed(b) => HelmetValue::Fixed(b),
            Self::Keyword(HelmetPolicyKeyword::Random) => HelmetValue::Random(RandomHelmet::Random),
            Self::Keyword(HelmetPolicyKeyword::FromArmor) => HelmetValue::FromArmor,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum HeadshotsMode {
    Normal,
    Only,
    Disabled,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeadshotsSettings {
    pub mode: HeadshotsMode,
    /// Damage multiplier on headshots with knife or taser when `mode == Only` (v1 default `1.5`).
    pub melee_taser_multiplier: f32,
}

impl Default for HeadshotsSettings {
    fn default() -> Self {
        Self {
            mode: HeadshotsMode::Normal,
            melee_taser_multiplier: 1.5,
        }
    }
}

impl From<HeadshotsMode> for HeadshotsSettings {
    fn from(mode: HeadshotsMode) -> Self {
        Self { mode, ..Self::default() }
    }
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
enum HeadshotsInput {
    Keyword(HeadshotsMode),
    OnlyCustom {
        mode: HeadshotsOnlyTag,
        #[serde(default = "default_melee_taser_multiplier")]
        melee_taser_multiplier: f32,
    },
}

#[derive(Clone, Copy, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
enum HeadshotsOnlyTag {
    Only,
}

const fn default_melee_taser_multiplier() -> f32 {
    1.5
}

impl<'de> Deserialize<'de> for HeadshotsSettings {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match HeadshotsInput::deserialize(deserializer)? {
            HeadshotsInput::Keyword(mode) => Ok(Self {
                mode,
                melee_taser_multiplier: 1.5,
            }),
            HeadshotsInput::OnlyCustom {
                mode: HeadshotsOnlyTag::Only,
                melee_taser_multiplier,
            } => Ok(Self {
                mode: HeadshotsMode::Only,
                melee_taser_multiplier,
            }),
        }
    }
}

#[cfg(feature = "schema")]
impl schemars::JsonSchema for HeadshotsSettings {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "V2HeadshotsSettings".into()
    }
    fn schema_id() -> std::borrow::Cow<'static, str> {
        "v2::HeadshotsSettings".into()
    }
    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        HeadshotsInput::json_schema(generator)
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct ModifiersPackInput {
    pub health: Option<IntNumericMod>,
    pub armor: Option<IntNumericMod>,
    pub speed: Option<FloatNumericMod>,
    pub gravity: Option<FloatNumericMod>,
    pub damage_multiplier: Option<FloatNumericMod>,
    pub damage_taken_multiplier: Option<FloatNumericMod>,
    pub crouch_damage_taken_multiplier: Option<FloatNumericMod>,
    pub fall_damage_scale: Option<FloatNumericMod>,
    pub fire_rate: Option<FloatNumericMod>,
    pub recoil_view_scale: Option<FloatNumericMod>,
    pub recoil_impulse_scale: Option<FloatNumericMod>,
    pub body_scale: Option<FloatNumericMod>,
    pub head_scale: Option<FloatNumericMod>,
    pub healing_cap_base_multiple: Option<FloatNumericMod>,
    pub helmet: NullableOverride<HelmetPolicy>,
    pub headshots: Option<HeadshotsSettings>,
    #[cfg_attr(feature = "schema", schemars(range(min = 0, max = 100)))]
    pub helmet_headshot_block_percent: Option<u8>,
    #[cfg_attr(feature = "schema", schemars(range(min = 0.0, max = 32768.0)))]
    pub fixed_outgoing_damage: OptionalOverride<f32>,
    #[serde(default, deserialize_with = "deserialize_weapon_damage_patch")]
    #[cfg_attr(feature = "schema", schemars(with = "Option<BTreeMap<String, f32>>"))]
    pub weapon_damage: WeaponDamagePatch,
    pub random_damage: OptionalOverride<RandomDamageSettings>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum WeaponDamagePatch {
    #[default]
    Unset,
    Clear,
    Merge(BTreeMap<String, f32>),
}

fn deserialize_weapon_damage_patch<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<WeaponDamagePatch, D::Error> {
    match Option::<BTreeMap<String, f32>>::deserialize(deserializer)? {
        None => Ok(WeaponDamagePatch::Clear),
        Some(map) => Ok(WeaponDamagePatch::Merge(map)),
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModifiersLayer {
    pub health: Option<NumericMod<i32>>,
    pub armor: Option<NumericMod<i32>>,
    pub speed: Option<NumericMod<f64>>,
    pub gravity: Option<NumericMod<f64>>,
    pub damage_multiplier: Option<NumericMod<f64>>,
    pub damage_taken_multiplier: Option<NumericMod<f64>>,
    pub crouch_damage_taken_multiplier: Option<NumericMod<f64>>,
    pub fall_damage_scale: Option<NumericMod<f64>>,
    pub fire_rate: Option<NumericMod<f64>>,
    pub recoil_view_scale: Option<NumericMod<f64>>,
    pub recoil_impulse_scale: Option<NumericMod<f64>>,
    pub body_scale: Option<NumericMod<f64>>,
    pub head_scale: Option<NumericMod<f64>>,
    pub healing_cap_base_multiple: Option<NumericMod<f64>>,
    pub helmet: NullableOverride<HelmetPolicy>,
    pub headshots: Option<HeadshotsSettings>,
    pub helmet_headshot_block_percent: Option<u8>,
    pub fixed_outgoing_damage: OptionalOverride<f32>,
    pub weapon_damage: Option<BTreeMap<String, f32>>,
    pub weapon_damage_cleared: bool,
    pub random_damage: OptionalOverride<RandomDamageSettings>,
}

/// Sampled concrete numeric contribution of one layer (`set`, `add`, `add_pct`, `mul`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SampledNumericOp {
    pub set: Option<f64>,
    pub add: Option<f64>,
    pub add_pct: Option<f64>,
    pub mul: Option<f64>,
}

impl SampledNumericOp {
    pub fn from_int(mod_: &NumericMod<i32>, rng: &mut impl Rng) -> Self {
        Self {
            set: mod_.set.as_ref().map(|d| f64::from(d.sample(rng))),
            add: mod_.add,
            add_pct: mod_.add_pct,
            mul: mod_.mul.as_ref().map(|d| d.sample(rng)),
        }
    }

    pub fn from_float(mod_: &NumericMod<f64>, rng: &mut impl Rng) -> Self {
        Self {
            set: mod_.set.as_ref().map(|d| d.sample(rng)),
            add: mod_.add,
            add_pct: mod_.add_pct,
            mul: mod_.mul.as_ref().map(|d| d.sample(rng)),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedModifiers {
    pub health: i32,
    pub armor: i32,
    pub helmet: bool,
    pub speed: f32,
    pub gravity: f32,
    pub damage_multiplier: f32,
    pub damage_taken_multiplier: f32,
    pub crouch_damage_taken_multiplier: f32,
    pub fall_damage_scale: Option<f32>,
    pub fire_rate: f64,
    pub recoil_view_scale: Option<f32>,
    pub recoil_impulse_scale: Option<f32>,
    pub body_scale: Option<f32>,
    pub head_scale: Option<f32>,
    pub healing_cap_base_multiple: f32,
    pub headshots: HeadshotsSettings,
    pub helmet_headshot_block_percent: u8,
    pub fixed_outgoing_damage: Option<f32>,
    pub weapon_damage: BTreeMap<String, f32>,
    pub random_damage: Option<RandomDamageSettings>,
}

impl Default for ResolvedModifiers {
    fn default() -> Self {
        Self {
            health: 100,
            armor: 0,
            helmet: false,
            speed: 1.0,
            gravity: 1.0,
            damage_multiplier: 1.0,
            damage_taken_multiplier: 1.0,
            crouch_damage_taken_multiplier: 1.0,
            fall_damage_scale: None,
            fire_rate: 1.0,
            recoil_view_scale: None,
            recoil_impulse_scale: None,
            body_scale: None,
            head_scale: None,
            healing_cap_base_multiple: 1.0,
            headshots: HeadshotsSettings::default(),
            helmet_headshot_block_percent: 0,
            fixed_outgoing_damage: None,
            weapon_damage: BTreeMap::new(),
            random_damage: None,
        }
    }
}

pub const HEALTH_BOUNDS: NumericBounds = NumericBounds {
    default_base: 100.0,
    min: Some(1.0),
    max: Some(MAX_SETTLED_HEALTH as f64),
    open_positive_floor: None,
};
pub const ARMOR_BOUNDS: NumericBounds = NumericBounds {
    default_base: 0.0,
    min: Some(0.0),
    max: Some(MAX_NATIVE_ARMOR as f64),
    open_positive_floor: None,
};
pub const MOVEMENT_BOUNDS: NumericBounds = NumericBounds {
    default_base: 1.0,
    min: Some(0.0),
    max: Some(10.0),
    open_positive_floor: None,
};
pub const DAMAGE_MULT_BOUNDS: NumericBounds = NumericBounds {
    default_base: 1.0,
    min: Some(-1e30),
    max: Some(1e30),
    open_positive_floor: None,
};
pub const DAMAGE_TAKEN_BOUNDS: NumericBounds = NumericBounds {
    default_base: 1.0,
    min: Some(0.0),
    max: Some(100.0),
    open_positive_floor: None,
};
pub const FALL_DAMAGE_BOUNDS: NumericBounds = NumericBounds {
    default_base: 1.0,
    min: Some(0.0),
    max: Some(f32::MAX as f64),
    open_positive_floor: None,
};
pub const FIRE_RATE_BOUNDS: NumericBounds = NumericBounds {
    default_base: 1.0,
    min: None,
    max: None,
    // Preserve arbitrarily small positive values (e.g. 1e-7); only clamp nonpositive results.
    open_positive_floor: Some(1e-6),
};
pub const RECOIL_VIEW_BOUNDS: NumericBounds = NumericBounds {
    default_base: 1.0,
    min: Some(0.0),
    max: Some(f32::MAX as f64),
    open_positive_floor: None,
};
pub const RECOIL_IMPULSE_BOUNDS: NumericBounds = NumericBounds {
    default_base: 1.0,
    min: Some(-(f32::MAX as f64)),
    max: Some(f32::MAX as f64),
    open_positive_floor: None,
};
pub const BODY_HEAD_SCALE_BOUNDS: NumericBounds = NumericBounds {
    default_base: 1.0,
    min: Some(0.05),
    max: Some(10.0),
    open_positive_floor: None,
};
pub const HEALING_CAP_BOUNDS: NumericBounds = NumericBounds {
    default_base: 1.0,
    min: None,
    max: Some(f32::MAX as f64),
    open_positive_floor: Some(1e-6),
};

fn validate_numeric_mod_f64(
    mod_: &NumericMod<f64>,
    name: &str,
    min_set_mul: Option<f64>,
    max_set_mul: Option<f64>,
    strictly_positive_set_mul: bool,
) -> Result<(), String> {
    if let Some(set) = &mod_.set {
        set.validate(&format!("{name}.set"), min_set_mul, max_set_mul, strictly_positive_set_mul)?;
    }
    if let Some(add) = mod_.add
        && !add.is_finite()
    {
        return Err(format!("{name}.add must be finite"));
    }
    if let Some(add_pct) = mod_.add_pct
        && !add_pct.is_finite()
    {
        return Err(format!("{name}.add_pct must be finite"));
    }
    if let Some(mul) = &mod_.mul {
        mul.validate(
            &format!("{name}.mul"),
            if strictly_positive_set_mul { None } else { min_set_mul },
            max_set_mul,
            strictly_positive_set_mul,
        )?;
    }
    Ok(())
}

impl ModifiersPackInput {
    pub fn resolve(self, owner: &str) -> Result<ModifiersLayer, String> {
        let mut layer = ModifiersLayer::default();
        if let Some(IntNumericMod(m)) = self.health {
            if let Some(set) = &m.set {
                set.validate(&format!("{owner}.modifiers.health.set"), 1, MAX_SETTLED_HEALTH)?;
            }
            if m.add.is_some_and(|v| !v.is_finite()) || m.add_pct.is_some_and(|v| !v.is_finite()) {
                return Err(format!("{owner}.modifiers.health add/add_pct must be finite"));
            }
            if let Some(mul) = &m.mul {
                mul.validate(&format!("{owner}.modifiers.health.mul"), Some(0.0), None, false)?;
            }
            layer.health = Some(m);
        }
        if let Some(IntNumericMod(m)) = self.armor {
            if let Some(set) = &m.set {
                set.validate(&format!("{owner}.modifiers.armor.set"), 0, MAX_NATIVE_ARMOR)?;
            }
            if m.add.is_some_and(|v| !v.is_finite()) || m.add_pct.is_some_and(|v| !v.is_finite()) {
                return Err(format!("{owner}.modifiers.armor add/add_pct must be finite"));
            }
            if let Some(mul) = &m.mul {
                mul.validate(&format!("{owner}.modifiers.armor.mul"), Some(0.0), None, false)?;
            }
            layer.armor = Some(m);
        }
        if let Some(FloatNumericMod(m)) = self.speed {
            validate_numeric_mod_f64(&m, &format!("{owner}.modifiers.speed"), Some(0.0), Some(10.0), false)?;
            layer.speed = Some(m);
        }
        if let Some(FloatNumericMod(m)) = self.gravity {
            validate_numeric_mod_f64(&m, &format!("{owner}.modifiers.gravity"), Some(0.0), Some(10.0), false)?;
            layer.gravity = Some(m);
        }
        if let Some(FloatNumericMod(m)) = self.damage_multiplier {
            validate_numeric_mod_f64(&m, &format!("{owner}.modifiers.damage_multiplier"), Some(-1e30), Some(1e30), false)?;
            layer.damage_multiplier = Some(m);
        }
        if let Some(FloatNumericMod(m)) = self.damage_taken_multiplier {
            validate_numeric_mod_f64(&m, &format!("{owner}.modifiers.damage_taken_multiplier"), Some(0.0), Some(100.0), false)?;
            layer.damage_taken_multiplier = Some(m);
        }
        if let Some(FloatNumericMod(m)) = self.crouch_damage_taken_multiplier {
            validate_numeric_mod_f64(
                &m,
                &format!("{owner}.modifiers.crouch_damage_taken_multiplier"),
                Some(0.0),
                Some(100.0),
                false,
            )?;
            layer.crouch_damage_taken_multiplier = Some(m);
        }
        if let Some(FloatNumericMod(m)) = self.fall_damage_scale {
            validate_numeric_mod_f64(
                &m,
                &format!("{owner}.modifiers.fall_damage_scale"),
                Some(0.0),
                Some(f32::MAX as f64),
                false,
            )?;
            layer.fall_damage_scale = Some(m);
        }
        if let Some(FloatNumericMod(m)) = self.fire_rate {
            validate_numeric_mod_f64(&m, &format!("{owner}.modifiers.fire_rate"), None, None, true)?;
            layer.fire_rate = Some(m);
        }
        if let Some(FloatNumericMod(m)) = self.recoil_view_scale {
            validate_numeric_mod_f64(
                &m,
                &format!("{owner}.modifiers.recoil_view_scale"),
                Some(0.0),
                Some(f32::MAX as f64),
                false,
            )?;
            layer.recoil_view_scale = Some(m);
        }
        if let Some(FloatNumericMod(m)) = self.recoil_impulse_scale {
            validate_numeric_mod_f64(
                &m,
                &format!("{owner}.modifiers.recoil_impulse_scale"),
                Some(-(f32::MAX as f64)),
                Some(f32::MAX as f64),
                false,
            )?;
            layer.recoil_impulse_scale = Some(m);
        }
        if let Some(FloatNumericMod(m)) = self.body_scale {
            validate_numeric_mod_f64(&m, &format!("{owner}.modifiers.body_scale"), Some(0.05), Some(10.0), true)?;
            layer.body_scale = Some(m);
        }
        if let Some(FloatNumericMod(m)) = self.head_scale {
            validate_numeric_mod_f64(&m, &format!("{owner}.modifiers.head_scale"), Some(0.05), Some(10.0), true)?;
            layer.head_scale = Some(m);
        }
        if let Some(FloatNumericMod(m)) = self.healing_cap_base_multiple {
            validate_numeric_mod_f64(
                &m,
                &format!("{owner}.modifiers.healing_cap_base_multiple"),
                None,
                Some(f32::MAX as f64),
                true,
            )?;
            layer.healing_cap_base_multiple = Some(m);
        }
        if let Some(pct) = self.helmet_headshot_block_percent
            && pct > 100
        {
            return Err(format!("{owner}.modifiers.helmet_headshot_block_percent must be in 0..=100"));
        }
        if let Some(headshots) = self.headshots
            && (!headshots.melee_taser_multiplier.is_finite() || headshots.melee_taser_multiplier <= 0.0)
        {
            return Err(format!("{owner}.modifiers.headshots.melee_taser_multiplier must be finite and > 0"));
        }
        if let OptionalOverride::Value(dmg) = self.fixed_outgoing_damage
            && (!dmg.is_finite() || !(0.0..=32768.0).contains(&dmg))
        {
            return Err(format!("{owner}.modifiers.fixed_outgoing_damage must be in [0, 32768]"));
        }
        if let WeaponDamagePatch::Merge(ref map) = self.weapon_damage {
            for (id, value) in map {
                if let Some(bare) = id.strip_prefix("weapon_") {
                    return Err(format!("{owner}.modifiers.weapon_damage.{id}: use '{bare}'"));
                }
                if crate::item_classname(id).is_none() {
                    return Err(format!("{owner}.modifiers.weapon_damage.{id}: unknown weapon ID"));
                }
                if !value.is_finite() {
                    return Err(format!("{owner}.modifiers.weapon_damage.{id}: multiplier must be finite"));
                }
            }
        }
        if let OptionalOverride::Value(ref random) = self.random_damage {
            random.validate().map_err(|e| format!("{owner}.modifiers.random_damage: {e}"))?;
        }

        layer.helmet = self.helmet;
        layer.headshots = self.headshots;
        layer.helmet_headshot_block_percent = self.helmet_headshot_block_percent;
        layer.fixed_outgoing_damage = self.fixed_outgoing_damage;
        match self.weapon_damage {
            WeaponDamagePatch::Unset => {}
            WeaponDamagePatch::Clear => {
                layer.weapon_damage = None;
                layer.weapon_damage_cleared = true;
            }
            WeaponDamagePatch::Merge(map) => {
                layer.weapon_damage = Some(map);
            }
        }
        layer.random_damage = self.random_damage;
        Ok(layer)
    }
}

impl ResolvedModifiers {
    /// Evaluate a stack of resolved modifier layers ordered from lowest to highest priority.
    pub fn evaluate<'a>(layers: impl IntoIterator<Item = &'a ModifiersLayer>, rng: &mut impl Rng) -> Self {
        let collected: Vec<&ModifiersLayer> = layers.into_iter().collect();
        fn eval_int(
            collected: &[&ModifiersLayer],
            pick: fn(&ModifiersLayer) -> Option<&NumericMod<i32>>,
            bounds: NumericBounds,
            rng: &mut impl Rng,
        ) -> i32 {
            let ops = collected.iter().filter_map(|layer| {
                let m = pick(layer)?;
                let op = SampledNumericOp::from_int(m, rng);
                Some((op.set, op.add, op.add_pct, op.mul))
            });
            evaluate_sampled_numeric(ops, bounds).round() as i32
        }
        fn eval_f64(
            collected: &[&ModifiersLayer],
            pick: fn(&ModifiersLayer) -> Option<&NumericMod<f64>>,
            bounds: NumericBounds,
            rng: &mut impl Rng,
        ) -> (bool, f64) {
            let mut present = false;
            let ops = collected.iter().filter_map(|layer| {
                let m = pick(layer)?;
                present = true;
                let op = SampledNumericOp::from_float(m, rng);
                Some((op.set, op.add, op.add_pct, op.mul))
            });
            let val = evaluate_sampled_numeric(ops, bounds);
            (present, val)
        }

        let health = eval_int(&collected, |l| l.health.as_ref(), HEALTH_BOUNDS, rng);
        let armor = eval_int(&collected, |l| l.armor.as_ref(), ARMOR_BOUNDS, rng);
        let speed = eval_f64(&collected, |l| l.speed.as_ref(), MOVEMENT_BOUNDS, rng).1 as f32;
        let gravity = eval_f64(&collected, |l| l.gravity.as_ref(), MOVEMENT_BOUNDS, rng).1 as f32;
        let damage_multiplier = eval_f64(&collected, |l| l.damage_multiplier.as_ref(), DAMAGE_MULT_BOUNDS, rng).1 as f32;
        let damage_taken_multiplier = eval_f64(&collected, |l| l.damage_taken_multiplier.as_ref(), DAMAGE_TAKEN_BOUNDS, rng).1 as f32;
        let crouch_damage_taken_multiplier = eval_f64(&collected, |l| l.crouch_damage_taken_multiplier.as_ref(), DAMAGE_TAKEN_BOUNDS, rng).1 as f32;
        let (has_fall, fall) = eval_f64(&collected, |l| l.fall_damage_scale.as_ref(), FALL_DAMAGE_BOUNDS, rng);
        let fire_rate = eval_f64(&collected, |l| l.fire_rate.as_ref(), FIRE_RATE_BOUNDS, rng).1;
        let (has_rv, rv) = eval_f64(&collected, |l| l.recoil_view_scale.as_ref(), RECOIL_VIEW_BOUNDS, rng);
        let (has_ri, ri) = eval_f64(&collected, |l| l.recoil_impulse_scale.as_ref(), RECOIL_IMPULSE_BOUNDS, rng);
        let (has_body, body) = eval_f64(&collected, |l| l.body_scale.as_ref(), BODY_HEAD_SCALE_BOUNDS, rng);
        let (has_head, head) = eval_f64(&collected, |l| l.head_scale.as_ref(), BODY_HEAD_SCALE_BOUNDS, rng);
        let healing_cap_base_multiple = eval_f64(&collected, |l| l.healing_cap_base_multiple.as_ref(), HEALING_CAP_BOUNDS, rng).1 as f32;

        let mut helmet_policy = HelmetPolicy::default();
        let mut headshots = HeadshotsSettings::default();
        let mut helmet_headshot_block_percent = 0u8;
        let mut fixed_outgoing_damage: Option<f32> = None;
        let mut weapon_damage = BTreeMap::new();
        let mut random_damage: Option<RandomDamageSettings> = None;

        for layer in &collected {
            match layer.helmet {
                NullableOverride::Unset => {}
                NullableOverride::Clear => helmet_policy = HelmetPolicy::default(),
                NullableOverride::Value(p) => helmet_policy = p,
            }
            if let Some(hs) = layer.headshots {
                headshots = hs;
            }
            if let Some(pct) = layer.helmet_headshot_block_percent {
                helmet_headshot_block_percent = pct;
            }
            match layer.fixed_outgoing_damage {
                OptionalOverride::Unset => {}
                OptionalOverride::Clear => fixed_outgoing_damage = None,
                OptionalOverride::Value(v) => {
                    fixed_outgoing_damage = Some(fixed_outgoing_damage.map_or(v, |prev| prev.min(v)));
                }
            }
            if layer.weapon_damage_cleared {
                weapon_damage.clear();
            }
            if let Some(ref map) = layer.weapon_damage {
                weapon_damage.extend(map.iter().map(|(k, v)| (k.clone(), *v)));
            }
            match &layer.random_damage {
                OptionalOverride::Unset => {}
                OptionalOverride::Clear => random_damage = None,
                OptionalOverride::Value(r) => random_damage = Some(r.clone()),
            }
        }

        let helmet = LifeAttributes::sample(
            crate::AttributeValue::Fixed(health),
            crate::AttributeValue::Fixed(armor),
            helmet_policy.to_v1(),
            rng,
        )
        .helmet;

        Self {
            health,
            armor,
            helmet,
            speed,
            gravity,
            damage_multiplier,
            damage_taken_multiplier,
            crouch_damage_taken_multiplier,
            fall_damage_scale: has_fall.then_some(fall as f32),
            fire_rate,
            recoil_view_scale: has_rv.then_some(rv as f32),
            recoil_impulse_scale: has_ri.then_some(ri as f32),
            body_scale: has_body.then_some(body as f32),
            head_scale: has_head.then_some(head as f32),
            healing_cap_base_multiple,
            headshots,
            helmet_headshot_block_percent,
            fixed_outgoing_damage,
            weapon_damage,
            random_damage,
        }
    }
}
