// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{CLIP, FRACTION, PRIMARY, RELOAD, WEAPON, read, write_attack_tick};
use crate::{
    capability::Probe,
    game::{LivePlayer, live_entity_pointer},
    s2sdk,
};
use funrounds_core::{Ammo, PlayerTask};
use plugify::Str;

const CS_WEAPON: &str = "CCSWeaponBase";
const VDATA: &str = "CCSWeaponBaseVData";
const FULL_AUTO: &str = "m_bIsFullAuto";
const REVOLVER: &str = "m_bIsRevolver";
const BURST: &str = "m_bBurstMode";
const MODE: &str = "m_weaponMode";
const LAST_SHOT: &str = "m_fLastShotTime";
const CYCLE: &str = "m_flCycleTime";
const CYCLE_ARRAY: (&str, &str) = ("CFiringModeFloat", "m_flValues");
const WEAPON_SERVICES: (&str, &str) = ("CBasePlayerPawn", "m_pWeaponServices");
const NEXT_ATTACK: (&str, &str) = ("CCSPlayer_WeaponServices", "m_flNextAttack");

pub(crate) fn probe(events: bool) -> (Probe, Option<usize>) {
    let mut probe = Probe::default();
    probe.require(events, "events:weapon_fire/item_equip/player lifecycle");
    crate::capability::imports!(probe;
        __s2sdk_GetWeaponVData, __s2sdk_GetTickInterval, __s2sdk_GetGameTickCount, __s2sdk_GetGameTime, __s2sdk_GetClientButtons,
        __s2sdk_GetClientActiveWeapon, __s2sdk_GetEntityOwner, __s2sdk_IsValidEntHandle, __s2sdk_EntHandleToEntPointer,
        __s2sdk_EntPointerToEntHandle, __s2sdk_GetEntSchema2, __s2sdk_GetEntSchemaFloat2,
        __s2sdk_SetEntSchema2, __s2sdk_SetEntSchemaFloat2);
    for (class, field) in [
        (WEAPON, PRIMARY),
        (WEAPON, FRACTION),
        (WEAPON, CLIP),
        (CS_WEAPON, BURST),
        (CS_WEAPON, MODE),
        (CS_WEAPON, RELOAD),
        (CS_WEAPON, LAST_SHOT),
        (VDATA, FULL_AUTO),
        (VDATA, REVOLVER),
        (VDATA, CYCLE),
        CYCLE_ARRAY,
        WEAPON_SERVICES,
        NEXT_ATTACK,
    ] {
        probe.schema(class, field);
    }
    let cycle_offset = probe
        .available()
        .then(|| s2sdk::GetSchemaOffset(&Str::from_str(VDATA), &Str::from_str(CYCLE)) as usize);
    (probe, cycle_offset)
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Deadline {
    tick: i32,
    fraction: f64,
}

impl Deadline {
    fn read(ptr: usize) -> Self {
        Self {
            tick: read(ptr, PRIMARY) as i32,
            fraction: float(ptr, WEAPON, FRACTION, 0),
        }
    }

    fn ticks(self) -> f64 {
        f64::from(self.tick) + self.fraction
    }

    fn scale(self, at: f64, rate: f64) -> Option<Self> {
        let end = self.ticks();
        let target = at + (end - at) / rate;
        if !(at < end && at < target && (0.0..f64::from(i32::MAX)).contains(&target)) {
            return None;
        }
        let mut tick = target.floor() as i32;
        let mut fraction = (target - f64::from(tick)) as f32;
        if fraction == 1.0 {
            tick = tick.checked_add(1)?;
            fraction = 0.0;
        }
        let deadline = Self {
            tick,
            fraction: f64::from(fraction),
        };
        let actual = deadline.ticks();
        let changes_in_requested_direction = (rate < 1.0 && end < actual) || (rate > 1.0 && actual < end);
        (at < actual && tick < i32::MAX && changes_in_requested_direction).then_some(deadline)
    }

    fn replace(self, ptr: usize, before: Self) {
        if self.fraction != before.fraction {
            s2sdk::SetEntSchemaFloat2(ptr, &Str::from_str(WEAPON), &Str::from_str(FRACTION), self.fraction, true, 0);
        }
        if self.tick != before.tick {
            write_attack_tick(ptr, PRIMARY, self.tick);
        }
    }
}

pub(crate) struct Shot {
    pub task: PlayerTask,
    pub player: LivePlayer,
    pub weapon: i32,
    pub tick: i32,
    at: f32,
    rate: f64,
    clip: i64,
    allow_clip_refill: bool,
    before: Deadline,
    previous_shot: f64,
}

impl Shot {
    pub(crate) fn capture(task: PlayerTask, player: LivePlayer, weapon: i32, rate: f64, ammo: Ammo) -> Option<Self> {
        let ptr = live_entity_pointer(weapon)?;
        if ordinary_primary(weapon, ptr).is_none() || !may_fire(player, ptr) {
            return None;
        }
        let clip = read(ptr, CLIP);
        // A clip-mode weapon remains loaded at one round; ordinary last-round shots stay native.
        if !can_capture_shot(clip, ammo) || s2sdk::GetClientButtons(player.slot, 0) & 1 == 0 {
            return None;
        }
        Some(Self {
            task,
            player,
            weapon,
            tick: s2sdk::GetGameTickCount(),
            at: s2sdk::GetGameTime(),
            rate,
            clip,
            allow_clip_refill: ammo == Ammo::Clip,
            before: Deadline::read(ptr),
            previous_shot: float(ptr, CS_WEAPON, LAST_SHOT, 0),
        })
    }

    fn settle(&self, ptr: usize, cycle_offset: usize) -> Option<(Deadline, Deadline, f64, i64)> {
        let vdata = ordinary_primary(self.weapon, ptr)?;
        let clip = read(ptr, CLIP);
        if !may_fire(self.player, ptr) || !confirmed_shot(self.clip, clip, self.allow_clip_refill) {
            return None;
        }
        let native = Deadline::read(ptr);
        let shot = float(ptr, CS_WEAPON, LAST_SHOT, 0);
        if shot <= self.previous_shot || native == self.before || !(0.0..1.0).contains(&native.fraction) {
            return None;
        }
        let mode = integer(ptr, CS_WEAPON, MODE);
        if !(0..=1).contains(&mode) {
            return None;
        }
        let cycle = float(vdata + cycle_offset, CYCLE_ARRAY.0, CYCLE_ARRAY.1, mode as i32);
        let interval = s2sdk::GetTickInterval();
        let at = f64::from(self.at);
        let native_time = native.ticks() * interval;
        // Event time and m_fLastShotTime are float seconds; the deadline is split to preserve subticks.
        let clock_resolution = f64::from(self.at.next_up() - self.at);
        let deadline_resolution = f64::from((native_time as f32).next_up() - native_time as f32);
        if !(cycle > 0.0 && (native_time - at - cycle).abs() <= clock_resolution + deadline_resolution) {
            return None;
        }
        Some((native, native.scale(at / interval, self.rate)?, shot, clip))
    }
}

fn confirmed_shot(clip_before: i64, clip_after: i64, allow_clip_refill: bool) -> bool {
    (clip_after > 0 && clip_after == clip_before - 1)
        || (allow_clip_refill && ((clip_after > 0 && clip_after == clip_before) || (clip_before == 1 && clip_after == 0)))
}

fn can_capture_shot(clip: i64, ammo: Ammo) -> bool {
    clip > 1 || (clip > 0 && ammo == Ammo::Clip)
}

#[derive(Clone, Copy)]
struct Owned {
    weapon: i32,
    shot: f64,
    native: Deadline,
    written: Deadline,
}

#[derive(Default)]
pub(crate) struct State {
    pub pending: Option<Shot>,
    owned: Option<Owned>,
}

impl State {
    pub fn active(&self) -> bool {
        self.pending.is_some() || self.owned.is_some()
    }

    pub fn targets(&self, weapon: i32) -> bool {
        self.pending.as_ref().is_some_and(|pending| pending.weapon == weapon) || self.owned.is_some_and(|owned| owned.weapon == weapon)
    }

    pub fn apply(&mut self, shot: Shot, cycle_offset: usize, diagnostics: bool) {
        let Some(ptr) = live_entity_pointer(shot.weapon) else { return };
        let Some((native, target, last_shot, clip_after)) = shot.settle(ptr, cycle_offset) else {
            return;
        };
        let owned = Owned {
            weapon: shot.weapon,
            shot: last_shot,
            native,
            written: target,
        };
        target.replace(ptr, native);
        self.owned = Some(owned);
        if diagnostics {
            crate::logging::emit!(
                Debug,
                "combat",
                "fire_rate slot={} pawn={} weapon={} clip={}->{} at={:.6} native={:.6} written={:.6}",
                shot.player.slot,
                shot.player.pawn_handle,
                shot.weapon,
                shot.clip,
                clip_after,
                shot.at,
                native.ticks(),
                target.ticks(),
            );
        }
    }

    pub fn maintain(&mut self, player: LivePlayer) {
        if let Some(owned) = self.owned {
            if !owned.unexpired() {
                self.owned = None;
            } else if s2sdk::GetClientActiveWeapon(player.slot) != owned.weapon || s2sdk::GetEntityOwner(owned.weapon) != player.pawn_handle {
                self.cancel();
            }
        }
    }

    pub fn cancel(&mut self) {
        self.pending = None;
        if let Some(owned) = self.owned.take()
            && owned.unexpired()
            && let Some(ptr) = live_entity_pointer(owned.weapon)
            && float(ptr, CS_WEAPON, LAST_SHOT, 0) == owned.shot
            && Deadline::read(ptr) == owned.written
        {
            owned.native.replace(ptr, owned.written);
        }
    }
}

impl Owned {
    fn unexpired(self) -> bool {
        self.written.ticks() > f64::from(s2sdk::GetGameTime()) / s2sdk::GetTickInterval()
    }
}

fn ordinary_primary(weapon: i32, ptr: usize) -> Option<usize> {
    let vdata = s2sdk::GetWeaponVData(weapon);
    (vdata != 0 && integer(vdata, VDATA, FULL_AUTO) == 1 && integer(vdata, VDATA, REVOLVER) == 0 && integer(ptr, CS_WEAPON, BURST) == 0)
        .then_some(vdata)
}

fn may_fire(player: LivePlayer, ptr: usize) -> bool {
    if integer(ptr, CS_WEAPON, RELOAD) != 0 {
        return false;
    }
    let pawn = s2sdk::GetClientPawn(player.slot);
    let services = integer(pawn, WEAPON_SERVICES.0, WEAPON_SERVICES.1) as usize;
    services != 0 && float(services, NEXT_ATTACK.0, NEXT_ATTACK.1, 0) <= f64::from(s2sdk::GetGameTime())
}

fn integer(ptr: usize, class: &str, field: &str) -> i64 {
    s2sdk::GetEntSchema2(ptr, &Str::from_str(class), &Str::from_str(field), 0)
}

fn float(ptr: usize, class: &str, field: &str, element: i32) -> f64 {
    s2sdk::GetEntSchemaFloat2(ptr, &Str::from_str(class), &Str::from_str(field), element)
}

#[cfg(test)]
mod tests {
    use super::{Ammo, Deadline, LAST_SHOT, Owned, State, can_capture_shot, confirmed_shot, s2sdk};
    use plugify::Str;
    use std::sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering::Relaxed},
    };

    #[test]
    fn scales_the_native_interval_around_the_shot_subtick() {
        let native = Deadline { tick: 106, fraction: 0.625 };
        assert_eq!(native.scale(100.25, 2.0), Some(Deadline { tick: 103, fraction: 0.4375 }));
        assert_eq!(native.scale(100.25, 3.0), Some(Deadline { tick: 102, fraction: 0.375 }));
        assert_eq!(native.scale(100.25, 0.5), Some(Deadline { tick: 113, fraction: 0.0 }));
        assert_eq!(native.scale(100.25, 0.25), Some(Deadline { tick: 125, fraction: 0.75 }));
        assert_eq!(native.scale(100.25, 1.0), None);
        assert_eq!(native.scale(100.25, 1.0_f64.next_down()), None);
        assert_eq!(native.scale(100.25, f64::MAX), None);
        assert_eq!(native.scale(100.25, f64::MIN_POSITIVE), None);
    }

    #[test]
    fn clip_refill_is_accepted_only_for_infinite_magazine_modes() {
        assert!(confirmed_shot(30, 29, false));
        assert!(confirmed_shot(30, 29, true));
        assert!(!confirmed_shot(30, 30, false));
        assert!(confirmed_shot(30, 30, true));
        assert!(!confirmed_shot(30, 28, true));
        assert!(!confirmed_shot(30, 31, true));
    }

    #[test]
    fn one_remaining_round_distinguishes_infinite_clip_from_native_last_shot() {
        assert!(can_capture_shot(1, Ammo::Clip));
        assert!(confirmed_shot(1, 1, true));
        assert!(confirmed_shot(1, 0, true));
        assert!(!confirmed_shot(1, 0, false));
        assert!(!confirmed_shot(30, 0, true));
        assert!(!can_capture_shot(1, Ammo::SingleShot));
        assert!(confirmed_shot(2, 1, false));
        assert!(!can_capture_shot(0, Ammo::Clip));
    }

    #[test]
    fn cancellation_restores_the_shots_own_pair_and_leaves_a_native_change_intact() {
        const NATIVE: Deadline = Deadline { tick: 106, fraction: 0.625 };
        const SCALED: Deadline = Deadline { tick: 103, fraction: 0.4375 };
        const NEW: Deadline = Deadline { tick: 109, fraction: 0.25 };
        const WEAPON_HANDLE: i32 = 42;
        static CLOCK: Mutex<(Deadline, f64)> = Mutex::new((NATIVE, 100.0));
        static READS: AtomicUsize = AtomicUsize::new(0);

        unsafe extern "C" fn get_tick(_: usize, _: &Str, _: &Str, _: i32) -> i64 {
            READS.fetch_add(1, Relaxed);
            i64::from(CLOCK.lock().unwrap().0.tick)
        }
        unsafe extern "C" fn set_tick(_: usize, _: &Str, _: &Str, value: i64, change_state: bool, _: i32) {
            assert!(change_state);
            CLOCK.lock().unwrap().0.tick = value as i32;
        }
        unsafe extern "C" fn get_float(_: usize, _: &Str, field: &Str, _: i32) -> f64 {
            if field.as_str() == LAST_SHOT {
                CLOCK.lock().unwrap().1
            } else {
                READS.fetch_add(1, Relaxed);
                CLOCK.lock().unwrap().0.fraction
            }
        }
        unsafe extern "C" fn set_fraction(_: usize, _: &Str, _: &Str, value: f64, change_state: bool, _: i32) {
            assert!(change_state);
            CLOCK.lock().unwrap().0.fraction = value;
        }
        unsafe extern "C" fn valid(handle: i32) -> bool {
            handle == WEAPON_HANDLE
        }
        unsafe extern "C" fn pointer(handle: i32) -> usize {
            handle as usize
        }
        unsafe extern "C" fn handle(pointer: usize) -> i32 {
            pointer as i32
        }
        unsafe extern "C" fn now() -> f32 {
            100.0
        }
        unsafe extern "C" fn interval() -> f64 {
            1.0
        }

        // Store all existing imports so the following Runtime tests keep their own FFI fixture.
        struct Imports<F: FnOnce()>(Option<F>);
        impl<F: FnOnce()> Drop for Imports<F> {
            fn drop(&mut self) {
                if let Some(restore) = self.0.take() {
                    restore();
                }
            }
        }
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        let _imports = unsafe {
            macro_rules! install {
                ($($binding:ident = $function:ident),+ $(,)?) => {{
                    $(let $function = { let old = s2sdk::$binding; s2sdk::$binding = Some($function); old };)+
                    Imports(Some(move || { $(s2sdk::$binding = $function;)+ }))
                }}
            }
            install!(
                __s2sdk_GetEntSchema2 = get_tick,
                __s2sdk_SetEntSchema2 = set_tick,
                __s2sdk_GetEntSchemaFloat2 = get_float,
                __s2sdk_SetEntSchemaFloat2 = set_fraction,
                __s2sdk_IsValidEntHandle = valid,
                __s2sdk_EntHandleToEntPointer = pointer,
                __s2sdk_EntPointerToEntHandle = handle,
                __s2sdk_GetGameTime = now,
                __s2sdk_GetTickInterval = interval,
            )
        };

        for (current, last_shot, expected) in [(SCALED, 100.0, NATIVE), (NEW, 100.0, NEW), (SCALED, 101.0, SCALED)] {
            *CLOCK.lock().unwrap() = (NATIVE, 100.0);
            READS.store(0, Relaxed);
            SCALED.replace(WEAPON_HANDLE as usize, NATIVE);
            assert_eq!(READS.load(Relaxed), 0, "setting the current shot's cooldown does not read it back");
            assert_eq!(CLOCK.lock().unwrap().0, SCALED);

            *CLOCK.lock().unwrap() = (current, last_shot);
            let mut state = State {
                pending: None,
                owned: Some(Owned {
                    weapon: WEAPON_HANDLE,
                    shot: 100.0,
                    native: NATIVE,
                    written: SCALED,
                }),
            };
            state.cancel();
            assert_eq!(CLOCK.lock().unwrap().0, expected);
            assert!(!state.active());
        }
    }
}
