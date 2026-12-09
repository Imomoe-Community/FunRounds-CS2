// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::fault::{PlayerFailure, PlayerResult};
use crate::{
    capability::Probe,
    fault::{Fault, Mechanism},
    game::LivePlayer,
    s2sdk,
};
use funrounds_core::{Ammo, v2};
use plugify::Str;

pub(crate) mod fire_rate;

pub(super) const WEAPON: &str = "CBasePlayerWeapon";
const CLIP: &str = "m_iClip1";
const RESERVE: &str = "m_pReserveAmmo";
const AMMO_FIELDS: [&str; 2] = [CLIP, RESERVE];
const BASE_VDATA: &str = "CBasePlayerWeaponVData";
const CS_VDATA: &str = "CCSWeaponBaseVData";
const MAX_CLIP: &str = "m_iMaxClip1";
const MAX_RESERVE: &str = "m_nPrimaryReserveAmmoMax";
pub(crate) const PRIMARY: &str = "m_nNextPrimaryAttackTick";
const FRACTION: &str = "m_flNextPrimaryAttackTickRatio";
pub(crate) const SECONDARY: &str = "m_nNextSecondaryAttackTick";
const SECONDARY_FRACTION: &str = "m_flNextSecondaryAttackTickRatio";
const RELOAD: &str = "m_bInReload";
const IN_ATTACK2: u64 = 1 << 11;
const IN_RELOAD: u64 = 1 << 13;
pub(super) const BLOCKED_ATTACK_TICK: i64 = i32::MAX as i64;

#[derive(Default)]
pub(crate) struct AttackDeadline(Option<(i64, i64)>);

pub(crate) type AttackDeadlines<'a> = [Option<&'a mut AttackDeadline>; 2];

impl AttackDeadline {
    pub(crate) fn native(&self, current: i64) -> i64 {
        match self.0 {
            Some((native, written)) if current == written => native,
            _ => current,
        }
    }

    fn owned_native(&mut self, current: i64) -> Option<&mut i64> {
        self.0.as_mut().filter(|(_, written)| current == *written).map(|(native, _)| native)
    }

    pub(crate) fn block(&mut self, ptr: usize, field: &str, current: i64) {
        self.block_until(ptr, field, current, i32::MAX);
    }

    pub(crate) fn block_rolling(&mut self, ptr: usize, field: &str, current: i64, tick: i32) {
        // R8 and burst timing use arithmetic on the stored attack tick.
        let until = tick.saturating_add(256).min(i32::MAX - 64);
        self.extend(ptr, field, current, tick.saturating_add(128), until);
    }

    pub(super) fn extend(&mut self, ptr: usize, field: &str, current: i64, renew_at: i32, until: i32) {
        if current == BLOCKED_ATTACK_TICK || self.owned_native(current).is_some() && current >= i64::from(renew_at) {
            return;
        }
        self.block_until(ptr, field, current, until);
    }

    fn block_until(&mut self, ptr: usize, field: &str, current: i64, until: i32) {
        if current != i64::from(until) {
            // A deploy or reload can replace our deadline; preserve its new value.
            write_attack_tick(ptr, field, until);
            self.0 = Some((self.native(current), i64::from(until)));
        }
    }

