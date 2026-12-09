// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use rand::{Rng, RngExt};
use serde::{
    Deserialize,
    de::{self, value},
};
use std::marker::PhantomData;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OptionalOverride<T> {
    #[default]
    Unset,
    Clear,
    Value(T),
}

impl<T> OptionalOverride<T> {
    pub fn apply(self, inherited: Option<T>) -> Option<T> {
        match self {
            Self::Unset => inherited,
            Self::Clear => None,
            Self::Value(value) => Some(value),
        }
    }

    pub fn is_unset(&self) -> bool {
        matches!(self, Self::Unset)
    }

    pub fn as_ref(&self) -> OptionalOverride<&T> {
        match self {
            Self::Unset => OptionalOverride::Unset,
            Self::Clear => OptionalOverride::Clear,
            Self::Value(v) => OptionalOverride::Value(v),
        }
    }

    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> OptionalOverride<U> {
        match self {
            Self::Unset => OptionalOverride::Unset,
            Self::Clear => OptionalOverride::Clear,
            Self::Value(v) => OptionalOverride::Value(f(v)),
        }
    }

    pub fn try_map<U>(self, f: impl FnOnce(T) -> Result<U, String>) -> Result<OptionalOverride<U>, String> {
        match self {
            Self::Unset => Ok(OptionalOverride::Unset),
            Self::Clear => Ok(OptionalOverride::Clear),
            Self::Value(v) => f(v).map(OptionalOverride::Value),
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for OptionalOverride<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>> de::Visitor<'de> for Visitor<T> {
            type Value = OptionalOverride<T>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a setting value, false, or null")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(OptionalOverride::Clear)
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<Self::Value, E> {
                if v {
                    Err(E::custom("only false or null clears this setting"))
                } else {
                    Ok(OptionalOverride::Clear)
                }
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
                T::deserialize(value::I64Deserializer::new(v)).map(OptionalOverride::Value)
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
                T::deserialize(value::U64Deserializer::new(v)).map(OptionalOverride::Value)
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Self::Value, E> {
                T::deserialize(value::F64Deserializer::new(v)).map(OptionalOverride::Value)
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                T::deserialize(value::StrDeserializer::new(v)).map(OptionalOverride::Value)
            }
            fn visit_map<A: de::MapAccess<'de>>(self, v: A) -> Result<Self::Value, A::Error> {
                T::deserialize(value::MapAccessDeserializer::new(v)).map(OptionalOverride::Value)
            }
            fn visit_seq<A: de::SeqAccess<'de>>(self, v: A) -> Result<Self::Value, A::Error> {
                T::deserialize(value::SeqAccessDeserializer::new(v)).map(OptionalOverride::Value)
            }
        }
        deserializer.deserialize_any(Visitor(PhantomData))
    }
}

#[cfg(feature = "schema")]
impl<T: schemars::JsonSchema> schemars::JsonSchema for OptionalOverride<T> {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        format!("V2{}OrClear", T::schema_name()).into()
    }
    fn schema_id() -> std::borrow::Cow<'static, str> {
        format!("V2{}OrClear", T::schema_id()).into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "anyOf": [generator.subschema_for::<T>(), { "const": false }, { "type": "null" }]
        })
    }
}

/// Layer-level override where ONLY `null` clears inherited state and booleans pass through to `T`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NullableOverride<T> {
    #[default]
    Unset,
    Clear,
    Value(T),
}

impl<T> NullableOverride<T> {
    pub fn apply(self, inherited: Option<T>) -> Option<T> {
        match self {
            Self::Unset => inherited,
            Self::Clear => None,
            Self::Value(value) => Some(value),
        }
    }

    pub fn is_unset(&self) -> bool {
        matches!(self, Self::Unset)
    }

    pub fn as_ref(&self) -> NullableOverride<&T> {
        match self {
            Self::Unset => NullableOverride::Unset,
            Self::Clear => NullableOverride::Clear,
            Self::Value(v) => NullableOverride::Value(v),
        }
    }

    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> NullableOverride<U> {
        match self {
            Self::Unset => NullableOverride::Unset,
            Self::Clear => NullableOverride::Clear,
            Self::Value(v) => NullableOverride::Value(f(v)),
        }
    }

