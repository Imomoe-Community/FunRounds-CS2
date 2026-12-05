// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{EventCapabilities, Runtime, shooting, spatial_transfer};
use crate::{
    game::LivePlayer,
    s2sdk::{self, CSTeam},
};
use funrounds_core::{Phase, PlayerTask};
use plugify::Str;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Requested,
    Active,
    Returning,
}

#[derive(Clone, Copy)]
struct Lease {
    caster: LivePlayer,
    target: LivePlayer,
    caster_task: PlayerTask,
    target_task: PlayerTask,
    dead_task: Option<PlayerTask>,
    original: CSTeam,
    borrowed: CSTeam,
    duration: f32,
    until: f32,
    stage: Stage,
    pending_logged: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Switch {
    target: LivePlayer,
    before: CSTeam,
    after: CSTeam,
    installing: bool,
    dead: bool,
}

#[derive(Default)]
pub(super) struct State {
    leases: HashMap<i32, Lease>,
    switching: Option<Switch>,
}

impl State {
    pub(super) fn is_clean(&self) -> bool {
        self.leases.is_empty() && self.switching.is_none()
    }

    pub(super) fn release_all(&mut self) {
        self.leases.retain(|slot, lease| {
            if lease.stage == Stage::Requested && !self.switching.is_some_and(|work| work.target.slot == *slot) {
                return false;
            }
            lease.stage = Stage::Returning;
            true
        });
    }

    pub(super) fn relinquish(&mut self, slot: i32) {
        self.leases.remove(&slot);
    }

    pub(super) fn changed_life(&mut self, slot: i32) {
        for lease in self.leases.values_mut() {
            if (lease.caster.slot == slot || lease.target.slot == slot) && lease.stage == Stage::Active {
                lease.stage = Stage::Returning;
            }
            // Requested grants revalidate both tasks before writing.
        }
    }

    pub(super) fn takeover(&mut self, slot: i32, pawn: Option<i32>) {
        self.leases.retain(|target, lease| {
            if *target == slot || pawn == Some(lease.target.pawn_handle) {
                return false;
            }
            if lease.caster.slot == slot && lease.stage == Stage::Active {
                lease.stage = Stage::Returning;
            }
            true
        });
    }
}

pub(super) fn probe(events: &EventCapabilities, reasons: &mut Vec<String>) -> bool {
    let mut probe = crate::parameters::convar_probe(["mp_teammates_are_enemies"]);
    probe.include(crate::game::bot_takeover_probe());
    probe.include(spatial_transfer::probe());
    crate::capability::imports!(probe; __s2sdk_SwitchClientTeam, __s2sdk_GetClientTeam, __s2sdk_GetClientWeapons,
        __s2sdk_GetEntityClassname, __s2sdk_GetEntityOwner, __s2sdk_FindEntityByClassname);
    probe.schema("CBaseEntity", "m_iTeamNum");
    probe.require(events.temporary_team_events, "player_team/player_spawn/player_death/disconnect");
    probe.record("temporary_team_conversion", reasons)
}

fn owns_c4(player: LivePlayer) -> bool {
    s2sdk::GetClientWeapons(player.slot).iter().copied().any(|handle| {
        s2sdk::IsValidEntHandle(handle)
            && s2sdk::GetEntityOwner(handle) == player.pawn_handle
            && s2sdk::GetEntityClassname(handle).as_str() == "weapon_c4"
    })
}

fn playing(team: CSTeam) -> bool {
    matches!(team, CSTeam::T | CSTeam::CT)
}

fn has_remaining_original_enemy(lease: Lease) -> bool {
    (0..s2sdk::GetMaxClients()).filter(|slot| *slot != lease.target.slot).any(|slot| {
        LivePlayer::resolve(slot).is_some_and(|player| player.pawn_controller().is_some()) && s2sdk::GetClientTeam(slot) == lease.original
    })
}

fn pawn_matches_team(player: LivePlayer, team: CSTeam) -> bool {
    let pointer = s2sdk::EntHandleToEntPointer(player.pawn_handle);
    pointer != 0 && s2sdk::GetEntSchema2(pointer, &Str::from_str("CBaseEntity"), &Str::from_str("m_iTeamNum"), 0) == team as i64
}

impl Runtime {
    fn team_conversion_active(&self) -> bool {
        self.effects_ready
            && self.controller.enabled()
            && self.controller.phase() == Phase::Running
            && self.controller.capabilities().temporary_team_conversion
            && self.boss.battle.is_none()
            && self.controller.current_mode().is_some_and(funrounds_core::Mode::uses_team_conversion)
            && shooting::teammates_are_friendly() == Ok(true)
    }

