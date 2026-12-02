// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{
    Runtime,
    leases::{Lease, Resource},
    spatial_transfer,
};
use crate::{
    damage::Damage,
    fault::{Fault, Mechanism},
    game::LivePlayer,
    imomoe_native_base as native, s2sdk,
};
use funrounds_core::{Phase, PlayerTask, PlayerTracker};
use plugify::{Str, Vec3};

pub(crate) mod stasis;

#[derive(Clone, Copy)]
pub(crate) struct Shot {
    gate: Lease,
    pub(crate) player: LivePlayer,
    weapon: i32,
    clip: i64,
    fire_time: f64,
    arrival: spatial_transfer::Arrival,
}

impl Shot {
    pub(crate) fn destination(self) -> Vec3 {
        self.arrival.origin
    }
}

struct Freeze {
    task: PlayerTask,
    player: LivePlayer,
    until: f32,
}

impl Freeze {
    fn current(&self, players: &PlayerTracker) -> bool {
        players.identity(self.player.slot) == Some(self.task.player) && LivePlayer::resolve(self.player.slot) == Some(self.player)
    }
}

#[derive(Default)]
pub(super) struct State {
    hooked: bool,
    shot: Option<Shot>,
    freezes: Vec<Freeze>,
    pub(super) stasis: stasis::State,
}

pub(super) fn capability(damage_hook: bool, reasons: &mut Vec<String>) -> bool {
    let mut probe = spatial_transfer::probe();
    crate::capability::imports!(probe;
        __s2sdk_GetClientActiveWeapon, __s2sdk_GetEntityOwner, __s2sdk_GetEntityMoveType,
        __s2sdk_SetEntityMoveType, __s2sdk_GetEntSchemaFloat2, __s2sdk_TeleportEntity,
        __s2sdk_GetGameTime,
    );
    probe.require(damage_hook, "hook:entity_damage");
    probe.schema("CWeaponTaser", "m_fFireTime");
    probe.schema("CBasePlayerWeapon", "m_iClip1");
    probe.require(attack_hook_available(), "native:Zeus primary attack");
    probe.record("chrono", reasons)
}

fn attack_hook_available() -> bool {
    unsafe {
        std::ptr::addr_of!(native::__imomoe_native_base_SetChronoAttackCallback).read().is_some()
            && native::__imomoe_native_base_HasChronoAttackSupport.is_some_and(|check| check())
    }
}

impl State {
    pub(super) fn hud(&self, task: PlayerTask, now: f32, snapshot: &mut super::hud::HudSnapshot) {
        let until = self.freezes.iter().find(|freeze| freeze.task == task).map(|freeze| freeze.until);
        snapshot.until("hud.effect.chrono", until, now);
        self.stasis.hud(task, now, snapshot);
    }

    fn hook(&mut self, enabled: bool) -> Result<(), Fault> {
        if enabled == self.hooked {
            return Ok(());
        }
        let ok =
            unsafe { native::__imomoe_native_base_SetChronoAttackCallback }.is_some_and(|apply| unsafe { apply(enabled, crate::on_chrono_attack) });
        // Failed attach/detach can retain a callback owned by this instance.
        self.hooked = enabled || !ok;
        if !ok {
            return Err(Fault::mechanism(Mechanism::ZeusAttack, "could not change native Zeus attack policy"));
        }
        Ok(())
    }

    pub(super) fn cleanup(&mut self) -> Result<(), Fault> {
        self.shot = None;
        let stasis = self.stasis.cleanup();
        self.freezes.retain(|freeze| !restore(freeze.player.pawn_handle));
        self.hook(false)?;
        if !self.freezes.is_empty() {
            return Err(Fault::mechanism(Mechanism::Chrono, "could not restore Chrono movement"));
        }
        stasis
    }

