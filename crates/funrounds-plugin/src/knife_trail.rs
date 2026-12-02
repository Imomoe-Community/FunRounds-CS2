// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{capability::Probe, s2sdk};
use plugify::{Str, Vec3, Vec4};

const BEAM: &str = "beam";
const CLASS: &str = "CBeam";
const END: &str = "m_vecEndPos";
const WIDTH: &str = "m_fWidth";
const MODEL: &str = "CBaseModelEntity";
const COLOR: &str = "m_clrRender";

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Style {
    Single,
    Fan,
    IceFlight,
    IceRing,
}

impl Style {
    fn width(self) -> f64 {
        match self {
            Self::Single => 0.95,
            Self::Fan => 0.55,
            Self::IceFlight => 2.1,
            Self::IceRing => 2.6,
        }
    }

    fn color(self) -> Vec4 {
        match self {
            Self::Single => Vec4 {
                x: 145.0,
                y: 200.0,
                z: 255.0,
                w: 220.0,
            },
            Self::Fan => Vec4 {
                x: 255.0,
                y: 193.0,
                z: 115.0,
                w: 155.0,
            },
            Self::IceFlight => Vec4 {
                x: 153.0,
                y: 230.0,
                z: 255.0,
                w: 235.0,
            },
            Self::IceRing => Vec4 {
                x: 110.0,
                y: 215.0,
                z: 255.0,
                w: 255.0,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Trail {
    pub handle: i32,
    pub style: Style,
    recent: [Vec3; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Failure {
    pub handle: Option<i32>,
    pub message: &'static str,
}

pub(crate) fn available() -> bool {
    let mut probe = Probe::default();
    crate::capability::imports!(probe; __s2sdk_CreateEntityByName, __s2sdk_DispatchSpawn, __s2sdk_TeleportEntity,
        __s2sdk_EntHandleToEntPointer, __s2sdk_IsValidEntHandle, __s2sdk_GetEntityClassname, __s2sdk_GetEntityAbsOrigin,
        __s2sdk_SetEntSchemaFloat2, __s2sdk_GetEntSchemaFloat2, __s2sdk_SetEntSchemaVector3D2, __s2sdk_GetEntSchemaVector3D2,
        __s2sdk_SetEntSchemaColor, __s2sdk_GetEntSchemaColor, __s2sdk_RemoveEntity);
    probe.schema(CLASS, END);
    probe.schema(CLASS, WIDTH);
    probe.schema(MODEL, COLOR);
    probe.available()
}

fn handle_pointer(handle: i32) -> Option<usize> {
    if !s2sdk::IsValidEntHandle(handle) || s2sdk::GetEntityClassname(handle).as_str() != BEAM {
        return None;
    }
    let ptr = s2sdk::EntHandleToEntPointer(handle);
    (ptr != 0).then_some(ptr)
}

fn position(handle: i32, ptr: usize, tip: Vec3, rear: Vec3) {
    let zero = Vec3::default();
    s2sdk::TeleportEntity(handle, &tip, &zero, &zero);
    s2sdk::SetEntSchemaVector3D2(ptr, &Str::from_str(CLASS), &Str::from_str(END), &rear, true, 0);
}

fn tail_end(current: Vec3, previous: Vec3, max: f32) -> Vec3 {
    let (dx, dy, dz) = (previous.x - current.x, previous.y - current.y, previous.z - current.z);
    let distance = dx.hypot(dy).hypot(dz);
    if distance <= max {
        previous
    } else {
        let ratio = max / distance;
        Vec3 {
            x: current.x + dx * ratio,
            y: current.y + dy * ratio,
            z: current.z + dz * ratio,
        }
    }
}

impl Trail {
    pub(crate) fn create(projectile: i32, style: Style) -> Result<Self, Failure> {
        Self::create_at(s2sdk::GetEntityAbsOrigin(projectile), style)
    }

    pub(crate) fn create_at(last: Vec3, style: Style) -> Result<Self, Failure> {
        let handle = s2sdk::CreateEntityByName(&Str::from_str(BEAM));
        if handle_pointer(handle).is_none() {
            return Err(Failure {
                handle: None,
                message: "beam creation did not return a beam",
            });
        }
        s2sdk::DispatchSpawn(handle);
        let Some(ptr) = handle_pointer(handle) else {
            return Err(Failure {
                handle: None,
                message: "beam disappeared during spawn",
            });
        };
        s2sdk::SetEntSchemaFloat2(ptr, &Str::from_str(CLASS), &Str::from_str(WIDTH), style.width(), true, 0);
        s2sdk::SetEntSchemaColor(handle, &Str::from_str(MODEL), &Str::from_str(COLOR), &style.color(), true, 0);
        position(handle, ptr, last, last);
        let width = s2sdk::GetEntSchemaFloat2(ptr, &Str::from_str(CLASS), &Str::from_str(WIDTH), 0);
        let color = s2sdk::GetEntSchemaColor(handle, &Str::from_str(MODEL), &Str::from_str(COLOR), 0);
        if (width - style.width()).abs() > 0.01 || color != style.color() {
            return Err(Failure {
                handle: Some(handle),
                message: "trail width or color failed readback",
            });
        }
        Ok(Self {
            handle,
            style,
            recent: [last; 2],
        })
    }

    fn advance(&mut self, tip: Vec3) -> Vec3 {
        let [last, earlier] = self.recent;
        self.recent = [tip, last];
        match self.style {
            Style::Single | Style::IceRing => tail_end(tip, last, 72.0),
            // One flight sample covers only about 55 units at 64 ticks/s.
            Style::Fan => tail_end(tip, earlier, 76.0),
            Style::IceFlight => tail_end(tip, earlier, 22.0),
        }
    }

    pub(crate) fn update(&mut self, projectile: i32) -> bool {
        self.update_at(s2sdk::GetEntityAbsOrigin(projectile))
    }

    pub(crate) fn update_at(&mut self, at: Vec3) -> bool {
        let Some(ptr) = handle_pointer(self.handle) else { return false };
        let rear = self.advance(at);
        position(self.handle, ptr, at, rear);
        true
    }

    pub(crate) fn draw_segment(&self, start: Vec3, end: Vec3, alpha: f32) -> bool {
        let Some(ptr) = handle_pointer(self.handle) else { return false };
        position(self.handle, ptr, start, end);
        let mut color = self.style.color();
        color.w = alpha.round();
        s2sdk::SetEntSchemaColor(self.handle, &Str::from_str(MODEL), &Str::from_str(COLOR), &color, true, 0);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fan_uses_two_observed_samples_single_stays_on_the_latest_segment() {
        let start = Vec3 { x: 0.0, y: 10.0, z: 8.0 };
        let first = Vec3 { x: 55.0, ..start };
        let second = Vec3 { x: 110.0, ..start };
        let mut single = Trail {
            handle: 0,
            style: Style::Single,
            recent: [start; 2],
        };
        let mut fan = Trail { style: Style::Fan, ..single };

        assert_eq!(fan.advance(first), start);
        assert_eq!(fan.advance(second), Vec3 { x: 34.0, ..start });
        assert_eq!(single.advance(first), start);
        assert_eq!(single.advance(second), first);
    }
}