    fn recipe_team_conversion(&self, caster: LivePlayer, target: LivePlayer, duration: f32) -> Option<Lease> {
        if caster == target || self.team_conversions.leases.contains_key(&target.slot) || self.team_conversions.switching.is_some() {
            return None;
        }
        let original = s2sdk::GetClientTeam(target.slot);
        let borrowed = s2sdk::GetClientTeam(caster.slot);
        if !playing(original) || !playing(borrowed) || original == borrowed {
            return None;
        }
        let lease = Lease {
            caster,
            target,
            caster_task: self.combat_task(caster)?,
            target_task: self.combat_task(target)?,
            dead_task: None,
            original,
            borrowed,
            duration,
            until: 0.0,
            stage: Stage::Requested,
            pending_logged: false,
        };
        self.accepts_team_conversion(lease).ok().map(|()| lease)
    }

    pub(super) fn can_convert_for_recipe(&self, caster: LivePlayer, target: LivePlayer, duration: f32) -> bool {
        self.recipe_team_conversion(caster, target, duration).is_some()
    }

    pub(super) fn prepare_recipe_conversion(&mut self, caster: LivePlayer, target: LivePlayer, duration: f32) -> Option<Switch> {
        let lease = self.recipe_team_conversion(caster, target, duration)?;
        self.team_conversions.leases.insert(target.slot, lease);
        self.prepare_team_switch(target.slot)
    }

    pub(super) fn recipe_conversion_active(&self, target: PlayerTask) -> bool {
        self.team_conversions
            .leases
            .get(&target.player.slot)
            .is_some_and(|lease| lease.target_task == target && lease.stage == Stage::Active)
    }

    pub(super) fn rollback_recipe_conversion(&mut self, target: PlayerTask) -> Option<Switch> {
        let lease = self
            .team_conversions
            .leases
            .get_mut(&target.player.slot)
            .filter(|lease| lease.target_task == target)?;
        lease.stage = Stage::Returning;
        self.prepare_team_switch(target.player.slot)
    }

    fn accepts_team_conversion(&self, lease: Lease) -> Result<(), &'static str> {
        if !self.team_conversion_active()
            || !self.followup_life_current(lease.caster_task, lease.caster)
            || !self.followup_life_current(lease.target_task, lease.target)
            || s2sdk::GetClientTeam(lease.caster.slot) != lease.borrowed
            || s2sdk::GetClientTeam(lease.target.slot) != lease.original
            || !pawn_matches_team(lease.target, lease.original)
        {
            return Err("identity_or_team");
        }
        if !has_remaining_original_enemy(lease) {
            return Err("last_alive");
        }
        if owns_c4(lease.target) {
            return Err("c4_carrier");
        }
        if !crate::game::entity_handles("planted_c4").is_empty() {
            return Err("planted_c4");
        }
        Ok(())
    }

    fn still_owns_connection(&self, lease: Lease) -> bool {
        self.players.validates_connection(lease.target_task.player)
            && self.controllers.get(&lease.target.slot) == Some(&lease.target.controller_handle)
            && s2sdk::IsClientInGame(lease.target.slot)
            && s2sdk::PlayerSlotToEntHandle(lease.target.slot) == lease.target.controller_handle
    }

    pub(super) fn team_conversion_player_died(&mut self, slot: i32) {
        self.team_conversions.changed_life(slot);
        if let Some(lease) = self.team_conversions.leases.get_mut(&slot)
            && lease.stage == Stage::Returning
            && self
                .players
                .validates_damage_source(lease.target_task, lease.target_task.round, lease.target.pawn_handle as u32)
        {
            lease.dead_task = self.players.respawn_task(slot, self.controller.generation());
        }
    }

    fn owned_team_pawn(&self, lease: Lease, player: LivePlayer) -> bool {
        if player.controller_handle != lease.target.controller_handle {
            return false;
        }
        if lease.dead_task.is_some() {
            // A wave may replace the Pawn during the same dead life. A
            // subsequent spawn invalidates this ticket even with the old handle.
            return LivePlayer::resolve(player.slot).is_none();
        }
        player == lease.target && self.players.identity(player.slot) == Some(lease.target_task.player)
    }

    pub(super) fn original_team_for_respawn(&self, slot: i32) -> Option<CSTeam> {
        let lease = *self.team_conversions.leases.get(&slot)?;
        (lease.stage == Stage::Returning
            && self.still_owns_connection(lease)
            && lease
                .dead_task
                .is_some_and(|task| self.players.validates_respawn(task, self.controller.generation()))
            && s2sdk::GetClientTeam(slot) == lease.borrowed)
            .then_some(lease.original)
    }

    pub(crate) fn team_conversion_slots(&self) -> Vec<i32> {
        if self.team_conversions.switching.is_some() {
            return Vec::new();
        }
        let mut slots = self.team_conversions.leases.keys().copied().collect::<Vec<_>>();
        slots.sort_unstable();
        slots
    }