    pub(super) fn release_pawn(&mut self, pawn: i32) -> Result<(), Fault> {
        let stasis = self.stasis.release_pawn(pawn);
        let mut restored = true;
        self.freezes.retain(|freeze| {
            if freeze.player.pawn_handle != pawn {
                return true;
            }
            restored = restore(pawn);
            !restored
        });
        if !restored {
            return Err(Fault::mechanism(Mechanism::Chrono, "could not restore Chrono movement"));
        }
        stasis
    }

    fn expire(&mut self, players: &PlayerTracker, round: funrounds_core::RoundGeneration, now: f32) {
        self.freezes
            .retain(|freeze| (freeze.task.round == round && now < freeze.until && freeze.current(players)) || !restore(freeze.player.pawn_handle));
    }

    pub(super) fn is_clean(&self) -> bool {
        !self.hooked && self.shot.is_none() && self.freezes.is_empty() && self.stasis.is_clean()
    }

    pub(super) fn takeover(&mut self, task: PlayerTask, player: LivePlayer) {
        for freeze in self
            .freezes
            .iter_mut()
            .filter(|freeze| freeze.task.round == task.round && freeze.player.pawn_handle == player.pawn_handle)
        {
            freeze.task = task;
            freeze.player = player;
        }
    }

    pub(super) fn discard_map(&mut self) {
        self.shot = None;
        self.freezes.clear();
        self.stasis = stasis::State::default();
    }

    pub(super) fn release_stasis_pawn(&mut self, pawn: i32) -> Result<(), Fault> {
        self.stasis.release_pawn(pawn)
    }

    pub(super) fn owns_fire_gate(&self, task: PlayerTask) -> bool {
        self.shot.is_some_and(|shot| shot.gate.task == task) || self.stasis.owns_fire_gate(task)
    }

    pub(super) fn owns_freeze(&self, task: PlayerTask, player: LivePlayer) -> bool {
        self.freezes.iter().any(|freeze| freeze.task == task && freeze.player == player)
    }

    pub(super) fn has_stasis_state(&self) -> bool {
        !self.stasis.is_clean()
    }
}

impl Runtime {
    pub(super) fn refresh_chrono_capability(&mut self) {
        if self.faults.capabilities().chrono
            || self.faults.recovery == crate::fault::Recovery::Stopped
            || !self
                .controller
                .pending_config()
                .or(self.controller.config())
                .is_some_and(|config| config.modes.iter().any(|mode| mode.enabled && mode.chrono))
        {
            return;
        }
        let mut reasons = Vec::new();
        if capability(self.faults.capabilities().headshots, &mut reasons) && self.faults.enable_chrono() {
            self.capability_reasons.retain(|reason| !reason.starts_with("chrono:"));
            self.publish_capabilities();
        }
    }

    fn chrono_running(&self) -> bool {
        self.classic_enabled() && self.effects_ready && self.controller.phase() == Phase::Running
    }

    pub(super) fn chrono_enabled(&self) -> bool {
        self.chrono_running()
            && self.controller.current_mode().is_some_and(|mode| {
                let caps = self.faults.capabilities();
                (mode.chrono && caps.chrono) || (mode.temporal_stasis.is_some() && caps.temporal_stasis)
            })
    }

    fn transfer_enabled(&self) -> bool {
        self.chrono_running() && self.faults.capabilities().chrono && self.controller.current_mode().is_some_and(|mode| mode.chrono)
    }

    pub(super) fn update_chrono(&mut self, now: f32) -> Result<(), Fault> {
        if !self.chrono_enabled() {
            return self.chrono.cleanup();
        }
        self.chrono.hook(true)?;
        self.chrono.expire(&self.players, self.controller.generation(), now);
        Ok(())
    }

