// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::proximity::typed_grenade_kind;
use crate::imomoe_native_base as native;
use funrounds_core::GrenadeKind;
use plugify::Vec3;

pub(super) fn available(kind: GrenadeKind, force_rain_self_damage: bool) -> bool {
    let (create, can) = unsafe {
        (
            native::__imomoe_native_base_CreateGrenadeProjectile,
            native::__imomoe_native_base_CanCreateGrenadeProjectile,
        )
    };
    create.is_some() && can.is_some_and(|check| unsafe { check(typed_grenade_kind(kind), force_rain_self_damage) })
}

pub(super) fn create(kind: GrenadeKind, position: &Vec3, velocity: &Vec3, thrower: i32, force_rain_self_damage: bool) -> i32 {
    unsafe {
        native::__imomoe_native_base_CreateGrenadeProjectile.map_or(-1, |create| {
            create(typed_grenade_kind(kind), position, velocity, thrower, force_rain_self_damage)
        })
    }
}