    pub fn try_map<U>(self, f: impl FnOnce(T) -> Result<U, String>) -> Result<NullableOverride<U>, String> {
        match self {
            Self::Unset => Ok(NullableOverride::Unset),
            Self::Clear => Ok(NullableOverride::Clear),
            Self::Value(v) => f(v).map(NullableOverride::Value),
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for NullableOverride<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>> de::Visitor<'de> for Visitor<T> {
            type Value = NullableOverride<T>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a setting value or null")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(NullableOverride::Clear)
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<Self::Value, E> {
                T::deserialize(value::BoolDeserializer::new(v)).map(NullableOverride::Value)
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
                T::deserialize(value::I64Deserializer::new(v)).map(NullableOverride::Value)
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
                T::deserialize(value::U64Deserializer::new(v)).map(NullableOverride::Value)
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Self::Value, E> {
                T::deserialize(value::F64Deserializer::new(v)).map(NullableOverride::Value)
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                T::deserialize(value::StrDeserializer::new(v)).map(NullableOverride::Value)
            }
            fn visit_map<A: de::MapAccess<'de>>(self, v: A) -> Result<Self::Value, A::Error> {
                T::deserialize(value::MapAccessDeserializer::new(v)).map(NullableOverride::Value)
            }
            fn visit_seq<A: de::SeqAccess<'de>>(self, v: A) -> Result<Self::Value, A::Error> {
                T::deserialize(value::SeqAccessDeserializer::new(v)).map(NullableOverride::Value)
            }
        }
        deserializer.deserialize_any(Visitor(PhantomData))
    }
}

#[cfg(feature = "schema")]
impl<T: schemars::JsonSchema> schemars::JsonSchema for NullableOverride<T> {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        format!("V2{}OrNull", T::schema_name()).into()
    }
    fn schema_id() -> std::borrow::Cow<'static, str> {
        format!("V2{}OrNull", T::schema_id()).into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "anyOf": [generator.subschema_for::<T>(), { "type": "null" }]
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BoolOrStruct<T> {
    #[default]
    Unset,
    Clear,
    Value(T),
}

impl<T> BoolOrStruct<T> {
    pub fn apply(self, inherited: Option<T>) -> Option<T> {
        match self {
            Self::Unset => inherited,
            Self::Clear => None,
            Self::Value(v) => Some(v),
        }
    }

    pub fn is_unset(&self) -> bool {
        matches!(self, Self::Unset)
    }

    pub fn as_option(&self) -> Option<&T> {
        match self {
            Self::Value(v) => Some(v),
            Self::Unset | Self::Clear => None,
        }
    }
}

impl<'de, T: Default + Deserialize<'de>> Deserialize<'de> for BoolOrStruct<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor<T>(PhantomData<T>);
        impl<'de, T: Default + Deserialize<'de>> de::Visitor<'de> for Visitor<T> {
            type Value = BoolOrStruct<T>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("true, false, null, or a settings object")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(BoolOrStruct::Clear)
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<Self::Value, E> {
                if v {
                    Ok(BoolOrStruct::Value(T::default()))
                } else {
                    Ok(BoolOrStruct::Clear)
                }
            }
            fn visit_map<A: de::MapAccess<'de>>(self, v: A) -> Result<Self::Value, A::Error> {
                T::deserialize(value::MapAccessDeserializer::new(v)).map(BoolOrStruct::Value)
            }
        }
        deserializer.deserialize_any(Visitor(PhantomData))
    }
}

