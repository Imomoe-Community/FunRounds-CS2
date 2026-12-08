// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{BLAST, PLANTED, carrier_fuse};
use crate::s2sdk;
use funrounds_core::BombKind;
use plugify::Str;

pub(super) fn integer(handle: i32, class: &str, field: &str) -> i64 {
    s2sdk::GetEntSchema2(s2sdk::EntHandleToEntPointer(handle), &Str::from_str(class), &Str::from_str(field), 0)
}

pub(super) fn float(handle: i32, class: &str, field: &str) -> f32 {
    s2sdk::GetEntSchemaFloat2(s2sdk::EntHandleToEntPointer(handle), &Str::from_str(class), &Str::from_str(field), 0) as f32
}

pub(super) fn set_float(handle: i32, class: &str, field: &str, value: f32) -> Result<(), String> {
    if !s2sdk::IsValidEntHandle(handle) {
        return Err(format!("bomb entity disappeared: {handle}"));
    }
    s2sdk::SetEntSchemaFloat2(
        s2sdk::EntHandleToEntPointer(handle),
        &Str::from_str(class),
        &Str::from_str(field),
        f64::from(value),
        class != BLAST,
        0,
    );
    if (float(handle, class, field) - value).abs() > 0.001 {
        return Err(format!("{class}.{field} write failed"));
    }
    Ok(())
}

pub(super) fn set_integer(handle: i32, class: &str, field: &str, value: i64) -> Result<(), String> {
    if !s2sdk::IsValidEntHandle(handle) {
        return Err(format!("bomb entity disappeared: {handle}"));
    }
    s2sdk::SetEntSchema2(
        s2sdk::EntHandleToEntPointer(handle),
        &Str::from_str(class),
        &Str::from_str(field),
        value,
        class != BLAST,
        0,
    );
    if integer(handle, class, field) != value {
        return Err(format!("{class}.{field} write failed"));
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum PropertyValue {
    Float(f32),
    Integer(i64),
}

#[derive(Clone, Copy)]
pub(super) struct OwnedProperty {
    pub(super) handle: i32,
    pub(super) class: &'static str,
    pub(super) field: &'static str,
    pub(super) previous: PropertyValue,
    pub(super) written: PropertyValue,
}

impl PropertyValue {
    pub(super) fn read(self, handle: i32, class: &str, field: &str) -> Self {
        match self {
            Self::Float(_) => Self::Float(float(handle, class, field)),
            Self::Integer(_) => Self::Integer(integer(handle, class, field)),
        }
    }

    pub(super) fn write(self, handle: i32, class: &str, field: &str) -> Result<(), String> {
        match self {
            Self::Float(value) => set_float(handle, class, field, value),
            Self::Integer(value) => set_integer(handle, class, field, value),
        }
    }

    pub(super) fn matches(self, other: Self) -> bool {
        match (self, other) {
            (Self::Float(left), Self::Float(right)) => (left - right).abs() <= 0.001,
            _ => self == other,
        }
    }
}

impl OwnedProperty {
    pub(super) fn restore(&self) -> Result<(), String> {
        if s2sdk::IsValidEntHandle(self.handle) && self.written.matches(self.written.read(self.handle, self.class, self.field)) {
            self.previous.write(self.handle, self.class, self.field)?;
        }
        Ok(())
    }
}

pub(super) fn is_defuse_property(property: &OwnedProperty, bomb: i32, pawn: i32) -> bool {
    (property.handle == bomb && property.class == PLANTED && matches!(property.field, "m_flDefuseLength" | "m_flDefuseCountDown"))
        || (property.handle == pawn
            && property.class == "CCSPlayerPawn"
            && matches!(property.field, "m_iProgressBarDuration" | "m_flProgressBarStartTime"))
}

pub(super) fn should_keep_special_display(kind: BombKind, defused: bool) -> bool {
    kind == BombKind::Chicken || (kind == BombKind::Carry && !defused)
}

pub(super) fn is_consumed_defuse_property(property: &OwnedProperty, bomb: i32, pawn: Option<i32>) -> bool {
    property.handle == bomb || pawn.is_some_and(|pawn| is_defuse_property(property, bomb, pawn))
}

pub(super) fn is_fuse_property(property: &OwnedProperty) -> bool {
    property.class == PLANTED && matches!(property.field, "m_flTimerLength" | "m_flC4Blow")
}

pub(super) fn fuse_remains_defusable(handle: i32) -> bool {
    carrier_fuse(handle).is_some() && integer(handle, PLANTED, "m_bCannotBeDefused") == 0
}