    pub(crate) fn prepare_team_switch(&mut self, slot: i32) -> Option<Switch> {
        if self.team_conversions.switching.is_some() {
            return None;
        }
        let lease = *self.team_conversions.leases.get(&slot)?;
        if !self.still_owns_connection(lease) || lease.dead_task.is_some_and(|task| !self.players.validates_respawn(task, task.round)) {
            self.team_conversions.relinquish(slot);
            return None;
        }
        let target = match LivePlayer::resolve_present(slot) {
            Some(player) if self.owned_team_pawn(lease, player) => match player.pawn_controller_handle() {
                Some(controller) if controller == lease.target.controller_handle => player,
                None if lease.stage != Stage::Requested => return None,
                _ => {
                    self.team_conversions.relinquish(slot);
                    return None;
                }
            },
            Some(_) => {
                self.team_conversions.relinquish(slot);
                return None;
            }
            None => {
                if lease.stage == Stage::Requested {
                    self.team_conversions.relinquish(slot);
                }
                return None;
            }
        };
        let current_team = s2sdk::GetClientTeam(slot);
        let (before, after, installing) = if lease.stage == Stage::Requested {
            if let Err(reason) = self.accepts_team_conversion(lease) {
                self.team_conversions.relinquish(slot);
                if self.diagnostics() {
                    crate::logging::emit!(Debug, "team", "team_conversion refused slot={slot} reason={reason}");
                }
                return None;
            }
            (lease.original, lease.borrowed, true)
        } else {
            if current_team != lease.borrowed {
                // A write may become visible on the controller before the live Pawn.
                if current_team == lease.original
                    && lease.stage == Stage::Returning
                    && LivePlayer::resolve(slot).is_some_and(|player| !pawn_matches_team(player, lease.original))
                {
                    return None;
                }
                self.team_conversions.relinquish(slot);
                return None;
            }
            if lease.stage == Stage::Active
                && s2sdk::GetGameTime() < lease.until
                && self.team_conversion_active()
                && self.followup_life_current(lease.caster_task, lease.caster)
                && s2sdk::GetClientTeam(lease.caster.slot) == lease.borrowed
                && self.followup_life_current(lease.target_task, lease.target)
            {
                return None;
            }
            let state = self.team_conversions.leases.get_mut(&slot)?;
            state.stage = Stage::Returning;
            if LivePlayer::resolve(slot).is_some_and(owns_c4) {
                if !state.pending_logged {
                    crate::logging::emit!(Debug, "team", "team_conversion restore pending slot={slot} reason=c4_carrier");
                }
                state.pending_logged = true;
                return None;
            }
            (lease.borrowed, lease.original, false)
        };
        let work = Switch {
            target,
            before,
            after,
            installing,
            dead: lease.dead_task.is_some(),
        };
        self.team_conversions.switching = Some(work);
        Some(work)
    }

    pub(crate) fn finish_team_switch(&mut self, work: Switch) {
        if self.team_conversions.switching.take() != Some(work) {
            return;
        }
        let slot = work.target.slot;
        let Some(lease) = self.team_conversions.leases.get(&slot).copied() else {
            return;
        };
        if !self.still_owns_connection(lease) {
            self.team_conversions.relinquish(slot);
            return;
        }
        if s2sdk::GetClientTeam(slot) != work.after {
            if work.installing {
                self.team_conversions.relinquish(slot);
                crate::logging::emit!(Warn, "team", "team_conversion refused slot={slot} reason=native_switch_not_applied");
            } else if let Some(lease) = self.team_conversions.leases.get_mut(&slot) {
                if !lease.pending_logged {
                    crate::logging::emit!(
                        Warn,
                        "team",
                        "team_conversion restore pending slot={slot} reason=native_switch_not_applied"
                    );
                }
                lease.pending_logged = true;
            }
            return;
        }
        if !work.installing {
            if LivePlayer::resolve(slot).is_some_and(|player| !pawn_matches_team(player, work.after)) {
                crate::logging::emit!(Warn, "team", "team_conversion restore pending slot={slot} reason=pawn_readback");
                return;
            }
            self.team_conversions.relinquish(slot);
            if self.diagnostics() {
                crate::logging::emit!(Debug, "team", "team_conversion restored slot={slot} team={}", work.after as i32);
            }
            return;
        }
        let valid = self.followup_life_current(lease.target_task, lease.target) && pawn_matches_team(lease.target, work.after);
        let state = self.team_conversions.leases.get_mut(&slot).expect("switch lease");
        if state.stage == Stage::Returning || !valid {
            state.stage = Stage::Returning;
            return;
        }
        state.stage = Stage::Active;
        state.until = s2sdk::GetGameTime() + state.duration;
        let until = state.until;
        if self.diagnostics() {
            crate::logging::emit!(
                Debug,
                "team",
                "team_conversion applied caster={} target={slot} {}->{} until={:.3}",
                lease.caster.slot,
                work.before as i32,
                work.after as i32,
                until
            );
        }
    }

