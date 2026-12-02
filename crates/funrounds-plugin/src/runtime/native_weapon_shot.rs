// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{
    cell::RefCell,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::atomic::{AtomicBool, Ordering},
};

use super::shooting;
use crate::{RUNTIME, callbacks_active, contain_failure, game::LivePlayer, imomoe_native_base as native, s2sdk, suicide};
use funrounds_core::{PlayerTask, StockFirearm};
use plugify::{Str, Vec3};

pub(crate) const IMPACT: &str = "particles/impact_fx/impact_concrete_cheap.vpcf";
static COMMAND_HOOKED: AtomicBool = AtomicBool::new(false);

struct ShotImpacts {
    slot: i32,
    points: Vec<Vec3>,
}

thread_local! {
    static SHOT_IMPACTS: RefCell<Option<ShotImpacts>> = const { RefCell::new(None) };
}

pub(crate) fn precache() {
    s2sdk::Precache(&Str::from_str(IMPACT));
}

pub(super) fn available() -> bool {
    let (fire, support, set_command) = unsafe {
        (
            native::__imomoe_native_base_FireNativeWeaponShot,
            native::__imomoe_native_base_HasNativeWeaponShotSupport,
            native::__imomoe_native_base_SetNativeWeaponCommandCallback,
        )
    };
    let mut probe = crate::capability::Probe::default();
    crate::capability::imports!(probe; __s2sdk_Precache, __s2sdk_DispatchSpawn2,
        __s2sdk_CreateEntityByName, __s2sdk_IsValidEntHandle, __s2sdk_GetGameTickCount,
        __s2sdk_RemoveEntity);
    if !(probe.available()
        && fire.is_some()
        && support.is_some_and(|has| unsafe { has() })
        && set_command.is_some_and(|set| unsafe { set(true, on_command) }))
    {
        return false;
    }
    COMMAND_HOOKED.store(true, Ordering::Release);
    true
}

pub(crate) fn uninstall() -> bool {
    if !COMMAND_HOOKED.load(Ordering::Acquire) {
        return true;
    }
    if !native::SetNativeWeaponCommandCallback(false, on_command) {
        return false;
    }
    COMMAND_HOOKED.store(false, Ordering::Release);
    true
}

unsafe extern "C" fn on_command(slot: i32, pawn: i32) {
    if catch_unwind(AssertUnwindSafe(|| {
        if !callbacks_active() {
            return;
        }
        let shot = RUNTIME.try_lock().ok().and_then(|mut guard| {
            let runtime = guard.as_mut().filter(|runtime| runtime.on_game_thread())?;
            runtime.take_launcher_command(slot, pawn, s2sdk::GetGameTickCount())
        });
        // Native fire delivers synchronous damage and impact events which also use RUNTIME.
        if let Some(shot) = shot {
            super::launcher::execute(shot);
        }
    }))
    .is_err()
    {
        contain_failure("native weapon command callback panic contained");
    }
}

/// Issue a stock-profile shot for a live pawn, separate from the triggering ability's input and cost.
pub(super) fn fire(task: PlayerTask, source: LivePlayer, weapon: StockFirearm) -> bool {
    let Some(native_fire) = (unsafe { native::__imomoe_native_base_FireNativeWeaponShot }) else {
        return false;
    };
    struct RestoreCapture(Option<ShotImpacts>);
    impl Drop for RestoreCapture {
        fn drop(&mut self) {
            SHOT_IMPACTS.replace(self.0.take());
        }
    }
    let scope = RestoreCapture(SHOT_IMPACTS.replace(Some(ShotImpacts {
        slot: source.slot,
        points: Vec::new(),
    })));
    let fired = unsafe { native_fire(source.pawn_handle, weapon.definition()) };
    let impacts = SHOT_IMPACTS.take();
    drop(scope);
    if let Some(impacts) = impacts.filter(|_| fired) {
        show_impacts(task, source, impacts.points);
    }
    fired
}

/// Only a synchronous real impact from the active stock shot belongs to this batch.
pub(super) fn take_impact(slot: i32, event: usize) -> bool {
    SHOT_IMPACTS.with_borrow_mut(|active| {
        let Some(shot) = active.as_mut().filter(|shot| shot.slot == slot) else {
            return false;
        };
        if let Some(point) = shooting::impact_position(event)
            && !shot.points.contains(&point)
        {
            shot.points.push(point);
        }
        true
    })
}

fn show_impacts(task: PlayerTask, source: LivePlayer, points: Vec<Vec3>) {
    let count = points.len();
    let now = s2sdk::GetGameTime();
    for point in points {
        match suicide::spawn_feedback_at(source.pawn_handle, point, IMPACT) {
            Ok(handle) => {
                let retained = RUNTIME
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .as_mut()
                    .filter(|runtime| callbacks_active() && runtime.combat_life_current(task, source))
                    .is_some_and(|runtime| runtime.track_suicide_feedback(handle, now));
                if !retained {
                    suicide::remove_feedback(handle);
                }
            }
            Err(error) => crate::logging::emit!(
                Warn,
                "combat",
                "native_weapon_shot impact slot={} pawn={}: {error}",
                source.slot,
                source.pawn_handle
            ),
        }
    }
    crate::logging::emit!(
        Debug,
        "combat",
        "native_weapon_shot=impact_feedback slot={} pawn={} count={count}",
        source.slot,
        source.pawn_handle
    );
}