#[cfg(feature = "schema")]
impl<T: schemars::JsonSchema> schemars::JsonSchema for BoolOrStruct<T> {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        format!("V2{}OrBool", T::schema_name()).into()
    }
    fn schema_id() -> std::borrow::Cow<'static, str> {
        format!("V2{}OrBool", T::schema_id()).into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "anyOf": [generator.subschema_for::<T>(), { "type": "boolean" }, { "type": "null" }]
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawRange<T> {
    pub min: T,
    pub max: T,
    pub integer: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WeightedDrawEntry<T> {
    pub weight: u32,
    pub outcome: DrawOutcome<T>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DrawOutcome<T> {
    Fixed(T),
    Range(DrawRange<T>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum DrawValue<T> {
    Fixed(T),
    Range(DrawRange<T>),
    Weighted(Vec<WeightedDrawEntry<T>>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum DrawPiece {
    Point(f64),
    Continuous(f64, f64),
    IntegerRange(i64, i64),
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
struct DrawRangeInput<T> {
    min: T,
    max: T,
    #[serde(default)]
    integer: bool,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged, deny_unknown_fields)]
enum WeightedEntryInput<T> {
    Fixed {
        value: T,
        #[serde(default = "default_draw_weight")]
        weight: u32,
    },
    Range {
        min: T,
        max: T,
        #[serde(default)]
        integer: bool,
        #[serde(default = "default_draw_weight")]
        weight: u32,
    },
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
enum DrawValueInput<T> {
    Fixed(T),
    Range(DrawRangeInput<T>),
    Weighted(Vec<WeightedEntryInput<T>>),
}

const fn default_draw_weight() -> u32 {
    1
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for DrawValue<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match DrawValueInput::<T>::deserialize(deserializer)? {
            DrawValueInput::Fixed(value) => Ok(Self::Fixed(value)),
            DrawValueInput::Range(DrawRangeInput { min, max, integer }) => Ok(Self::Range(DrawRange { min, max, integer })),
            DrawValueInput::Weighted(entries) => Ok(Self::Weighted(
                entries
                    .into_iter()
                    .map(|entry| match entry {
                        WeightedEntryInput::Fixed { value, weight } => WeightedDrawEntry {
                            weight,
                            outcome: DrawOutcome::Fixed(value),
                        },
                        WeightedEntryInput::Range { min, max, integer, weight } => WeightedDrawEntry {
                            weight,
                            outcome: DrawOutcome::Range(DrawRange { min, max, integer }),
                        },
                    })
                    .collect(),
            )),
        }
    }
}

#[cfg(feature = "schema")]
impl<T: schemars::JsonSchema> schemars::JsonSchema for DrawValue<T> {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        format!("DrawValueOf{}", T::schema_name()).into()
    }
    fn schema_id() -> std::borrow::Cow<'static, str> {
        format!("v2::DrawValue<{}>", T::schema_id()).into()
    }
    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        DrawValueInput::<T>::json_schema(generator)
    }
}

impl<T: Copy> DrawValue<T> {
    pub fn as_fixed(&self) -> Option<T> {
        match self {
            Self::Fixed(value) => Some(*value),
            Self::Range(_) | Self::Weighted(_) => None,
        }
    }
}

impl DrawValue<f64> {
    pub fn validate(&self, name: &str, min_bound: Option<f64>, max_bound: Option<f64>, positive_only: bool) -> Result<(), String> {
        let check = |value: f64| -> Result<(), String> {
            if !value.is_finite() {
                return Err(format!("{name}: value must be finite"));
            }
            if positive_only && value <= 0.0 {
                return Err(format!("{name}: value must be strictly positive"));
            }
            if min_bound.is_some_and(|lo| value < lo) || max_bound.is_some_and(|hi| value > hi) {
                return Err(format!("{name}: value {value} is out of allowed bounds"));
            }
            Ok(())
        };
        let check_range = |r: DrawRange<f64>| -> Result<(), String> {
            check(r.min)?;
            check(r.max)?;
            if r.min > r.max {
                return Err(format!("{name}: min ({}) must not exceed max ({})", r.min, r.max));
            }
            if !(r.max - r.min).is_finite() {
                return Err(format!("{name}: range width (max - min) overflows finite bounds"));
            }
            if r.integer && (r.min.fract() != 0.0 || r.max.fract() != 0.0 || r.max > i64::MAX as f64 || r.min < i64::MIN as f64) {
                return Err(format!("{name}: integer range endpoints must be representable whole integers"));
            }
            Ok(())
        };
        match self {
            Self::Fixed(v) => check(*v),
            Self::Range(r) => check_range(*r),
            Self::Weighted(entries) => {
                if entries.is_empty() || !entries.iter().any(|e| e.weight > 0) {
                    return Err(format!("{name}: weighted list must be non-empty with positive total weight"));
                }
                for entry in entries {
                    match entry.outcome {
                        DrawOutcome::Fixed(v) => check(v)?,
                        DrawOutcome::Range(r) => check_range(r)?,
                    }
                }
                Ok(())
            }
        }
    }

    /// Keep gaps between weighted outcomes and between integers unreachable.
    pub(super) fn pieces(&self) -> Vec<DrawPiece> {
        fn piece(outcome: DrawOutcome<f64>) -> DrawPiece {
            match outcome {
                DrawOutcome::Fixed(value) => DrawPiece::Point(value),
                DrawOutcome::Range(range) if range.min == range.max => DrawPiece::Point(range.min),
                DrawOutcome::Range(range) if range.integer => {
                    let lo = range.min.ceil() as i64;
                    let hi = range.max.floor() as i64;
                    if lo == hi {
                        DrawPiece::Point(lo as f64)
                    } else {
                        DrawPiece::IntegerRange(lo, hi)
                    }
                }
                DrawOutcome::Range(range) => DrawPiece::Continuous(range.min, range.max),
            }
        }

        match self {
            Self::Fixed(value) => vec![DrawPiece::Point(*value)],
            Self::Range(range) => vec![piece(DrawOutcome::Range(*range))],
            Self::Weighted(entries) => entries
                .iter()
                .filter(|entry| entry.weight > 0)
                .map(|entry| piece(entry.outcome))
                .collect(),
        }
    }

    pub fn sample(&self, rng: &mut impl Rng) -> f64 {
        fn sample_outcome(outcome: DrawOutcome<f64>, rng: &mut impl Rng) -> f64 {
            match outcome {
                DrawOutcome::Fixed(v) => v,
                DrawOutcome::Range(r) => {
                    if r.min == r.max {
                        r.min
                    } else if r.integer {
                        rng.random_range((r.min as i64)..=(r.max as i64)) as f64
                    } else {
                        rng.random_range(r.min..=r.max)
                    }
                }
            }
        }
        match self {
            Self::Fixed(v) => *v,
            Self::Range(r) => sample_outcome(DrawOutcome::Range(*r), rng),
            Self::Weighted(entries) => {
                let total: u64 = entries.iter().map(|e| u64::from(e.weight)).sum();
                let mut roll = rng.random_range(0..total);
                let picked = entries
                    .iter()
                    .find(|e| {
                        let w = u64::from(e.weight);
                        if roll < w {
                            true
                        } else {
                            roll -= w;
                            false
                        }
                    })
                    .expect("weighted draw has positive total weight");
                sample_outcome(picked.outcome, rng)
            }
        }
    }
}

impl DrawValue<f32> {
    pub fn validate(&self, name: &str, min_bound: Option<f32>, max_bound: Option<f32>, positive_only: bool) -> Result<(), String> {
        let widened = self.to_f64();
        widened.validate(name, min_bound.map(f64::from), max_bound.map(f64::from), positive_only)
    }

    pub fn sample(&self, rng: &mut impl Rng) -> f32 {
        self.to_f64().sample(rng) as f32
    }

    pub fn to_f64(&self) -> DrawValue<f64> {
        let map_range = |r: DrawRange<f32>| DrawRange {
            min: f64::from(r.min),
            max: f64::from(r.max),
            integer: r.integer,
        };
        match self {
            Self::Fixed(v) => DrawValue::Fixed(f64::from(*v)),
            Self::Range(r) => DrawValue::Range(map_range(*r)),
            Self::Weighted(entries) => DrawValue::Weighted(
                entries
                    .iter()
                    .map(|e| WeightedDrawEntry {
                        weight: e.weight,
                        outcome: match e.outcome {
                            DrawOutcome::Fixed(v) => DrawOutcome::Fixed(f64::from(v)),
                            DrawOutcome::Range(r) => DrawOutcome::Range(map_range(r)),
                        },
                    })
                    .collect(),
            ),
        }
    }
}

impl DrawValue<i32> {
    pub fn validate(&self, name: &str, min_bound: i32, max_bound: i32) -> Result<(), String> {
        let check = |value: i32| -> Result<(), String> {
            if value < min_bound || value > max_bound {
                return Err(format!("{name}: {value} must be in {min_bound}..={max_bound}"));
            }
            Ok(())
        };
        let check_range = |r: DrawRange<i32>| -> Result<(), String> {
            check(r.min)?;
            check(r.max)?;
            if r.min > r.max {
                return Err(format!("{name}: min ({}) must not exceed max ({})", r.min, r.max));
            }
            Ok(())
        };
        match self {
            Self::Fixed(v) => check(*v),
            Self::Range(r) => check_range(*r),
            Self::Weighted(entries) => {
                if entries.is_empty() || !entries.iter().any(|e| e.weight > 0) {
                    return Err(format!("{name}: weighted list must be non-empty with positive total weight"));
                }
                for entry in entries {
                    match entry.outcome {
                        DrawOutcome::Fixed(v) => check(v)?,
                        DrawOutcome::Range(r) => check_range(r)?,
                    }
                }
                Ok(())
            }
        }
    }

    pub fn sample(&self, rng: &mut impl Rng) -> i32 {
        fn sample_outcome(outcome: DrawOutcome<i32>, rng: &mut impl Rng) -> i32 {
            match outcome {
                DrawOutcome::Fixed(v) => v,
                DrawOutcome::Range(r) => {
                    if r.min == r.max {
                        r.min
                    } else {
                        rng.random_range(r.min..=r.max)
                    }
                }
            }
        }
        match self {
            Self::Fixed(v) => *v,
            Self::Range(r) => sample_outcome(DrawOutcome::Range(*r), rng),
            Self::Weighted(entries) => {
                let total: u64 = entries.iter().map(|e| u64::from(e.weight)).sum();
                let mut roll = rng.random_range(0..total);
                let picked = entries
                    .iter()
                    .find(|e| {
                        let w = u64::from(e.weight);
                        if roll < w {
                            true
                        } else {
                            roll -= w;
                            false
                        }
                    })
                    .expect("weighted draw has positive total weight");
                sample_outcome(picked.outcome, rng)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct NumericMod<T> {
    pub set: Option<DrawValue<T>>,
    pub add: Option<f64>,
    pub add_pct: Option<f64>,
    pub mul: Option<DrawValue<f64>>,
}

impl<T> Default for NumericMod<T> {
    fn default() -> Self {
        Self {
            set: None,
            add: None,
            add_pct: None,
            mul: None,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
struct NumericModObject<T> {
    set: Option<DrawValue<T>>,
    add: Option<f64>,
    add_pct: Option<f64>,
    mul: Option<DrawValue<f64>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IntNumericMod(pub NumericMod<i32>);

impl<'de> Deserialize<'de> for IntNumericMod {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Input {
            Object(NumericModObject<i32>),
            Shorthand(DrawValue<i32>),
        }
        match Input::deserialize(deserializer)? {
            Input::Object(obj) => Ok(Self(NumericMod {
                set: obj.set,
                add: obj.add,
                add_pct: obj.add_pct,
                mul: obj.mul,
            })),
            Input::Shorthand(set) => Ok(Self(NumericMod {
                set: Some(set),
                ..NumericMod::default()
            })),
        }
    }
}

#[cfg(feature = "schema")]
impl schemars::JsonSchema for IntNumericMod {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "IntNumericMod".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "anyOf": [
                generator.subschema_for::<NumericModObject<i32>>(),
                generator.subschema_for::<DrawValue<i32>>()
            ]
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FloatNumericMod(pub NumericMod<f64>);

impl<'de> Deserialize<'de> for FloatNumericMod {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Input {
            Object(NumericModObject<f64>),
            Shorthand(DrawValue<f64>),
        }
        match Input::deserialize(deserializer)? {
            Input::Object(obj) => Ok(Self(NumericMod {
                set: obj.set,
                add: obj.add,
                add_pct: obj.add_pct,
                mul: obj.mul,
            })),
            Input::Shorthand(mul) => Ok(Self(NumericMod {
                mul: Some(mul),
                ..NumericMod::default()
            })),
        }
    }
}

#[cfg(feature = "schema")]
impl schemars::JsonSchema for FloatNumericMod {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "FloatNumericMod".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "anyOf": [
                generator.subschema_for::<NumericModObject<f64>>(),
                generator.subschema_for::<DrawValue<f64>>()
            ]
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct NumericBounds {
    pub default_base: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub open_positive_floor: Option<f64>,
}

impl NumericBounds {
    pub(super) fn clamp(self, mut result: f64) -> f64 {
        if !result.is_finite() {
            result = if result.is_sign_negative() {
                self.min.unwrap_or(f64::MIN)
            } else {
                self.max.unwrap_or(f64::MAX)
            };
        }
        if let Some(floor) = self.open_positive_floor
            && result <= 0.0
        {
            result = floor;
        }
        if let Some(min) = self.min {
            result = result.max(min);
        }
        if let Some(max) = self.max {
            result = result.min(max);
        }
        result
    }
}

/// Exact 3-stage cross-layer numeric evaluation (`§5.3`):
/// `final = clamp((base + sum(add)) * (1 + sum(add_pct)) * prod(mul), min, max)`
pub fn evaluate_sampled_numeric(
    layers: impl IntoIterator<Item = (Option<f64>, Option<f64>, Option<f64>, Option<f64>)>,
    bounds: NumericBounds,
) -> f64 {
    let mut base = bounds.default_base;
    let mut sum_add = 0.0_f64;
    let mut sum_add_pct = 0.0_f64;
    let mut prod_mul = 1.0_f64;
    for (set, add, add_pct, mul) in layers {
        if let Some(s) = set {
            base = s;
        }
        if let Some(a) = add {
            sum_add += a;
        }
        if let Some(p) = add_pct {
            sum_add_pct += p;
        }
        if let Some(m) = mul {
            prod_mul *= m;
        }
    }
    bounds.clamp((base + sum_add) * (1.0 + sum_add_pct) * prod_mul)
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Hash, Ord, PartialOrd)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum MutatorKey {
    Speed,
    Gravity,
    Friction,
    GroundAcceleration,
    BigHead,
    SelfPush,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct BlastSettings {
    pub full_damage_radius: f32,
    pub falloff_base: f32,
    pub falloff_slope: f32,
    pub damage_teammates: bool,
}

impl Default for BlastSettings {
    fn default() -> Self {
        Self {
            full_damage_radius: 400.0,
            falloff_base: 1000.0,
            falloff_slope: std::f32::consts::PI,
            damage_teammates: true,
        }
    }
}

impl BlastSettings {
    pub fn player_damage(self, health: i32, distance: f32) -> f32 {
        if !distance.is_finite() || distance < 0.0 || health <= 0 {
            return 0.0;
        }
        if distance <= self.full_damage_radius {
            return health as f32 * 10.0;
        }
        (self.falloff_base - (distance - self.full_damage_radius) * self.falloff_slope).max(0.0)
    }

    pub fn validate(self, owner: &str) -> Result<(), String> {
        if !self.full_damage_radius.is_finite()
            || self.full_damage_radius < 0.0
            || !self.falloff_base.is_finite()
            || self.falloff_base < 0.0
            || !self.falloff_slope.is_finite()
            || self.falloff_slope < 0.0
        {
            return Err(format!("{owner}: blast parameters must be finite and non-negative"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged, deny_unknown_fields)]
pub enum RespawnTimingV2 {
    Delay { delay_seconds: f32 },
    Wave { wave_seconds: f32 },
}

impl RespawnTimingV2 {
    pub fn to_v1(self) -> crate::RespawnTiming {
        match self {
            Self::Delay { delay_seconds } => crate::RespawnTiming::Delay(delay_seconds),
            Self::Wave { wave_seconds } => crate::RespawnTiming::Wave(wave_seconds),
        }
    }

    pub fn validate(self, owner: &str) -> Result<(), String> {
        if !self.to_v1().valid() {
            return Err(format!("{owner}: delay_seconds must be >= 0 or wave_seconds > 0"));
        }
        Ok(())
    }
}

pub(crate) fn resolve_healing_opt(
    heal: Option<i32>,
    heal_percent: Option<f32>,
    default: crate::HealingAmount,
) -> Result<crate::HealingAmount, String> {
    match (heal, heal_percent) {
        (Some(_), Some(_)) => Err("specify either heal or heal_percent, not both".into()),
        (Some(h), None) => {
            if h > 0 {
                Ok(crate::HealingAmount::Fixed(h))
            } else {
                Err("heal must be positive".into())
            }
        }
        (None, Some(p)) => {
            if p.is_finite() && p > 0.0 {
                Ok(crate::HealingAmount::Percent(p))
            } else {
                Err("heal_percent must be positive and finite".into())
            }
        }
        (None, None) => Ok(default),
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum RandomSpawnWorld {
    #[default]
    None,
    All,
    Terrorists,
    CounterTerrorists,
}

impl RandomSpawnWorld {
    pub fn convar_value(self) -> &'static str {
        match self {
            Self::None => "0",
            Self::All => "1",
            Self::Terrorists => "2",
            Self::CounterTerrorists => "3",
        }
    }
}

pub(crate) fn validate_cue(cue: &str, prefix: &str, owner: &str) -> Result<(), String> {
    if cue
        .strip_prefix(prefix)
        .is_some_and(|name| !name.is_empty() && !name.contains('.') && !name.chars().any(|c| c.is_whitespace() || c.is_control()))
    {
        Ok(())
    } else {
        Err(format!("{owner}: expected a '{prefix}<name>' cue identifier"))
    }
}

pub(crate) fn validate_ascii_id(id: &str, field: &str) -> Result<(), String> {
    if crate::jsonc::valid_ascii_id(id) {
        Ok(())
    } else {
        Err(format!("{field} must contain ASCII letters, digits, '_' or '-'"))
    }
}

pub(crate) fn validate_one_line(text: &str, owner: &str, field: &str) -> Result<(), String> {
    if text.trim().is_empty() || text.contains(['\r', '\n', '\0']) {
        Err(format!("{owner}: {field} must be nonempty single-line text"))
    } else {
        Ok(())
    }
}