    pub(super) fn owns_team_conversion_event(&self, slot: i32, before: i32, after: i32) -> bool {
        self.team_conversions.switching.is_some_and(|work| {
            work.target.slot == slot
                && work.before as i32 == before
                && work.after as i32 == after
                && self
                    .team_conversions
                    .leases
                    .get(&slot)
                    .is_some_and(|lease| self.still_owns_connection(*lease))
        })
    }
}

pub(crate) fn switch_team(work: Switch) {
    if work.target.pawn_controller().is_some()
        && (!work.dead || LivePlayer::resolve(work.target.slot).is_none())
        && s2sdk::GetClientTeam(work.target.slot) == work.before
    {
        s2sdk::SwitchClientTeam(work.target.slot, work.after);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
    static REVERSE: AtomicI32 = AtomicI32::new(102);
    static TEAM: AtomicI32 = AtomicI32::new(3);
    static WRITES: AtomicI32 = AtomicI32::new(0);
    unsafe extern "C" fn reverse(entity: usize, _: &Str, _: &Str, _: i32) -> i32 {
        if entity == 200 { REVERSE.load(Relaxed) } else { 105 }
    }
    unsafe extern "C" fn team(_: i32) -> CSTeam {
        if TEAM.load(Relaxed) == 2 { CSTeam::T } else { CSTeam::CT }
    }
    unsafe extern "C" fn set_team(_: i32, team: CSTeam) {
        TEAM.store(team as i32, Relaxed);
        WRITES.fetch_add(1, Relaxed);
    }
    unsafe extern "C" fn dead(_: i32) -> bool {
        false
    }
    unsafe extern "C" fn health(_: i32) -> i32 {
        0
    }

    #[test]
    fn death_return_waits_for_reverse_pawn_binding_but_not_for_a_new_owner() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        for (binding, restored) in [(102, true), (-1, true), (107, false)] {
            let (mut rt, _imports) =
                crate::runtime::tests::composed_runtime(r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C"}]}"#);
            crate::runtime::tests::add_composed_second(&mut rt);
            let target = LivePlayer::resolve(2).unwrap();
            let caster = LivePlayer::resolve(5).unwrap();
            rt.team_conversions.leases.insert(
                2,
                Lease {
                    caster,
                    target,
                    caster_task: rt.combat_task(caster).unwrap(),
                    target_task: rt.combat_task(target).unwrap(),
                    dead_task: None,
                    original: CSTeam::T,
                    borrowed: CSTeam::CT,
                    until: 100.0,
                    duration: 5.0,
                    stage: Stage::Active,
                    pending_logged: false,
                },
            );
            let previous = unsafe {
                (
                    std::ptr::replace(&raw mut s2sdk::__s2sdk_GetEntSchemaEnt2, Some(reverse)),
                    std::ptr::replace(&raw mut s2sdk::__s2sdk_GetClientTeam, Some(team)),
                    std::ptr::replace(&raw mut s2sdk::__s2sdk_SwitchClientTeam, Some(set_team)),
                    std::ptr::replace(&raw mut s2sdk::__s2sdk_IsClientAlive, Some(dead)),
                    std::ptr::replace(&raw mut s2sdk::__s2sdk_GetClientHealth, Some(health)),
                )
            };
            TEAM.store(3, Relaxed);
            WRITES.store(0, Relaxed);
            REVERSE.store(binding, Relaxed);
            rt.players.death(2);
            rt.team_conversion_player_died(2);
            if binding != 102 {
                assert!(rt.prepare_team_switch(2).is_none());
                assert_eq!(WRITES.load(Relaxed), 0);
                assert_eq!(rt.team_conversions.is_clean(), !restored);
                REVERSE.store(102, Relaxed);
            }
            if let Some(work) = rt.prepare_team_switch(2) {
                super::switch_team(work);
                rt.finish_team_switch(work);
            }
            assert_eq!(WRITES.load(Relaxed), i32::from(restored));
            assert_eq!(TEAM.load(Relaxed), if restored { 2 } else { 3 });
            assert!(rt.team_conversions.is_clean());
            assert!(rt.prepare_team_switch(2).is_none());
            unsafe {
                s2sdk::__s2sdk_GetEntSchemaEnt2 = previous.0;
                s2sdk::__s2sdk_GetClientTeam = previous.1;
                s2sdk::__s2sdk_SwitchClientTeam = previous.2;
                s2sdk::__s2sdk_IsClientAlive = previous.3;
                s2sdk::__s2sdk_GetClientHealth = previous.4;
            }
        }
    }
}