    pub(crate) fn chrono_attempt(&mut self, weapon: i32) -> bool {
        if !self.chrono_enabled() {
            return true;
        }
        let pawn = s2sdk::GetEntityOwner(weapon);
        let player = (0..s2sdk::GetMaxClients())
            .filter_map(LivePlayer::resolve)
            .find(|player| player.pawn_handle == pawn);
        let Some(player) = player else { return false };
        if self.stasis_routes_attack(player) || !self.transfer_enabled() {
            return false;
        }
        let Some(task) = self.combat_task(player) else { return false };
        if s2sdk::GetClientActiveWeapon(player.slot) != weapon
            || s2sdk::GetEntityMoveType(pawn) != s2sdk::MoveType::Walk
            || self.chrono.shot.is_some()
        {
            return false;
        }
        let Some((clip, fire_time)) = weapon_state(weapon).filter(|(clip, _)| *clip > 0) else {
            return false;
        };
        let Some(arrival) = spatial_transfer::along_view(player) else {
            self.say(player.slot, "chrono.no_arrival", &[]);
            return false;
        };
        if let Err(fault) = self.interrupt_movement_for_impulse(player) {
            self.handle_fault(fault.context("Chrono movement interruption"));
            return false;
        }
        self.chrono.shot = Some(Shot {
            gate: Lease {
                task,
                resource: Resource::FireGate,
                owner: Mechanism::Chrono,
            },
            player,
            weapon,
            clip,
            fire_time,
            arrival,
        });
        true
    }

    pub(crate) fn blocks_chrono_damage(&self, damage: &Damage) -> bool {
        self.chrono.shot.is_some_and(|shot| {
            !damage.skip_plugin_rules
                && (damage.attacker == shot.player.pawn_handle || damage.attacker == shot.player.controller_handle)
                && (damage.weapon == shot.weapon || damage.weapon_kind == 3)
        })
    }

    pub(crate) fn take_chrono_shot(&mut self, weapon: i32) -> Option<Shot> {
        let shot = self.chrono.shot.filter(|shot| shot.weapon == weapon)?;
        self.chrono.shot = None;
        if !self.chrono_current(shot) {
            return None;
        }
        let (clip, time) = weapon_state(weapon)?;
        if (clip, time) == (shot.clip, shot.fire_time) {
            return None;
        }
        if clip != shot.clip - 1 || time == shot.fire_time {
            self.handle_fault(Fault::mechanism(
                Mechanism::Chrono,
                "Zeus changed ammo or recharge without a confirmed shot",
            ));
            return None;
        }
        Some(shot)
    }

    fn chrono_current(&self, shot: Shot) -> bool {
        self.transfer_enabled()
            && LivePlayer::resolve(shot.player.slot) == Some(shot.player)
            && self.combat_task(shot.player) == Some(shot.gate.task)
            && s2sdk::IsValidEntHandle(shot.weapon)
            && s2sdk::GetEntityOwner(shot.weapon) == shot.player.pawn_handle
    }

    pub(crate) fn finish_chrono_shot(&mut self, shot: Shot, origin: Vec3) {
        if !self.chrono_current(shot) {
            return;
        }
        let pawn = shot.player.pawn_handle;
        let actual = s2sdk::GetEntityAbsOrigin(pawn);
        let offset = (actual.x - origin.x).hypot(actual.y - origin.y).hypot(actual.z - origin.z);
        let destination = (actual.x - shot.arrival.origin.x)
            .hypot(actual.y - shot.arrival.origin.y)
            .hypot(actual.z - shot.arrival.origin.z);
        if !offset.is_finite() || (offset - shot.arrival.distance).abs() > 1.0 || destination > 1.0 {
            self.handle_fault(Fault::mechanism(Mechanism::Chrono, "Zeus arrival readback failed"));
            return;
        }
        crate::sounds::tactical("funrounds.tactical.chrono_teleport", pawn, 0.0);
        if s2sdk::GetEntityMoveType(pawn) != s2sdk::MoveType::Walk {
            return;
        }
        s2sdk::SetEntityMoveType(pawn, s2sdk::MoveType::None);
        if s2sdk::GetEntityMoveType(pawn) != s2sdk::MoveType::None {
            self.handle_fault(Fault::mechanism(Mechanism::Chrono, "Zeus could not freeze movement after arrival"));
            return;
        }
        self.chrono.freezes.push(Freeze {
            task: shot.gate.task,
            player: shot.player,
            until: s2sdk::GetGameTime() + offset / 300.0,
        });
    }
}

