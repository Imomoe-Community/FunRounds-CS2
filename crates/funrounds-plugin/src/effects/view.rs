// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::weapon_rules::{AttackDeadline, SECONDARY, WEAPON, read};
use crate::{
    capability::{Probe, imports},
    fault::{Fault, PlayerFailure, PlayerResult},
    game::{LivePlayer, live_entity_pointer},
    s2sdk,
};
use funrounds_core::{PlayerIdentity, RoundGeneration, v2};
use plugify::Str;

const FOV_CLASS: &str = "CBasePlayerController";
const FOV_FIELD: &str = "m_iDesiredFOV";
const HUD_CLASS: &str = "CBasePlayerPawn";
const HUD_FIELD: &str = "m_iHideHUD";
// SourceSDK HIDEHUD_ALL in CBasePlayerPawn.m_iHideHUD.
const ALL_HUD_BIT: u32 = 1 << 2;
const CROSSHAIR_HUD_BIT: u32 = 1 << 8;
const SECONDARY_BLOCK_TICKS: i32 = 4096;
const SCOPED_WEAPONS: &[&str] = &[
    "weapon_awp",
    "weapon_ssg08",
    "weapon_scar20",
    "weapon_g3sg1",
    "weapon_aug",
    "weapon_sg556",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FovSnapshot {
    controller_handle: i32,
    original: i32,
    applied: Option<i32>,
}

#[derive(Clone, Copy)]
struct CrosshairSnapshot {
    originally_hidden: bool,
    hidden_by_us: bool,
}

#[derive(Clone, Copy)]
struct AllHudSnapshot {
    originally_hidden: bool,
    hidden_by_us: bool,
}

pub(crate) struct ViewEffects {
    identity: PlayerIdentity,
    round: RoundGeneration,
    controller_handle: i32,
    fov: Option<FovSnapshot>,
    retired_fov: Vec<FovSnapshot>,
    all_hud: Option<AllHudSnapshot>,
    crosshair: Option<CrosshairSnapshot>,
    secondary: Option<(i32, AttackDeadline)>,
}

impl ViewEffects {
    pub(crate) fn capture(player: LivePlayer, identity: PlayerIdentity, round: RoundGeneration, visual: v2::VisualPack) -> PlayerResult<Self> {
        let fov = visual
            .fov
            .map(|_| {
                read_controller_value(player, FOV_CLASS, FOV_FIELD)
                    .map(|original| FovSnapshot {
                        controller_handle: player.controller_handle,
                        original,
                        applied: None,
                    })
                    .map_err(|error| PlayerFailure::failed("loadout.fov", error))
            })
            .transpose()?;
        let crosshair = visual
            .hud
            .hide_crosshair
            .then(|| {
                read_pawn_value(player, HUD_CLASS, HUD_FIELD)
                    .map(|flags| CrosshairSnapshot {
                        originally_hidden: flags as u32 & CROSSHAIR_HUD_BIT != 0,
                        hidden_by_us: false,
                    })
                    .map_err(|error| PlayerFailure::failed("loadout.crosshair", error))
            })
            .transpose()?;
        let all_hud = visual
            .hud
            .hide_all
            .then(|| {
                read_pawn_value(player, HUD_CLASS, HUD_FIELD)
                    .map(|flags| AllHudSnapshot {
                        originally_hidden: flags as u32 & ALL_HUD_BIT != 0,
                        hidden_by_us: false,
                    })
                    .map_err(|error| PlayerFailure::failed("loadout.hud", error))
            })
            .transpose()?;
        Ok(Self {
            identity,
            round,
            controller_handle: player.controller_handle,
            fov,
            retired_fov: Vec::new(),
            all_hud,
            crosshair,
            secondary: None,
        })
    }

    pub(crate) fn apply(&mut self, player: LivePlayer, round: RoundGeneration, visual: v2::VisualPack) -> PlayerResult<()> {
        if !self.is_current(player, self.identity, round) {
            return Err(PlayerFailure::stale("view effect identity changed before birth"));
        }
        if let (Some(snapshot), Some(desired)) = (&mut self.fov, visual.fov) {
            snapshot.applied = Some(desired);
            write_controller_value(player, FOV_CLASS, FOV_FIELD, desired).map_err(|error| PlayerFailure::failed("loadout.fov", error))?;
        }
        if let Some(snapshot) = &mut self.all_hud
            && !snapshot.hidden_by_us
        {
            hide_hud_bit(player, ALL_HUD_BIT, &mut snapshot.hidden_by_us).map_err(|error| PlayerFailure::failed("loadout.hud", error))?;
        }
        if let Some(snapshot) = &mut self.crosshair
            && !snapshot.hidden_by_us
        {
            hide_hud_bit(player, CROSSHAIR_HUD_BIT, &mut snapshot.hidden_by_us).map_err(|error| PlayerFailure::failed("loadout.crosshair", error))?;
        }
        Ok(())
    }

    pub(crate) fn reconfigure(&mut self, player: LivePlayer, round: RoundGeneration, visual: v2::VisualPack) -> PlayerResult<()> {
        if !self.is_current(player, self.identity, round) {
            return Err(PlayerFailure::stale("view effect identity changed before overlay update"));
        }
        match (self.fov, visual.fov) {
            (Some(mut snapshot), Some(desired)) => {
                snapshot.applied = Some(desired);
                write_controller_value(player, FOV_CLASS, FOV_FIELD, desired).map_err(|error| PlayerFailure::failed("overlay.fov", error))?;
                self.fov = Some(snapshot);
            }
            (Some(snapshot), None) => {
                restore_fov_snapshot(snapshot).map_err(|error| PlayerFailure::failed("overlay.fov", error))?;
                self.fov = None;
            }
            (None, Some(desired)) => {
                self.restore_retired_fov(Some(player.controller_handle))
                    .map_err(|error| PlayerFailure::failed("overlay.fov", error))?;
                let original = read_controller_value(player, FOV_CLASS, FOV_FIELD).map_err(|error| PlayerFailure::failed("overlay.fov", error))?;
                write_controller_value(player, FOV_CLASS, FOV_FIELD, desired).map_err(|error| PlayerFailure::failed("overlay.fov", error))?;
                self.fov = Some(FovSnapshot {
                    controller_handle: player.controller_handle,
                    original,
                    applied: Some(desired),
                });
            }
            (None, None) => {}
        }
        self.reconfigure_all_hud(player, visual.hud.hide_all)?;
        self.reconfigure_crosshair(player, visual.hud.hide_crosshair)?;
        Ok(())
    }

    fn reconfigure_all_hud(&mut self, player: LivePlayer, desired: bool) -> PlayerResult<()> {
        match (self.all_hud, desired) {
            (Some(mut snapshot), true) => {
                if !snapshot.hidden_by_us {
                    hide_hud_bit(player, ALL_HUD_BIT, &mut snapshot.hidden_by_us).map_err(|error| PlayerFailure::failed("overlay.hud", error))?;
                }
                self.all_hud = Some(snapshot);
            }
            (Some(mut snapshot), false) => {
                if snapshot.hidden_by_us {
                    restore_hud_bit(player, ALL_HUD_BIT, snapshot.originally_hidden, &mut snapshot.hidden_by_us)
                        .map_err(|error| PlayerFailure::failed("overlay.hud", error))?;
                }
                self.all_hud = None;
            }
            (None, true) => {
                let flags = read_pawn_value(player, HUD_CLASS, HUD_FIELD).map_err(|error| PlayerFailure::failed("overlay.hud", error))? as u32;
                let mut snapshot = AllHudSnapshot {
                    originally_hidden: flags & ALL_HUD_BIT != 0,
                    hidden_by_us: false,
                };
                hide_hud_bit(player, ALL_HUD_BIT, &mut snapshot.hidden_by_us).map_err(|error| PlayerFailure::failed("overlay.hud", error))?;
                self.all_hud = Some(snapshot);
            }
            (None, false) => {}
        }
        Ok(())
    }

    fn reconfigure_crosshair(&mut self, player: LivePlayer, desired: bool) -> PlayerResult<()> {
        match (self.crosshair, desired) {
            (Some(mut snapshot), true) => {
                if !snapshot.hidden_by_us {
                    hide_hud_bit(player, CROSSHAIR_HUD_BIT, &mut snapshot.hidden_by_us)
                        .map_err(|error| PlayerFailure::failed("overlay.crosshair", error))?;
                }
                self.crosshair = Some(snapshot);
            }
            (Some(mut snapshot), false) => {
                if snapshot.hidden_by_us {
                    restore_hud_bit(player, CROSSHAIR_HUD_BIT, snapshot.originally_hidden, &mut snapshot.hidden_by_us)
                        .map_err(|error| PlayerFailure::failed("overlay.crosshair", error))?;
                }
                self.crosshair = None;
            }
            (None, true) => {
                let flags = read_pawn_value(player, HUD_CLASS, HUD_FIELD).map_err(|error| PlayerFailure::failed("overlay.crosshair", error))? as u32;
                let mut snapshot = CrosshairSnapshot {
                    originally_hidden: flags & CROSSHAIR_HUD_BIT != 0,
                    hidden_by_us: false,
                };
                hide_hud_bit(player, CROSSHAIR_HUD_BIT, &mut snapshot.hidden_by_us)
                    .map_err(|error| PlayerFailure::failed("overlay.crosshair", error))?;
                self.crosshair = Some(snapshot);
            }
            (None, false) => {}
        }
        Ok(())
    }

    pub(crate) fn update(&mut self, player: LivePlayer, identity: PlayerIdentity, round: RoundGeneration, no_scope: bool) -> Result<(), Fault> {
        self.validate(player, identity, round)?;
        if let Err(error) = self.restore_retired_fov(None) {
            crate::logging::warning("player", i64::from(player.slot), "fov_restore", &error);
        }
        if no_scope {
            self.update_secondary_attack(player)?;
        } else {
            self.restore_secondary_attack();
        }
        Ok(())
    }

    pub(crate) fn release_inactive_secondary(&mut self, player: LivePlayer, identity: PlayerIdentity, round: RoundGeneration) -> Result<(), Fault> {
        self.validate(player, identity, round)?;
        if let Some((weapon, _)) = self.secondary.as_ref()
            && scoped_weapon(player) != Some(*weapon)
        {
            self.restore_secondary_attack();
        }
        Ok(())
    }

    pub(crate) fn takeover(&mut self, player: LivePlayer, identity: PlayerIdentity, round: RoundGeneration, fov: Option<i32>) -> Result<(), Fault> {
        if self.round != round || self.identity.pawn_handle != identity.pawn_handle || player.pawn_handle as u32 != identity.pawn_handle {
            return Err(Fault::cancelled("view pawn or round changed during bot takeover"));
        }

        // FOV belongs to the controller, unlike crosshair and weapon state on the pawn.
        // Restore the previous controller's owned value, then capture the new controller's
        // baseline instead of carrying the old controller snapshot across the handoff.
        let controller_changed = self.controller_handle != player.controller_handle;
        self.identity = identity;
        self.controller_handle = player.controller_handle;
        if controller_changed {
            let mut deferred_fov_error = None;
            if let Some(previous) = self.fov.take()
                && let Err(error) = restore_fov_snapshot(previous)
            {
                self.retired_fov.push(previous);
                deferred_fov_error = Some(error);
            }
            // This controller may be adopted again before a previous restore succeeds.
            self.restore_retired_fov(Some(player.controller_handle))
                .map_err(|error| Fault::operation_for_slot("fov.takeover", player.slot, error))?;
            self.fov = if fov.is_some() {
                let original = read_controller_value(player, FOV_CLASS, FOV_FIELD)
                    .map_err(|error| Fault::operation_for_slot("fov.takeover", player.slot, error))?;
                Some(FovSnapshot {
                    controller_handle: player.controller_handle,
                    original,
                    applied: None,
                })
            } else {
                None
            };
            if let (Some(snapshot), Some(desired)) = (&mut self.fov, fov) {
                write_controller_value(player, FOV_CLASS, FOV_FIELD, desired)
                    .map_err(|error| Fault::operation_for_slot("fov.takeover", player.slot, error))?;
                snapshot.applied = Some(desired);
            }
            if let Some(error) = deferred_fov_error {
                return Err(Fault::operation_for_slot("fov.takeover", player.slot, error));
            }
        }
        Ok(())
    }

    pub(crate) fn restore(&mut self) -> Result<(), String> {
        self.restore_for_owner(true, true)
    }

    pub(super) fn restore_after_life(&mut self, same_connection: bool) -> Result<(), String> {
        self.restore_for_owner(same_connection, false)
    }

    pub(super) fn owns_controller_fov(&self, handle: i32) -> bool {
        self.fov
            .iter()
            .chain(&self.retired_fov)
            .any(|snapshot| snapshot.controller_handle == handle && snapshot.applied.is_some())
    }

    pub(super) fn rebind_pawn(&mut self, player: LivePlayer, identity: PlayerIdentity) {
        self.identity = identity;
        self.controller_handle = player.controller_handle;
    }

    pub(super) fn restore_for_owner(&mut self, controller: bool, pawn: bool) -> Result<(), String> {
        let mut errors = Vec::new();
        if controller && let Err(error) = self.restore_controller_fov() {
            errors.push(error);
        }
        if pawn && let Some(player) = same_pawn(self.identity.slot, self.identity, self.controller_handle) {
            if let Some(snapshot) = &mut self.crosshair
                && snapshot.hidden_by_us
                && let Err(error) = restore_hud_bit(player, CROSSHAIR_HUD_BIT, snapshot.originally_hidden, &mut snapshot.hidden_by_us)
            {
                errors.push(error);
            }
            if let Some(snapshot) = &mut self.all_hud
                && snapshot.hidden_by_us
                && let Err(error) = restore_hud_bit(player, ALL_HUD_BIT, snapshot.originally_hidden, &mut snapshot.hidden_by_us)
            {
                errors.push(error);
            }
        }
        self.restore_secondary_attack();
        if errors.is_empty() { Ok(()) } else { Err(errors.join("; ")) }
    }

    fn restore_controller_fov(&mut self) -> Result<(), String> {
        let mut errors = Vec::new();
        if let Some(snapshot) = self.fov {
            match restore_fov_snapshot(snapshot) {
                Ok(()) => self.fov = None,
                Err(error) => errors.push(error),
            }
        }
        if let Err(error) = self.restore_retired_fov(None) {
            errors.push(error);
        }
        if errors.is_empty() { Ok(()) } else { Err(errors.join("; ")) }
    }

    fn restore_retired_fov(&mut self, only: Option<i32>) -> Result<(), String> {
        let mut errors = Vec::new();
        self.retired_fov.retain(|snapshot| {
            if only.is_some_and(|handle| snapshot.controller_handle != handle) {
                return true;
            }
            match restore_fov_snapshot(*snapshot) {
                Ok(()) => false,
                Err(error) => {
                    errors.push(error);
                    true
                }
            }
        });
        if errors.is_empty() { Ok(()) } else { Err(errors.join("; ")) }
    }

    fn is_current(&self, player: LivePlayer, identity: PlayerIdentity, round: RoundGeneration) -> bool {
        self.identity == identity
            && self.round == round
            && identity.slot == player.slot
            && identity.pawn_handle == player.pawn_handle as u32
            && LivePlayer::resolve(player.slot) == Some(player)
    }

    fn validate(&self, player: LivePlayer, identity: PlayerIdentity, round: RoundGeneration) -> Result<(), Fault> {
        self.is_current(player, identity, round)
            .then_some(())
            .ok_or_else(|| Fault::cancelled("view effect identity or round changed"))
    }

    pub(super) fn secondary_deadline(&mut self, weapon: i32) -> Option<&mut AttackDeadline> {
        self.secondary.as_mut().filter(|(held, _)| *held == weapon).map(|(_, deadline)| deadline)
    }

    fn update_secondary_attack(&mut self, player: LivePlayer) -> Result<(), Fault> {
        let active = scoped_weapon(player);
        if self.secondary.as_ref().is_some_and(|(weapon, _)| Some(*weapon) != active) {
            self.restore_secondary_attack();
        }
        let Some(active) = active else { return Ok(()) };
        let pointer = live_entity_pointer(active).ok_or_else(|| Fault::cancelled("scoped weapon handle changed before secondary-attack access"))?;
        let tick = s2sdk::GetGameTickCount();
        let (_, deadline) = self.secondary.get_or_insert_with(|| (active, AttackDeadline::default()));
        // Renew halfway through the existing hold window so normal frames don't dirty the field.
        deadline.extend(
            pointer,
            SECONDARY,
            read(pointer, SECONDARY),
            tick.saturating_add(SECONDARY_BLOCK_TICKS / 2),
            tick.saturating_add(SECONDARY_BLOCK_TICKS),
        );
        Ok(())
    }

    fn restore_secondary_attack(&mut self) {
        if let Some((weapon, mut deadline)) = self.secondary.take() {
            deadline.restore(live_entity_pointer(weapon), SECONDARY);
        }
    }
}

pub(crate) fn no_scope_probe() -> Probe {
    let mut probe = Probe::default();
    imports!(probe;
        __s2sdk_GetMaxClients, __s2sdk_IsClientInGame, __s2sdk_IsClientAlive, __s2sdk_GetClientHealth,
        __s2sdk_PlayerSlotToEntHandle, __s2sdk_GetClientPawn,
        __s2sdk_GetClientActiveWeapon, __s2sdk_GetEntityOwner, __s2sdk_GetEntityClassname,
        __s2sdk_IsValidEntHandle, __s2sdk_EntHandleToEntPointer, __s2sdk_EntPointerToEntHandle,
        __s2sdk_GetGameTickCount, __s2sdk_GetSchemaOffset, __s2sdk_GetEntSchema2, __s2sdk_GetEntSchemaEnt2,
        __s2sdk_SetEntSchema2,
    );
    probe.schema("CBasePlayerPawn", "m_hController");
    probe.schema(WEAPON, SECONDARY);
    probe
}

pub(crate) fn fov_probe() -> Probe {
    let mut probe = player_schema_probe();
    probe.schema(FOV_CLASS, FOV_FIELD);
    probe
}

pub(crate) fn crosshair_probe() -> Probe {
    hud_probe()
}

pub(crate) fn hide_all_hud_probe() -> Probe {
    hud_probe()
}

fn hud_probe() -> Probe {
    let mut probe = player_schema_probe();
    probe.schema(HUD_CLASS, HUD_FIELD);
    probe
}

fn player_schema_probe() -> Probe {
    let mut probe = Probe::default();
    imports!(probe;
        __s2sdk_GetMaxClients, __s2sdk_PlayerSlotToEntHandle, __s2sdk_GetClientPawn, __s2sdk_IsClientInGame,
        __s2sdk_IsClientAlive, __s2sdk_GetClientHealth, __s2sdk_GetEntityClassname, __s2sdk_GetSchemaOffset,
        __s2sdk_IsValidEntHandle, __s2sdk_EntHandleToEntPointer, __s2sdk_EntPointerToEntHandle,
        __s2sdk_GetEntSchema2, __s2sdk_GetEntSchemaEnt2, __s2sdk_SetEntSchema2,
    );
    probe.schema("CBasePlayerPawn", "m_hController");
    probe
}

fn controller_pointer(player: LivePlayer) -> Result<Option<usize>, String> {
    let Some(current) = same_controller(player.slot, player.controller_handle) else {
        return Ok(None);
    };
    controller_pointer_for_handle(current.controller_handle)
}

fn controller_pointer_for_handle(handle: i32) -> Result<Option<usize>, String> {
    if !s2sdk::IsValidEntHandle(handle) {
        return Ok(None);
    }
    let pointer = s2sdk::EntHandleToEntPointer(handle);
    if pointer == 0 || s2sdk::EntPointerToEntHandle(pointer) != handle {
        Err("player controller handle changed before FOV access".into())
    } else {
        Ok(Some(pointer))
    }
}

fn read_controller_handle_value(handle: i32, class: &str, field: &str) -> Result<Option<i32>, String> {
    let Some(pointer) = controller_pointer_for_handle(handle)? else {
        return Ok(None);
    };
    let value = s2sdk::GetEntSchema2(pointer, &Str::from_str(class), &Str::from_str(field), 0);
    i32::try_from(value)
        .map(Some)
        .map_err(|_| format!("invalid {class}.{field} value: {value}"))
}

fn restore_fov_snapshot(snapshot: FovSnapshot) -> Result<(), String> {
    let Some(applied) = snapshot.applied else { return Ok(()) };
    if let Some(current) = read_controller_handle_value(snapshot.controller_handle, FOV_CLASS, FOV_FIELD)?
        && owns_value(current, applied)
    {
        write_controller_handle_value(snapshot.controller_handle, FOV_CLASS, FOV_FIELD, snapshot.original)?;
    }
    Ok(())
}

fn write_controller_handle_value(handle: i32, class: &str, field: &str, value: i32) -> Result<(), String> {
    let Some(pointer) = controller_pointer_for_handle(handle)? else {
        return Ok(());
    };
    s2sdk::SetEntSchema2(pointer, &Str::from_str(class), &Str::from_str(field), i64::from(value), true, 0);
    Ok(())
}

fn pawn_pointer(player: LivePlayer) -> Result<Option<usize>, String> {
    if LivePlayer::resolve_present(player.slot) != Some(player) {
        return Ok(None);
    }
    let pointer = s2sdk::EntHandleToEntPointer(player.pawn_handle);
    if pointer == 0 || s2sdk::EntPointerToEntHandle(pointer) != player.pawn_handle {
        return Err("player pawn handle changed before HUD access".into());
    }
    Ok(Some(pointer))
}

fn same_controller(slot: i32, expected_handle: i32) -> Option<LivePlayer> {
    let current = LivePlayer::resolve_present(slot)?;
    (current.controller_handle == expected_handle).then_some(current)
}

fn same_pawn(slot: i32, identity: PlayerIdentity, controller_handle: i32) -> Option<LivePlayer> {
    LivePlayer::resolve_present(slot)
        .filter(|player| player.pawn_handle as u32 == identity.pawn_handle && player.controller_handle == controller_handle)
}

fn read_controller_value(player: LivePlayer, class: &str, field: &str) -> Result<i32, String> {
    let Some(pointer) = controller_pointer(player)? else {
        return Err("player controller unavailable".into());
    };
    let value = s2sdk::GetEntSchema2(pointer, &Str::from_str(class), &Str::from_str(field), 0);
    i32::try_from(value).map_err(|_| format!("invalid {class}.{field} value: {value}"))
}

fn write_controller_value(player: LivePlayer, class: &str, field: &str, value: i32) -> Result<(), String> {
    let Some(pointer) = controller_pointer(player)? else {
        return Err("player controller unavailable".into());
    };
    s2sdk::SetEntSchema2(pointer, &Str::from_str(class), &Str::from_str(field), i64::from(value), true, 0);
    Ok(())
}

fn read_pawn_value(player: LivePlayer, class: &str, field: &str) -> Result<i64, String> {
    let Some(pointer) = pawn_pointer(player)? else {
        return Err("player pawn unavailable".into());
    };
    Ok(s2sdk::GetEntSchema2(pointer, &Str::from_str(class), &Str::from_str(field), 0))
}

fn write_pawn_value(player: LivePlayer, class: &str, field: &str, value: i64) -> Result<(), String> {
    let Some(pointer) = pawn_pointer(player)? else {
        return Err("player pawn unavailable".into());
    };
    s2sdk::SetEntSchema2(pointer, &Str::from_str(class), &Str::from_str(field), value, true, 0);
    if read_pawn_value(player, class, field)? == value {
        Ok(())
    } else {
        Err(format!("{class}.{field} write verification failed"))
    }
}

fn scoped_weapon(player: LivePlayer) -> Option<i32> {
    let active = s2sdk::GetClientActiveWeapon(player.slot);
    (s2sdk::IsValidEntHandle(active)
        && s2sdk::GetEntityOwner(active) == player.pawn_handle
        && is_scoped_weapon(s2sdk::GetEntityClassname(active).as_str()))
    .then_some(active)
}

pub(crate) fn is_scoped_weapon(classname: &str) -> bool {
    SCOPED_WEAPONS.contains(&classname)
}

fn hud_mask(current: u32, bit: u32, hidden: bool) -> u32 {
    if hidden { current | bit } else { current & !bit }
}

fn hide_hud_bit(player: LivePlayer, bit: u32, hidden_by_us: &mut bool) -> Result<(), String> {
    if *hidden_by_us {
        return Ok(());
    }
    let flags = read_pawn_value(player, HUD_CLASS, HUD_FIELD)? as u32;
    if flags & bit != 0 {
        return Ok(());
    }
    *hidden_by_us = true;
    write_pawn_value(player, HUD_CLASS, HUD_FIELD, i64::from(hud_mask(flags, bit, true)))?;
    Ok(())
}

fn restore_hud_bit(player: LivePlayer, bit: u32, originally_hidden: bool, hidden_by_us: &mut bool) -> Result<(), String> {
    if !*hidden_by_us {
        return Ok(());
    }
    let current = read_pawn_value(player, HUD_CLASS, HUD_FIELD)? as u32;
    if current & bit == 0 {
        *hidden_by_us = false;
        return Ok(());
    }
    write_pawn_value(player, HUD_CLASS, HUD_FIELD, i64::from(hud_mask(current, bit, originally_hidden)))?;
    *hidden_by_us = false;
    Ok(())
}

fn owns_value(current: i32, applied: i32) -> bool {
    current == applied
}

#[cfg(test)]
mod tests {
    use super::*;
    use funrounds_core::v2::{self, HudPolicy, VisualPack};
    use std::sync::atomic::{AtomicI32, AtomicI64, AtomicU32, Ordering};

    fn visual(fov: Option<i32>, hide_all: bool, hide_crosshair: bool) -> VisualPack {
        VisualPack {
            fov,
            hud: HudPolicy {
                hide_all,
                hide_radar: false,
                hide_radar_override: None,
                hide_crosshair,
                hide_player_identification: None,
            },
            ..VisualPack::default()
        }
    }

    fn round() -> funrounds_core::RoundGeneration {
        v2::RoundController::new(None, v2::Capabilities::default()).unwrap().generation()
    }

    static VIEW_TEST_OLD_FOV: AtomicI32 = AtomicI32::new(90);
    static VIEW_TEST_OLD_CONTROLLER_LOOKUP_FAILS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    static VIEW_TEST_NEW_FOV: AtomicI32 = AtomicI32::new(110);
    static VIEW_TEST_OVERSIZED_FOV: AtomicI64 = AtomicI64::new(0);
    static VIEW_TEST_PLAYER_ONE_PAWN: AtomicI32 = AtomicI32::new(20);
    static VIEW_TEST_HUD_PAWN: AtomicU32 = AtomicU32::new(0);
    static VIEW_TEST_HUD_NEW_PAWN: AtomicU32 = AtomicU32::new(0);

    unsafe extern "C" fn view_test_max_clients() -> i32 {
        2
    }

    unsafe extern "C" fn view_test_in_game(slot: i32) -> bool {
        matches!(slot, 0 | 1)
    }

    unsafe extern "C" fn view_test_alive(slot: i32) -> bool {
        matches!(slot, 0 | 1)
    }

    unsafe extern "C" fn view_test_controller(slot: i32) -> i32 {
        10 + slot
    }

    unsafe extern "C" fn view_test_pawn(slot: i32) -> usize {
        match slot {
            0 => 20,
            1 => VIEW_TEST_PLAYER_ONE_PAWN.load(Ordering::Relaxed) as usize,
            _ => 0,
        }
    }

    unsafe extern "C" fn view_test_valid(handle: i32) -> bool {
        matches!(handle, 10 | 11 | 20 | 21)
    }

    unsafe extern "C" fn view_test_to_handle(pointer: usize) -> i32 {
        pointer as i32
    }

    unsafe extern "C" fn view_test_to_pointer(handle: i32) -> usize {
        if handle == 10 && VIEW_TEST_OLD_CONTROLLER_LOOKUP_FAILS.load(Ordering::Relaxed) {
            return 0;
        }
        handle as usize
    }

    unsafe extern "C" fn view_test_get_schema(entity: usize, _: &Str, field: &Str, _: i32) -> i64 {
        if VIEW_TEST_OVERSIZED_FOV.load(Ordering::Relaxed) != 0 {
            return VIEW_TEST_OVERSIZED_FOV.load(Ordering::Relaxed);
        }
        if field.as_str() == HUD_FIELD {
            return match entity {
                20 => i64::from(VIEW_TEST_HUD_PAWN.load(Ordering::Relaxed)),
                21 => i64::from(VIEW_TEST_HUD_NEW_PAWN.load(Ordering::Relaxed)),
                _ => 0,
            };
        }
        if field.as_str() != FOV_FIELD {
            return 0;
        }
        match entity {
            10 => i64::from(VIEW_TEST_OLD_FOV.load(Ordering::Relaxed)),
            11 => i64::from(VIEW_TEST_NEW_FOV.load(Ordering::Relaxed)),
            _ => -1,
        }
    }

    unsafe extern "C" fn view_test_set_schema(entity: usize, _: &Str, field: &Str, value: i64, _: bool, _: i32) {
        if field.as_str() == HUD_FIELD {
            match entity {
                20 => VIEW_TEST_HUD_PAWN.store(value as u32, Ordering::Relaxed),
                21 => VIEW_TEST_HUD_NEW_PAWN.store(value as u32, Ordering::Relaxed),
                _ => {}
            }
            return;
        }
        if field.as_str() != FOV_FIELD {
            return;
        }
        match entity {
            10 => VIEW_TEST_OLD_FOV.store(value as i32, Ordering::Relaxed),
            11 => VIEW_TEST_NEW_FOV.store(value as i32, Ordering::Relaxed),
            _ => {}
        }
    }

    fn install_view_test_imports() {
        unsafe {
            s2sdk::__s2sdk_GetMaxClients = Some(view_test_max_clients);
            s2sdk::__s2sdk_IsClientInGame = Some(view_test_in_game);
            s2sdk::__s2sdk_IsClientAlive = Some(view_test_alive);
            s2sdk::__s2sdk_PlayerSlotToEntHandle = Some(view_test_controller);
            s2sdk::__s2sdk_GetClientPawn = Some(view_test_pawn);
            s2sdk::__s2sdk_IsValidEntHandle = Some(view_test_valid);
            s2sdk::__s2sdk_EntPointerToEntHandle = Some(view_test_to_handle);
            s2sdk::__s2sdk_EntHandleToEntPointer = Some(view_test_to_pointer);
            s2sdk::__s2sdk_GetEntSchema2 = Some(view_test_get_schema);
            s2sdk::__s2sdk_SetEntSchema2 = Some(view_test_set_schema);
        }
    }

    fn remove_view_test_imports() {
        unsafe {
            s2sdk::__s2sdk_GetMaxClients = None;
            s2sdk::__s2sdk_IsClientInGame = None;
            s2sdk::__s2sdk_IsClientAlive = None;
            s2sdk::__s2sdk_PlayerSlotToEntHandle = None;
            s2sdk::__s2sdk_GetClientPawn = None;
            s2sdk::__s2sdk_IsValidEntHandle = None;
            s2sdk::__s2sdk_EntPointerToEntHandle = None;
            s2sdk::__s2sdk_EntHandleToEntPointer = None;
            s2sdk::__s2sdk_GetEntSchema2 = None;
            s2sdk::__s2sdk_SetEntSchema2 = None;
        }
    }

    #[test]
    fn scope_filter_leaves_primary_and_secondary_non_scope_actions_unmodified() {
        for name in [
            "weapon_awp",
            "weapon_ssg08",
            "weapon_scar20",
            "weapon_g3sg1",
            "weapon_aug",
            "weapon_sg556",
        ] {
            assert!(is_scoped_weapon(name), "missing scoped weapon {name}");
        }
        for name in ["weapon_deagle", "weapon_m4a1", "weapon_knife", "weapon_usp_silencer"] {
            assert!(!is_scoped_weapon(name));
        }
    }

    #[test]
    fn no_scope_renews_only_near_expiry_and_restores_latest_native_deadline() {
        use funrounds_core::PlayerTracker;
        use std::sync::atomic::Ordering::Relaxed;

        static ACTIVE: AtomicI32 = AtomicI32::new(30);
        static TICK: AtomicI32 = AtomicI32::new(100);
        static DEADLINE: AtomicI32 = AtomicI32::new(120);
        static WRITES: AtomicU32 = AtomicU32::new(0);

        unsafe extern "C" fn active(_: i32) -> i32 {
            ACTIVE.load(Relaxed)
        }
        unsafe extern "C" fn tick() -> i32 {
            TICK.load(Relaxed)
        }
        unsafe extern "C" fn owner(_: i32) -> i32 {
            20
        }
        unsafe extern "C" fn class(weapon: i32) -> Str {
            Str::from_str(if weapon == 30 { "weapon_awp" } else { "weapon_knife" })
        }
        unsafe extern "C" fn valid(handle: i32) -> bool {
            matches!(handle, 30 | 31) || unsafe { view_test_valid(handle) }
        }
        unsafe extern "C" fn read_field(entity: usize, class: &Str, field: &Str, index: i32) -> i64 {
            if entity == 30 && field.as_str() == SECONDARY {
                return i64::from(DEADLINE.load(Relaxed));
            }
            unsafe { view_test_get_schema(entity, class, field, index) }
        }
        unsafe extern "C" fn set_secondary(entity: usize, _: &Str, field: &Str, value: i64, change_state: bool, _: i32) {
            if entity == 30 && field.as_str() == SECONDARY && change_state {
                DEADLINE.store(value as i32, Relaxed);
                WRITES.fetch_add(1, Relaxed);
            }
        }

        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        install_view_test_imports();
        unsafe {
            s2sdk::__s2sdk_GetClientActiveWeapon = Some(active);
            s2sdk::__s2sdk_GetGameTickCount = Some(tick);
            s2sdk::__s2sdk_GetEntityOwner = Some(owner);
            s2sdk::__s2sdk_GetEntityClassname = Some(class);
            s2sdk::__s2sdk_IsValidEntHandle = Some(valid);
            s2sdk::__s2sdk_GetEntSchema2 = Some(read_field);
            s2sdk::__s2sdk_SetEntSchema2 = Some(set_secondary);
        }
        let round = round();
        let mut players = PlayerTracker::default();
        players.connect(0);
        let identity = players.spawn(0, 10, 20).unwrap();
        let player = LivePlayer::resolve(0).unwrap();
        let mut view = ViewEffects::capture(player, identity, round, visual(None, false, false)).unwrap();

        for at in 100..104 {
            TICK.store(at, Relaxed);
            view.update(player, identity, round, true).unwrap();
        }
        assert_eq!((DEADLINE.load(Relaxed), WRITES.load(Relaxed)), (4196, 1));

        TICK.store(2200, Relaxed);
        view.update(player, identity, round, true).unwrap();
        assert_eq!((DEADLINE.load(Relaxed), WRITES.load(Relaxed)), (6296, 2));

        DEADLINE.store(2300, Relaxed); // Native deploy / another writer updates an active weapon.
        TICK.store(2201, Relaxed);
        view.update(player, identity, round, true).unwrap();
        assert_eq!((DEADLINE.load(Relaxed), WRITES.load(Relaxed)), (6297, 3));

        ACTIVE.store(31, Relaxed);
        view.release_inactive_secondary(player, identity, round).unwrap();
        assert_eq!((DEADLINE.load(Relaxed), WRITES.load(Relaxed)), (2300, 4));

        ACTIVE.store(30, Relaxed);
        view.update(player, identity, round, true).unwrap();
        DEADLINE.store(2400, Relaxed);
        view.restore().unwrap();
        assert_eq!((DEADLINE.load(Relaxed), WRITES.load(Relaxed)), (2400, 5));

        remove_view_test_imports();
        unsafe {
            s2sdk::__s2sdk_GetClientActiveWeapon = None;
            s2sdk::__s2sdk_GetGameTickCount = None;
            s2sdk::__s2sdk_GetEntityOwner = None;
            s2sdk::__s2sdk_GetEntityClassname = None;
        }
    }

    #[test]
    fn crosshair_mask_updates_only_its_bit_and_preserves_an_originally_hidden_state() {
        let unrelated = 2048;
        let hidden = hud_mask(unrelated, CROSSHAIR_HUD_BIT, true);
        assert_eq!(hidden, unrelated | CROSSHAIR_HUD_BIT);
        assert_eq!(hud_mask(hidden, CROSSHAIR_HUD_BIT, false), unrelated);
        assert_eq!(
            hud_mask(unrelated | CROSSHAIR_HUD_BIT, CROSSHAIR_HUD_BIT, true),
            unrelated | CROSSHAIR_HUD_BIT
        );
        assert_eq!(hud_mask(unrelated, ALL_HUD_BIT, true), unrelated | ALL_HUD_BIT);
        assert_eq!(hud_mask(unrelated | ALL_HUD_BIT, ALL_HUD_BIT, false), unrelated);
        assert_eq!(hud_mask(unrelated | CROSSHAIR_HUD_BIT, ALL_HUD_BIT, false), unrelated | CROSSHAIR_HUD_BIT);
    }

    #[test]
    fn restoration_only_reclaims_values_still_equal_to_the_plugins_last_write() {
        assert!(owns_value(150, 150));
        assert!(!owns_value(90, 150));
    }

    #[test]
    fn all_hud_and_crosshair_hide_immediately_and_restore_only_owned_bits() {
        use funrounds_core::PlayerTracker;

        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        VIEW_TEST_OVERSIZED_FOV.store(0, Ordering::Relaxed);
        VIEW_TEST_PLAYER_ONE_PAWN.store(20, Ordering::Relaxed);
        let unrelated = 1 << 12;
        VIEW_TEST_HUD_PAWN.store(unrelated, Ordering::Relaxed);
        VIEW_TEST_HUD_NEW_PAWN.store(0, Ordering::Relaxed);
        install_view_test_imports();

        let round = round();
        let both_hidden = visual(None, true, true);
        let mut tracker = PlayerTracker::default();
        tracker.connect(0);
        let identity = tracker.spawn(0, 10, 20).unwrap();
        let player = LivePlayer {
            slot: 0,
            controller_handle: 10,
            pawn_handle: 20,
        };

        let mut view = ViewEffects::capture(player, identity, round, both_hidden).unwrap();
        view.apply(player, round, both_hidden).unwrap();
        assert_eq!(VIEW_TEST_HUD_PAWN.load(Ordering::Relaxed), unrelated | ALL_HUD_BIT | CROSSHAIR_HUD_BIT);

        // Simulate another owner changing an unrelated bit while both selected bits are hidden.
        let external = 1 << 15;
        VIEW_TEST_HUD_PAWN.fetch_or(external, Ordering::Relaxed);
        view.restore().unwrap();
        assert_eq!(VIEW_TEST_HUD_PAWN.load(Ordering::Relaxed), unrelated | external);
        VIEW_TEST_HUD_PAWN.fetch_or(ALL_HUD_BIT | CROSSHAIR_HUD_BIT, Ordering::Relaxed);
        view.restore().unwrap();
        assert_eq!(
            VIEW_TEST_HUD_PAWN.load(Ordering::Relaxed),
            unrelated | external | ALL_HUD_BIT | CROSSHAIR_HUD_BIT
        );

        // A later pawn captures its own baseline and leaves both pre-hidden bits alone.
        let prehidden = ALL_HUD_BIT | CROSSHAIR_HUD_BIT | (1 << 13);
        VIEW_TEST_PLAYER_ONE_PAWN.store(21, Ordering::Relaxed);
        VIEW_TEST_HUD_NEW_PAWN.store(prehidden, Ordering::Relaxed);
        tracker.connect(1);
        let new_identity = tracker.spawn(1, 11, 21).unwrap();
        let new_player = LivePlayer {
            slot: 1,
            controller_handle: 11,
            pawn_handle: 21,
        };
        let all_hidden = visual(None, true, false);
        let mut new_view = ViewEffects::capture(new_player, new_identity, round, both_hidden).unwrap();
        new_view.apply(new_player, round, both_hidden).unwrap();
        assert_eq!(VIEW_TEST_HUD_NEW_PAWN.load(Ordering::Relaxed), prehidden);
        VIEW_TEST_HUD_NEW_PAWN.fetch_or(external, Ordering::Relaxed);
        new_view.restore().unwrap();
        assert_eq!(VIEW_TEST_HUD_NEW_PAWN.load(Ordering::Relaxed), prehidden | external);

        // If another owner clears the captured bit, the effect can re-hide it, but must not
        // restore its old baseline after that owner clears the bit again.
        let mut owned_after_external_clear = ViewEffects::capture(new_player, new_identity, round, all_hidden).unwrap();
        VIEW_TEST_HUD_NEW_PAWN.store(prehidden & !ALL_HUD_BIT, Ordering::Relaxed);
        owned_after_external_clear.apply(new_player, round, all_hidden).unwrap();
        assert_eq!(VIEW_TEST_HUD_NEW_PAWN.load(Ordering::Relaxed), prehidden);
        let external_clear = (prehidden & !ALL_HUD_BIT) | external;
        VIEW_TEST_HUD_NEW_PAWN.store(external_clear, Ordering::Relaxed);
        owned_after_external_clear.restore().unwrap();
        assert_eq!(VIEW_TEST_HUD_NEW_PAWN.load(Ordering::Relaxed), external_clear);

        // Losing the bit before the first restore releases ownership as well.
        let baseline = unrelated | external;
        VIEW_TEST_HUD_PAWN.store(baseline, Ordering::Relaxed);
        let mut lost_ownership = ViewEffects::capture(player, identity, round, all_hidden).unwrap();
        lost_ownership.apply(player, round, all_hidden).unwrap();
        VIEW_TEST_HUD_PAWN.store(baseline, Ordering::Relaxed);
        lost_ownership.restore().unwrap();
        assert!(!lost_ownership.all_hud.unwrap().hidden_by_us);
        VIEW_TEST_HUD_PAWN.fetch_or(ALL_HUD_BIT, Ordering::Relaxed);
        lost_ownership.restore().unwrap();
        assert_eq!(VIEW_TEST_HUD_PAWN.load(Ordering::Relaxed), baseline | ALL_HUD_BIT);

        remove_view_test_imports();
    }

    #[test]
    fn fov_restoration_follows_controller_lifetime_not_pawn_lifetime() {
        use funrounds_core::PlayerTracker;

        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        VIEW_TEST_OLD_FOV.store(90, Ordering::Relaxed);
        VIEW_TEST_NEW_FOV.store(110, Ordering::Relaxed);
        VIEW_TEST_OVERSIZED_FOV.store(0, Ordering::Relaxed);
        VIEW_TEST_PLAYER_ONE_PAWN.store(20, Ordering::Relaxed);
        VIEW_TEST_HUD_PAWN.store(0, Ordering::Relaxed);
        VIEW_TEST_HUD_NEW_PAWN.store(1 << 12, Ordering::Relaxed);
        install_view_test_imports();

        let fov_hidden = visual(Some(135), true, false);
        let round = round();
        let mut tracker = PlayerTracker::default();
        tracker.connect(1);
        let identity = tracker.spawn(1, 11, 20).unwrap();
        let player = LivePlayer {
            slot: 1,
            controller_handle: 11,
            pawn_handle: 20,
        };

        let mut view = ViewEffects::capture(player, identity, round, fov_hidden).unwrap();
        view.apply(player, round, fov_hidden).unwrap();
        assert_eq!(VIEW_TEST_NEW_FOV.load(Ordering::Relaxed), 135);
        assert_eq!(VIEW_TEST_HUD_PAWN.load(Ordering::Relaxed), ALL_HUD_BIT);

        assert!(tracker.death(1));
        VIEW_TEST_PLAYER_ONE_PAWN.store(21, Ordering::Relaxed);
        let next_identity = tracker.spawn(1, 11, 21).unwrap();
        view.restore_after_life(true).unwrap();
        assert_eq!(VIEW_TEST_NEW_FOV.load(Ordering::Relaxed), 110);
        assert_eq!(VIEW_TEST_HUD_NEW_PAWN.load(Ordering::Relaxed), 1 << 12);

        VIEW_TEST_NEW_FOV.store(90, Ordering::Relaxed);
        let next_player = LivePlayer { pawn_handle: 21, ..player };
        let mut external_override = ViewEffects::capture(next_player, next_identity, round, fov_hidden).unwrap();
        external_override.apply(next_player, round, fov_hidden).unwrap();
        VIEW_TEST_NEW_FOV.store(120, Ordering::Relaxed);
        external_override.restore_after_life(true).unwrap();
        assert_eq!(VIEW_TEST_NEW_FOV.load(Ordering::Relaxed), 120);

        VIEW_TEST_NEW_FOV.store(90, Ordering::Relaxed);
        let mut disconnected = ViewEffects::capture(next_player, next_identity, round, fov_hidden).unwrap();
        disconnected.apply(next_player, round, fov_hidden).unwrap();
        disconnected.restore_after_life(false).unwrap();
        assert_eq!(VIEW_TEST_NEW_FOV.load(Ordering::Relaxed), 135);

        remove_view_test_imports();
    }

    #[test]
    fn takeover_restores_old_controller_fov_and_owns_new_controller_baseline() {
        use funrounds_core::PlayerTracker;

        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        crate::test_support::init_plugify_strings();
        VIEW_TEST_OLD_FOV.store(90, Ordering::Relaxed);
        VIEW_TEST_NEW_FOV.store(110, Ordering::Relaxed);
        VIEW_TEST_OVERSIZED_FOV.store(0, Ordering::Relaxed);
        VIEW_TEST_PLAYER_ONE_PAWN.store(20, Ordering::Relaxed);
        VIEW_TEST_HUD_PAWN.store(0, Ordering::Relaxed);
        VIEW_TEST_HUD_NEW_PAWN.store(0, Ordering::Relaxed);
        install_view_test_imports();

        let fov_hidden = visual(Some(135), true, false);
        let round = round();
        let mut tracker = PlayerTracker::default();
        tracker.connect(0);
        tracker.connect(1);
        let bot_identity = tracker.spawn(0, 10, 20).unwrap();
        let connection = tracker.connection_identity(1).unwrap();
        let adopted_identity = tracker.takeover_identity(connection, 20).unwrap();
        let bot = LivePlayer {
            slot: 0,
            controller_handle: 10,
            pawn_handle: 20,
        };
        let human = LivePlayer {
            slot: 1,
            controller_handle: 11,
            pawn_handle: 20,
        };
        for (external_fov, readopt) in [(None, false), (Some(125), false), (None, true)] {
            VIEW_TEST_OLD_FOV.store(90, Ordering::Relaxed);
            let mut view = ViewEffects::capture(bot, bot_identity, round, fov_hidden).unwrap();
            view.apply(bot, round, fov_hidden).unwrap();
            assert_eq!(VIEW_TEST_OLD_FOV.load(Ordering::Relaxed), 135);
            assert_eq!(VIEW_TEST_HUD_PAWN.load(Ordering::Relaxed), ALL_HUD_BIT);

            VIEW_TEST_OLD_CONTROLLER_LOOKUP_FAILS.store(true, Ordering::Relaxed);
            let error = view.takeover(human, adopted_identity, round, Some(135)).unwrap_err();
            VIEW_TEST_OLD_CONTROLLER_LOOKUP_FAILS.store(false, Ordering::Relaxed);
            assert_eq!(error.scope, crate::fault::Scope::Operation("fov.takeover"));
            assert_eq!(VIEW_TEST_OLD_FOV.load(Ordering::Relaxed), 135);
            if readopt {
                view.takeover(bot, bot_identity, round, Some(135)).unwrap();
                view.update(bot, bot_identity, round, false).unwrap();
                assert_eq!(VIEW_TEST_OLD_FOV.load(Ordering::Relaxed), 135);
                view.restore().unwrap();
                assert_eq!(VIEW_TEST_OLD_FOV.load(Ordering::Relaxed), 90);
                assert_eq!(VIEW_TEST_NEW_FOV.load(Ordering::Relaxed), 110);
                continue;
            }
            if let Some(value) = external_fov {
                VIEW_TEST_OLD_FOV.store(value, Ordering::Relaxed);
            }
            view.update(human, adopted_identity, round, false).unwrap();
            assert_eq!(VIEW_TEST_OLD_FOV.load(Ordering::Relaxed), external_fov.unwrap_or(90));
            assert!(view.retired_fov.is_empty());
            assert_eq!(VIEW_TEST_NEW_FOV.load(Ordering::Relaxed), 135);
            assert_eq!(VIEW_TEST_HUD_PAWN.load(Ordering::Relaxed), ALL_HUD_BIT);
            view.restore().unwrap();
            assert_eq!(VIEW_TEST_NEW_FOV.load(Ordering::Relaxed), 110);
            assert_eq!(VIEW_TEST_HUD_PAWN.load(Ordering::Relaxed), 0);
        }

        for restore_on_takeover in [false, true] {
            VIEW_TEST_OLD_FOV.store(90, Ordering::Relaxed);
            let mut view = ViewEffects::capture(bot, bot_identity, round, fov_hidden).unwrap();
            view.apply(bot, round, fov_hidden).unwrap();
            VIEW_TEST_OLD_CONTROLLER_LOOKUP_FAILS.store(true, Ordering::Relaxed);
            assert!(view.takeover(human, adopted_identity, round, None).is_err());
            VIEW_TEST_OLD_CONTROLLER_LOOKUP_FAILS.store(!restore_on_takeover, Ordering::Relaxed);
            let result = view.takeover(bot, bot_identity, round, None);
            VIEW_TEST_OLD_CONTROLLER_LOOKUP_FAILS.store(false, Ordering::Relaxed);
            assert_eq!(result.is_ok(), restore_on_takeover);
            assert_eq!(VIEW_TEST_OLD_FOV.load(Ordering::Relaxed), if restore_on_takeover { 90 } else { 135 });

            // No view tick before the overlay: reconfigure must settle A's old
            // receipt itself and capture 90 rather than the old installed 135.
            view.reconfigure(bot, round, visual(Some(120), true, false)).unwrap();
            assert_eq!(VIEW_TEST_OLD_FOV.load(Ordering::Relaxed), 120);
            view.restore().unwrap();
            assert_eq!(VIEW_TEST_OLD_FOV.load(Ordering::Relaxed), 90);
        }

        VIEW_TEST_OVERSIZED_FOV.store(i64::MAX, Ordering::Relaxed);
        assert_eq!(
            read_controller_handle_value(10, FOV_CLASS, FOV_FIELD),
            Err(format!("invalid {FOV_CLASS}.{FOV_FIELD} value: {}", i64::MAX))
        );
        remove_view_test_imports();
    }
}