    pub(crate) fn restore(&mut self, ptr: Option<usize>, field: &str) {
        if let (Some((original, written)), Some(ptr)) = (self.0.take(), ptr)
            && read(ptr, field) == written
        {
            write_attack_tick(ptr, field, original as i32);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FullAttackGate {
    Recipe,
    Rolling(Mechanism),
}

impl FullAttackGate {
    fn rolling_owner(self) -> Option<Mechanism> {
        match self {
            Self::Rolling(owner) => Some(owner),
            Self::Recipe => None,
        }
    }
}

struct AttackHold {
    weapon: i32,
    primary: AttackDeadline,
    secondary: AttackDeadline,
    knife_fan: bool,
    full: Option<FullAttackGate>,
}

#[derive(Default)]
struct FanInput {
    pressed: Option<bool>,
    ready_at: f32,
}

impl FanInput {
    fn sample(&mut self, down: bool, can_fire: bool, now: f32, cooldown: f32) -> bool {
        if self.pressed.replace(down) == Some(false) && down && can_fire && now >= self.ready_at {
            self.ready_at = now + cooldown;
            true
        } else {
            false
        }
    }
}

pub(crate) fn knife_fan_input_probe() -> Probe {
    let mut probe = Probe::default();
    crate::capability::imports!(probe; __s2sdk_GetClientButtons, __s2sdk_GetClientActiveWeapon, __s2sdk_GetEntityOwner,
        __s2sdk_IsValidEntHandle, __s2sdk_EntHandleToEntPointer, __s2sdk_EntPointerToEntHandle,
        __s2sdk_GetEntSchema2, __s2sdk_SetEntSchema2, __s2sdk_GetEntityClassname);
    probe.schema(WEAPON, SECONDARY);
    probe
}

pub(crate) fn attack_hold_probe() -> Probe {
    let mut probe = Probe::default();
    crate::capability::imports!(probe; __s2sdk_GetClientButtons, __s2sdk_GetClientActiveWeapon,
        __s2sdk_GetEntityOwner, __s2sdk_IsValidEntHandle, __s2sdk_EntHandleToEntPointer,
        __s2sdk_EntPointerToEntHandle, __s2sdk_GetEntSchema2, __s2sdk_SetEntSchema2);
    for field in [PRIMARY, SECONDARY, CLIP] {
        probe.schema(WEAPON, field);
    }
    probe.schema("CCSWeaponBase", RELOAD);
    probe
}

#[derive(Default)]
pub(crate) struct WeaponRules {
    pub(super) fire_rate: fire_rate::State,
    ammo: Vec<AmmoState>,
    ammo_override: Option<Ammo>,
    installed_ammo_rule: Ammo,
    switch: SwitchTiming,
    reload_pressed: bool,
    attack_hold: Option<AttackHold>,
    fan_input: FanInput,
}

#[derive(Default)]
struct SwitchTiming {
    active: Option<i32>,
    observed_at: Option<i32>,
}

impl SwitchTiming {
    fn due(&mut self, active: Option<i32>, tick: i32) -> bool {
        if self.active != active {
            self.active = active;
            self.observed_at = active.map(|_| tick);
        }
        if self.observed_at.is_some_and(|observed| tick > observed) {
            self.observed_at = None;
            return true;
        }
        false
    }
}

struct AmmoState {
    handle: i32,
    original: [i64; 2],
    written: [Option<i64>; 2],
    limit: Option<i64>,
}

// Retired weapon writes can outlive the player effect or its round.
#[derive(Default)]
pub(crate) struct AmmoRecovery(Vec<(LivePlayer, AmmoState)>);

impl AmmoRecovery {
    pub(crate) fn is_clean(&self) -> bool {
        self.0.is_empty()
    }

    fn owns(&self, handle: i32) -> bool {
        self.0.iter().any(|(_, state)| state.handle == handle)
    }

    fn retain(&mut self, player: LivePlayer, state: AmmoState) {
        if state.written.iter().any(Option::is_some) {
            self.0.push((player, state));
        }
    }

    #[cfg(test)]
    pub(crate) fn track_test_write(&mut self, player: LivePlayer, handle: i32, original: [i64; 2], written: [i64; 2]) {
        self.retain(
            player,
            AmmoState {
                handle,
                original,
                written: written.map(Some),
                limit: Some(30),
            },
        );
    }

    pub(crate) fn retry(&mut self) -> Vec<Fault> {
        let mut faults = Vec::new();
        self.0.retain_mut(|(player, state)| match state.restore() {
            Ok(()) => false,
            Err(error) => {
                faults.push(Fault::operation_for_slot(
                    "ammo.restore",
                    player.slot,
                    format!("pawn={} weapon={}: {error}", player.pawn_handle, state.handle),
                ));
                true
            }
        });
        faults
    }
}

impl WeaponRules {
    pub(super) fn release_attack_hold(&mut self) {
        if let Some(mut hold) = self.attack_hold.take() {
            let ptr = attack_weapon_pointer(hold.weapon);
            hold.primary.restore(ptr, PRIMARY);
            hold.secondary.restore(ptr, SECONDARY);
        }
    }

    pub(super) fn rolling_attack_held(&self, owner: Mechanism) -> bool {
        self.attack_hold
            .as_ref()
            .is_some_and(|hold| hold.full == Some(FullAttackGate::Rolling(owner)))
    }

    pub(super) fn holds_primary(&self, weapon: i32) -> bool {
        self.attack_hold.as_ref().is_some_and(|hold| hold.weapon == weapon && hold.full.is_some())
    }

    pub(super) fn restore_rolling_attacks(&mut self, owner: Mechanism) {
        if self.rolling_attack_held(owner) {
            self.release_attack_hold();
        }
    }

    pub(super) fn release_inactive_attack_hold(&mut self, player: LivePlayer, full: Option<FullAttackGate>, fan_enabled: bool) {
        if let Some(hold) = self.attack_hold.as_ref() {
            let current = s2sdk::GetClientActiveWeapon(player.slot) == hold.weapon
                && s2sdk::IsValidEntHandle(hold.weapon)
                && s2sdk::GetEntityOwner(hold.weapon) == player.pawn_handle;
            if !current || (full.is_none() && (!hold.knife_fan || !fan_enabled)) {
                self.release_attack_hold();
            }
        }
    }

    pub(super) fn release_full_attack_hold(&mut self) {
        if let Some(hold) = self.attack_hold.as_mut() {
            if hold.full.and_then(FullAttackGate::rolling_owner).is_some() {
                return;
            }
            if hold.knife_fan {
                hold.primary.restore(attack_weapon_pointer(hold.weapon), PRIMARY);
                hold.full = None;
                return;
            }
        }
        self.release_attack_hold();
    }

    pub(super) fn block_attacks(&mut self, player: LivePlayer, no_scope: bool) {
        self.update_attack_gate(
            player,
            no_scope,
            Some(FullAttackGate::Recipe),
            self.attack_hold.as_ref().is_some_and(|hold| hold.knife_fan),
        );
    }

    pub(super) fn update_attack_gate(&mut self, player: LivePlayer, no_scope: bool, full: Option<FullAttackGate>, fan_enabled: bool) -> Option<i32> {
        let owner = full.and_then(FullAttackGate::rolling_owner);
        if full.is_none() && !fan_enabled {
            return None;
        }
        let weapon = s2sdk::GetClientActiveWeapon(player.slot);
        let ptr = attack_weapon_pointer(weapon).filter(|_| s2sdk::GetEntityOwner(weapon) == player.pawn_handle)?;
        if self
            .attack_hold
            .as_ref()
            .is_some_and(|hold| hold.weapon != weapon || hold.full.and_then(FullAttackGate::rolling_owner) != owner)
        {
            self.release_attack_hold();
        }
        let classname = s2sdk::GetEntityClassname(weapon);
        let fan = fan_enabled && owner.is_none() && crate::projectiles::knife_fire_event(classname.as_str());
        if full.is_none() && !fan {
            self.release_attack_hold();
            return None;
        }
        let hold = self.attack_hold.get_or_insert_with(|| AttackHold {
            weapon,
            primary: AttackDeadline::default(),
            secondary: AttackDeadline::default(),
            knife_fan: false,
            full,
        });
        hold.knife_fan = fan;
        hold.full = full;
        let tick = owner.map(|_| s2sdk::GetGameTickCount());
        let block = |deadline: &mut AttackDeadline, field| {
            let current = read(ptr, field);
            match tick {
                Some(tick) => deadline.block_rolling(ptr, field, current, tick),
                None => deadline.block(ptr, field, current),
            }
        };
        // Keep native reload timing intact when the gate owns primary attack.
        let reload = full.is_some()
            && read(ptr, CLIP) >= 0
            && (s2sdk::GetEntSchema2(ptr, &Str::from_str("CCSWeaponBase"), &Str::from_str(RELOAD), 0) != 0
                || read(ptr, CLIP) == 0
                || s2sdk::GetClientButtons(player.slot, 0) & IN_RELOAD != 0);
        if full.is_some() && !reload {
            self.fire_rate.cancel();
            block(&mut hold.primary, PRIMARY);
        } else {
            hold.primary.restore(Some(ptr), PRIMARY);
        }
        if fan || (full.is_some() && (!no_scope || !super::view::is_scoped_weapon(classname.as_str()))) {
            block(&mut hold.secondary, SECONDARY);
        } else {
            hold.secondary.restore(Some(ptr), SECONDARY);
        }
        fan.then_some(weapon)
    }

    pub(super) fn sample_knife_fan(
        &mut self,
        player: LivePlayer,
        settings: v2::KnifeFanSettings,
        weapon: Option<i32>,
        full: bool,
        now: f32,
    ) -> Option<i32> {
        let down = s2sdk::GetClientButtons(player.slot, 0) & IN_ATTACK2 != 0;
        let fire = self.fan_input.sample(down, weapon.is_some() && !full, now, settings.cooldown_seconds);
        weapon.filter(|_| fire)
    }

    pub(super) fn takeover(&mut self, player: LivePlayer, fast_switch: bool, ammo: Ammo) {
        self.fan_input = FanInput::default();
        if fast_switch {
            let active = s2sdk::GetClientActiveWeapon(player.slot);
            self.switch = SwitchTiming {
                active: (s2sdk::IsValidEntHandle(active) && s2sdk::GetEntityOwner(active) == player.pawn_handle).then_some(active),
                observed_at: None,
            };
        }
        self.reload_pressed = self.effective_ammo(ammo) == Ammo::SingleShot && s2sdk::GetClientButtons(player.slot, 0) & IN_RELOAD != 0;
    }

    pub(crate) fn prepare_ammo(&mut self, player: LivePlayer, round_ammo: Ammo, recovery: &mut AmmoRecovery) -> Option<plugify::Arr<i32>> {
        let rule = self.effective_ammo(round_ammo);
        if self.installed_ammo_rule != rule {
            self.retire_ammo(player, recovery);
            self.installed_ammo_rule = rule;
        }
        if rule == Ammo::Inherit {
            return None;
        }
        let inventory = crate::game::weapon_inventory(player);
        let mut index = 0;
        while index < self.ammo.len() {
            let handle = self.ammo[index].handle;
            if inventory_retains_weapon(
                owned_weapon(player, handle),
                inventory.as_ref().map(|weapons| weapons.iter().any(|weapon| *weapon == handle)),
            ) {
                index += 1;
            } else {
                recovery.retain(player, self.ammo.swap_remove(index));
            }
        }
        inventory
    }

    pub(crate) fn effective_ammo(&self, round_ammo: Ammo) -> Ammo {
        self.ammo_override.unwrap_or(round_ammo)
    }

    pub(crate) fn needs_ammo_settlement(&self, round_ammo: Ammo) -> bool {
        let rule = self.effective_ammo(round_ammo);
        rule != Ammo::Inherit || rule != self.installed_ammo_rule
    }

    fn update_single_shot(&mut self, player: LivePlayer, inventory: &plugify::Arr<i32>, recovery: &AmmoRecovery) -> PlayerResult<()> {
        let reload_pressed = s2sdk::GetClientButtons(player.slot, 0) & IN_RELOAD != 0;
        // Legacy OnReload clears the magazine only for human manual reloads, not Bot auto-reload input.
        let reload_started = reload_pressed && !self.reload_pressed && !s2sdk::IsFakeClient(player.slot);
        self.reload_pressed = reload_pressed;
        let active = s2sdk::GetClientActiveWeapon(player.slot);
        for handle in inventory.iter().copied() {
            if !owned_weapon(player, handle) || recovery.owns(handle) || !ammo_weapon(handle, Ammo::SingleShot) {
                continue;
            }
            let pointer = weapon_pointer(handle).map_err(|error| ammo_failure(handle, error))?;
            let current = ammo_counts(pointer);
            if current[0] < 0 {
                continue;
            }
            let state = self.ammo_state(handle, current, None);
            // Keep the native reload; an empty magazine is never refilled by us.
            let target = single_shot_ammo(current[0], reload_started && active == handle);
            for (index, (before, after)) in current.into_iter().zip(target).enumerate() {
                state.set(pointer, index, before, after)?;
            }
        }
        Ok(())
    }

    pub(crate) fn update_ammo(&mut self, player: LivePlayer, inventory: &plugify::Arr<i32>, recovery: &AmmoRecovery) -> PlayerResult<()> {
        let rule = self.installed_ammo_rule;
        match rule {
            Ammo::Inherit => return Ok(()),
            Ammo::SingleShot => return self.update_single_shot(player, inventory, recovery),
            _ => {}
        }
        let handle = s2sdk::GetClientActiveWeapon(player.slot);
        if !owned_weapon(player, handle) || recovery.owns(handle) {
            return Ok(());
        }
        let index = usize::from(rule == Ammo::Reserve);
        if let Some(state) = self.ammo.iter_mut().find(|state| state.handle == handle) {
            if let Some(limit) = state.limit {
                let ptr = weapon_pointer(handle).map_err(|error| ammo_failure(handle, error))?;
                state.refill(ptr, index, read(ptr, AMMO_FIELDS[index]), limit)?;
            }
            return Ok(());
        }
        if !ammo_weapon(handle, rule) {
            return Ok(());
        }
        let ptr = weapon_pointer(handle).map_err(|error| ammo_failure(handle, error))?;
        let vdata = s2sdk::GetWeaponVData(handle);
        if vdata == 0 {
            return Err(ammo_failure(handle, "weapon VData unavailable"));
        }
        let clip_size = s2sdk::GetEntSchema2(vdata, &Str::from_str(BASE_VDATA), &Str::from_str(MAX_CLIP), 0);
        let current = ammo_counts(ptr);
        if clip_size <= 0 || current[0] < 0 {
            return Ok(());
        }
        // VData and the live reserve use the same units, including spare magazines.
        let reserve_size = if rule == Ammo::Reserve {
            s2sdk::GetEntSchema2(vdata, &Str::from_str(CS_VDATA), &Str::from_str(MAX_RESERVE), 0)
        } else {
            0
        };
        let limit = refill_limit(rule, clip_size, reserve_size);
        let state = self.ammo_state(handle, current, limit);
        if let Some(limit) = limit {
            state.refill(ptr, index, current[index], limit)?;
        }
        Ok(())
    }

    fn ammo_state(&mut self, handle: i32, original: [i64; 2], limit: Option<i64>) -> &mut AmmoState {
        let index = self.ammo.iter().position(|state| state.handle == handle).unwrap_or_else(|| {
            self.ammo.push(AmmoState {
                handle,
                original,
                written: [None; 2],
                limit,
            });
            self.ammo.len() - 1
        });
        &mut self.ammo[index]
    }

    pub(super) fn update_fast_switch<'a>(&mut self, player: LivePlayer, deadlines: impl FnOnce(i32) -> AttackDeadlines<'a>) -> Result<(), Fault> {
        let active = s2sdk::GetClientActiveWeapon(player.slot);
        let owned = s2sdk::IsValidEntHandle(active)
            && s2sdk::GetEntityOwner(active) == player.pawn_handle
            && s2sdk::GetClientWeapons(player.slot).iter().any(|handle| *handle == active);
        let tick = s2sdk::GetGameTickCount();
        // Keep the initial deploy frame intact for the client's viewmodel.
        if tick < 0 || !self.switch.due(owned.then_some(active), tick) {
            return Ok(());
        }
        let pointer = weapon_pointer(active).map_err(|error| Fault::operation_for_slot("fast_switch.update", player.slot, error))?;
        let pawn = s2sdk::EntHandleToEntPointer(player.pawn_handle);
        let services = s2sdk::GetEntSchema2(pawn, &Str::from_str("CBasePlayerPawn"), &Str::from_str("m_pWeaponServices"), 0) as usize;
        if services == 0 {
            return Err(Fault::operation_for_slot("fast_switch.update", player.slot, "weapon services missing"));
        }
        let now = f64::from(s2sdk::GetGameTime());
        let [external_primary, external_secondary] = deadlines(active);
        let mut internal = self.attack_hold.as_mut().filter(|hold| hold.weapon == active);
        let primary_tick = read(pointer, PRIMARY);
        let secondary_tick = read(pointer, SECONDARY);
        let (owned_primary, owned_secondary) = internal.as_mut().map_or((None, None), |hold| {
            (hold.primary.owned_native(primary_tick), hold.secondary.owned_native(secondary_tick))
        });
        let primary = owned_primary.or_else(|| external_primary.and_then(|gate| gate.owned_native(primary_tick)));
        let secondary = owned_secondary.or_else(|| external_secondary.and_then(|gate| gate.owned_native(secondary_tick)));
        if primary.is_none() {
            write_attack_tick(pointer, PRIMARY, tick);
        }
        if secondary.is_none() {
            write_attack_tick(pointer, SECONDARY, tick);
        }
        s2sdk::SetEntSchemaFloat2(pointer, &Str::from_str(WEAPON), &Str::from_str(SECONDARY_FRACTION), 0.0, true, 0);
        s2sdk::SetEntSchemaFloat2(pointer, &Str::from_str(WEAPON), &Str::from_str(FRACTION), 0.0, true, 0);
        s2sdk::SetEntSchemaFloat2(
            services,
            &Str::from_str("CCSPlayer_WeaponServices"),
            &Str::from_str("m_flNextAttack"),
            now,
            true,
            0,
        );
        // A fire gate keeps its physical block; only its restore/readiness baseline changes.
        for native in [primary, secondary].into_iter().flatten() {
            *native = i64::from(tick);
        }
        Ok(())
    }

    fn retire_ammo(&mut self, player: LivePlayer, recovery: &mut AmmoRecovery) {
        for state in self.ammo.drain(..) {
            recovery.retain(player, state);
        }
        self.reload_pressed = false;
    }

    pub(super) fn restore(&mut self, player: LivePlayer, recovery: &mut AmmoRecovery) {
        self.retire_ammo(player, recovery);
        self.installed_ammo_rule = Ammo::Inherit;
        self.switch = SwitchTiming::default();
    }
}

fn attack_weapon_pointer(handle: i32) -> Option<usize> {
    s2sdk::IsValidEntHandle(handle).then(|| weapon_pointer(handle).ok()).flatten()
}

fn owned_weapon(player: LivePlayer, handle: i32) -> bool {
    s2sdk::IsValidEntHandle(handle) && s2sdk::GetEntityOwner(handle) == player.pawn_handle
}

fn inventory_retains_weapon(owned: bool, in_inventory: Option<bool>) -> bool {
    owned && in_inventory != Some(false)
}

fn ammo_weapon(handle: i32, rule: Ammo) -> bool {
    let classname = s2sdk::GetEntityClassname(handle);
    let name = classname.as_str();
    super::recoil::is_firearm(name) && name != "weapon_healthshot" && !(rule == Ammo::SingleShot && name == "weapon_taser")
}

fn refill_limit(rule: Ammo, clip_size: i64, reserve_size: i64) -> Option<i64> {
    let capacity = if rule == Ammo::Clip { clip_size } else { reserve_size };
    (capacity > 0).then_some(capacity)
}

fn ammo_counts(pointer: usize) -> [i64; 2] {
    AMMO_FIELDS.map(|field| read(pointer, field))
}

fn ammo_failure(handle: i32, error: impl std::fmt::Display) -> PlayerFailure {
    PlayerFailure::failed("ammo.weapon", format!("weapon={handle}: {error}"))
}

impl AmmoState {
    fn refill(&mut self, ptr: usize, index: usize, current: i64, limit: i64) -> PlayerResult<()> {
        self.set(ptr, index, current, current.max(limit))
    }

    fn set(&mut self, ptr: usize, index: usize, current: i64, target: i64) -> PlayerResult<()> {
        if self.plan_write(index, current, target) {
            match write(ptr, AMMO_FIELDS[index], target) {
                Ok(()) => self.written[index] = Some(target),
                Err((actual, error)) => {
                    if self.written[index] != Some(actual) {
                        self.written[index] = None;
                    }
                    return Err(ammo_failure(self.handle, error));
                }
            }
        }
        Ok(())
    }

    fn plan_write(&mut self, index: usize, current: i64, target: i64) -> bool {
        if current == target {
            if self.written[index] != Some(current) {
                self.written[index] = None;
            }
            return false;
        }
        if self.written[index].is_none() {
            self.original[index] = current;
        }
        true
    }

    fn restore(&mut self) -> Result<(), String> {
        if !s2sdk::IsValidEntHandle(self.handle) {
            self.written = [None; 2];
            return Ok(());
        }
        let pointer = weapon_pointer(self.handle)?;
        let mut failure = Ok(());
        for (index, field) in AMMO_FIELDS.into_iter().enumerate() {
            if self.written[index].is_some()
                && restore_value(read(pointer, field), self.written[index], self.original[index])
                && let Err((_, error)) = write(pointer, field, self.original[index])
            {
                failure = Err(error);
                continue;
            }
            self.written[index] = None;
        }
        failure
    }
}

fn single_shot_ammo(clip: i64, reload_started: bool) -> [i64; 2] {
    // Loaded weapons need no reserve: otherwise native reload keeps trying to fill a full-size magazine.
    if reload_started { [0, 1] } else { [clip.min(1), i64::from(clip == 0)] }
}

fn restore_value(current: i64, written: Option<i64>, original: i64) -> bool {
    written == Some(current) && current != original
}

fn weapon_pointer(handle: i32) -> Result<usize, String> {
    let pointer = s2sdk::EntHandleToEntPointer(handle);
    if pointer == 0 || s2sdk::EntPointerToEntHandle(pointer) != handle {
        return Err("weapon changed before ammunition/readiness access".into());
    }
    Ok(pointer)
}

pub(super) fn read(pointer: usize, field: &str) -> i64 {
    s2sdk::GetEntSchema2(pointer, &Str::from_str(WEAPON), &Str::from_str(field), 0)
}

// Attack tick fields are signed i32 in the paired SDK and written synchronously.
fn write_attack_tick(pointer: usize, field: &str, value: i32) {
    s2sdk::SetEntSchema2(pointer, &Str::from_str(WEAPON), &Str::from_str(field), i64::from(value), true, 0);
}

fn write(pointer: usize, field: &str, value: i64) -> Result<(), (i64, String)> {
    s2sdk::SetEntSchema2(pointer, &Str::from_str(WEAPON), &Str::from_str(field), value, true, 0);
    let actual = read(pointer, field);
    if actual == value {
        Ok(())
    } else {
        Err((actual, format!("{WEAPON}.{field} write failed")))
    }
}

fn probe() -> Probe {
    let mut probe = Probe::default();
    crate::capability::imports!(probe;
        __s2sdk_GetClientWeapons, __s2sdk_GetClientActiveWeapon, __s2sdk_GetEntityOwner,
        __s2sdk_GetEntityClassname, __s2sdk_IsValidEntHandle, __s2sdk_EntHandleToEntPointer,
        __s2sdk_EntPointerToEntHandle, __s2sdk_GetEntSchema2, __s2sdk_SetEntSchema2,
    );
    probe
}

fn ammo_fields_probe() -> Probe {
    let mut probe = probe();
    for field in AMMO_FIELDS {
        probe.schema(WEAPON, field);
    }
    probe.schema("CBasePlayerPawn", "m_pWeaponServices");
    probe
}

pub(crate) fn ammo_probe() -> Probe {
    let mut probe = ammo_fields_probe();
    crate::capability::imports!(probe; __s2sdk_GetWeaponVData);
    probe.schema(BASE_VDATA, MAX_CLIP);
    probe.schema(CS_VDATA, MAX_RESERVE);
    probe
}

pub(crate) fn single_shot_probe() -> Probe {
    let mut probe = ammo_fields_probe();
    crate::capability::imports!(probe; __s2sdk_GetClientButtons, __s2sdk_IsFakeClient);
    probe
}

pub(crate) fn fast_switch_probe() -> Probe {
    let mut probe = probe();
    crate::capability::imports!(probe; __s2sdk_GetGameTime, __s2sdk_GetGameTickCount, __s2sdk_GetEntSchemaFloat2, __s2sdk_SetEntSchemaFloat2);
    for field in [PRIMARY, FRACTION, SECONDARY, SECONDARY_FRACTION] {
        probe.schema(WEAPON, field);
    }
    probe.schema("CBasePlayerPawn", "m_pWeaponServices");
    probe.schema("CCSPlayer_WeaponServices", "m_flNextAttack");
    probe
}

#[cfg(test)]
mod tests {
    #[test]
    fn knife_fan_needs_a_fresh_press_after_each_cooldown() {
        let mut input = super::FanInput::default();
        assert!(!input.sample(true, true, 0.0, 2.0)); // Started with the button held.
        assert!(!input.sample(false, true, 0.1, 2.0));
        assert!(input.sample(true, true, 0.2, 2.0));
        assert!(!input.sample(false, true, 0.3, 2.0));
        assert!(!input.sample(true, true, 1.5, 2.0));
        assert!(!input.sample(true, true, 3.0, 2.0));
        assert!(!input.sample(false, true, 3.1, 2.0));
        assert!(input.sample(true, true, 3.2, 1.0));
        assert!(!input.sample(false, true, 3.3, 1.0));
        assert!(input.sample(true, true, 4.5, 1.0));
    }

    use super::*;
    use std::sync::atomic::{AtomicI64, Ordering::Relaxed};

    #[test]
    fn attack_deadlines_replicate_both_axes_and_release_only_owned_values() {
        static TICKS: [AtomicI64; 2] = [AtomicI64::new(100), AtomicI64::new(102)];
        unsafe extern "C" fn get(_: usize, _: &Str, field: &Str, _: i32) -> i64 {
            TICKS[usize::from(field.as_str() == SECONDARY)].load(Relaxed)
        }
        unsafe extern "C" fn set(_: usize, _: &Str, field: &Str, value: i64, change_state: bool, _: i32) {
            if change_state {
                TICKS[usize::from(field.as_str() == SECONDARY)].store(value, Relaxed);
            }
        }
        struct Imports(Option<s2sdk::_GetEntSchema2>, Option<s2sdk::_SetEntSchema2>);
        impl Drop for Imports {
            fn drop(&mut self) {
                unsafe {
                    s2sdk::__s2sdk_GetEntSchema2 = self.0;
                    s2sdk::__s2sdk_SetEntSchema2 = self.1;
                }
            }
        }
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        let _imports = unsafe {
            let previous = Imports(s2sdk::__s2sdk_GetEntSchema2, s2sdk::__s2sdk_SetEntSchema2);
            s2sdk::__s2sdk_GetEntSchema2 = Some(get);
            s2sdk::__s2sdk_SetEntSchema2 = Some(set);
            previous
        };
        let ptr = 1;
        let mut primary = AttackDeadline::default();
        let mut secondary = AttackDeadline::default();
        let mut existing_owner = AttackDeadline::default();
        primary.block(ptr, PRIMARY, read(ptr, PRIMARY));
        secondary.block(ptr, SECONDARY, read(ptr, SECONDARY));
        assert_eq!([read(ptr, PRIMARY), read(ptr, SECONDARY)], [BLOCKED_ATTACK_TICK; 2]);

        existing_owner.block(ptr, PRIMARY, read(ptr, PRIMARY));
        existing_owner.restore(Some(ptr), PRIMARY);
        assert_eq!(read(ptr, PRIMARY), BLOCKED_ATTACK_TICK);

        TICKS[0].store(120, Relaxed); // Native deploy rewrote primary while blocked.
        primary.block(ptr, PRIMARY, read(ptr, PRIMARY));
        TICKS[1].store(133, Relaxed); // Another owner rewrote secondary before release.
        primary.restore(Some(ptr), PRIMARY);
        secondary.restore(Some(ptr), SECONDARY);
        assert_eq!([read(ptr, PRIMARY), read(ptr, SECONDARY)], [120, 133]);
    }

    #[test]
    fn switch_waits_one_tick_and_cancels_on_holster_or_switch_back() {
        let mut timing = SwitchTiming::default();
        assert!(!timing.due(Some(42), 100));
        assert!(!timing.due(Some(42), 100));
        assert!(timing.due(Some(42), 101));
        assert!(!timing.due(Some(42), 102));
        assert!(!timing.due(Some(43), 102));
        assert!(!timing.due(Some(42), 103));
        assert!(!timing.due(None, 104));
        assert!(!timing.due(Some(42), 105));
        assert!(timing.due(Some(42), 106));
    }

    #[test]
    fn consumed_ammo_and_other_writers_are_not_overwritten_on_exit() {
        assert!(restore_value(1, Some(1), 30));
        assert!(!restore_value(0, Some(1), 30));
        assert!(!restore_value(5, Some(1), 30));
        assert!(!restore_value(1, None, 30));
    }

    #[test]
    fn observed_external_clip_revokes_the_old_receipt_even_if_a_shot_returns_to_it() {
        let mut state = AmmoState {
            handle: 42,
            original: [7, 0],
            written: [Some(30), None],
            limit: Some(30),
        };
        assert!(!state.plan_write(0, 31, 31));
        assert!(!restore_value(30, state.written[0], state.original[0]));
        let player = LivePlayer {
            slot: 2,
            controller_handle: 102,
            pawn_handle: 200,
        };
        let mut rules = WeaponRules {
            ammo: vec![state],
            ..Default::default()
        };
        let mut recovery = AmmoRecovery::default();
        rules.restore(player, &mut recovery);
        assert!(recovery.is_clean(), "drop/disable has no clip write left to undo");

        let mut rules = WeaponRules::default();
        let state = rules.ammo_state(42, [30, 0], Some(30));
        assert!(state.plan_write(0, 29, 30));
        assert_eq!(state.original[0], 29, "a new claim uses a new restoration baseline");
    }

    #[test]
    fn absent_weapon_services_do_not_mean_a_confirmed_drop() {
        assert!(inventory_retains_weapon(true, None));
        assert!(inventory_retains_weapon(true, Some(true)));
        assert!(!inventory_retains_weapon(true, Some(false)));
        assert!(!inventory_retains_weapon(false, None));
        assert!(!inventory_retains_weapon(false, Some(true)));
    }

    #[test]
    fn reserve_never_refills_a_zero_capacity_weapon() {
        assert_eq!(refill_limit(Ammo::Reserve, 1, 0), None);
        assert_eq!(refill_limit(Ammo::Clip, 1, 0), Some(1));
        assert_eq!(refill_limit(Ammo::Reserve, 30, 3), Some(3));
    }

    #[test]
    fn personal_ammo_takes_precedence_without_changing_the_round_rule() {
        let personal = WeaponRules {
            ammo_override: Some(Ammo::Clip),
            ..WeaponRules::default()
        };
        let ordinary = WeaponRules::default();
        assert_eq!(personal.effective_ammo(Ammo::Reserve), Ammo::Clip);
        assert_eq!(ordinary.effective_ammo(Ammo::Reserve), Ammo::Reserve);
    }

    #[test]
    fn single_shot_only_supplies_reserve_for_an_empty_or_requested_reload() {
        assert_eq!(single_shot_ammo(30, false), [1, 0]);
        assert_eq!(single_shot_ammo(1, false), [1, 0]);
        assert_eq!(single_shot_ammo(0, false), [0, 1]);
        assert_eq!(single_shot_ammo(1, true), [0, 1]);
    }
}