fn weapon_state(handle: i32) -> Option<(i64, f64)> {
    let entity = s2sdk::EntHandleToEntPointer(handle);
    if entity == 0 {
        return None;
    }
    let clip = s2sdk::GetEntSchema2(entity, &Str::from_str("CBasePlayerWeapon"), &Str::from_str("m_iClip1"), 0);
    let fired = s2sdk::GetEntSchemaFloat2(entity, &Str::from_str("CWeaponTaser"), &Str::from_str("m_fFireTime"), 0);
    fired.is_finite().then_some((clip, fired))
}

fn restore(pawn: i32) -> bool {
    if !s2sdk::IsValidEntHandle(pawn) || s2sdk::GetEntityMoveType(pawn) != s2sdk::MoveType::None {
        return true;
    }
    // Admission only takes Walk and the complete handle has not changed.
    s2sdk::SetEntityMoveType(pawn, s2sdk::MoveType::Walk);
    s2sdk::GetEntityMoveType(pawn) == s2sdk::MoveType::Walk
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn same_pawn_new_life_restores_movement_and_retries_failed_writes() {
        static FROZEN: AtomicBool = AtomicBool::new(true);
        static WRITE_WORKS: AtomicBool = AtomicBool::new(false);
        unsafe extern "C" fn valid(pawn: i32) -> bool {
            pawn == 200
        }
        unsafe extern "C" fn movement(_: i32) -> s2sdk::MoveType {
            if FROZEN.load(Ordering::Relaxed) {
                s2sdk::MoveType::None
            } else {
                s2sdk::MoveType::Walk
            }
        }
        unsafe extern "C" fn write(_: i32, movement: s2sdk::MoveType) {
            if WRITE_WORKS.load(Ordering::Relaxed) {
                FROZEN.store(movement == s2sdk::MoveType::None, Ordering::Relaxed);
            }
        }
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let previous = unsafe {
            let saved = (
                s2sdk::__s2sdk_IsValidEntHandle,
                s2sdk::__s2sdk_GetEntityMoveType,
                s2sdk::__s2sdk_SetEntityMoveType,
            );
            s2sdk::__s2sdk_IsValidEntHandle = Some(valid);
            s2sdk::__s2sdk_GetEntityMoveType = Some(movement);
            s2sdk::__s2sdk_SetEntityMoveType = Some(write);
            saved
        };
        let mut players = PlayerTracker::default();
        players.connect(2);
        let player = players.spawn(2, 1, 200).unwrap();
        let round = funrounds_core::RoundController::new(None, Default::default()).unwrap().generation();
        let freeze = Freeze {
            task: PlayerTask { player, round },
            player: LivePlayer {
                slot: 2,
                controller_handle: 102,
                pawn_handle: 200,
            },
            until: 5.0,
        };
        let mut state = State {
            freezes: vec![freeze],
            ..Default::default()
        };
        assert_ne!(players.spawn(2, 2, 200).unwrap(), player);
        state.expire(&players, round, 2.0);
        let awaiting_restore = !state.is_clean() && FROZEN.load(Ordering::Relaxed);
        WRITE_WORKS.store(true, Ordering::Relaxed);
        state.expire(&players, round, 2.1);
        unsafe {
            s2sdk::__s2sdk_IsValidEntHandle = previous.0;
            s2sdk::__s2sdk_GetEntityMoveType = previous.1;
            s2sdk::__s2sdk_SetEntityMoveType = previous.2;
        }
        assert!(awaiting_restore);
        assert!(state.is_clean());
        assert!(!FROZEN.load(Ordering::Relaxed));
    }
}
