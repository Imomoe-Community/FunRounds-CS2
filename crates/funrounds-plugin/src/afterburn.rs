// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use funrounds_core::{PlayerTask, RoundGeneration};
use std::collections::HashMap;

use crate::game::LivePlayer;
use crate::s2sdk;
use plugify::Str;

fn attached_effect_handle(pawn: usize) -> i32 {
    s2sdk::GetEntSchemaEnt2(pawn, &Str::from_str("CBaseEntity"), &Str::from_str("m_hEffectEntity"), 0)
}

fn flame_owner_handle(flame: usize) -> i32 {
    s2sdk::GetEntSchemaEnt2(flame, &Str::from_str("CEntityFlame"), &Str::from_str("m_hEntAttached"), 0)
}

pub(crate) fn attached_effect(player: LivePlayer) -> Option<i32> {
    if LivePlayer::resolve(player.slot) != Some(player) {
        return None;
    }
    let handle = player.pawn_handle;
    if !s2sdk::IsValidEntHandle(handle) {
        return None;
    }
    let pawn = s2sdk::EntHandleToEntPointer(handle);
    if pawn == 0 || s2sdk::EntPointerToEntHandle(pawn) != handle {
        return None;
    }
    let effect = attached_effect_handle(pawn);
    (effect != -1 && s2sdk::IsValidEntHandle(effect)).then_some(effect)
}

pub(crate) fn flame_attached_to(player: LivePlayer, flame: i32) -> bool {
    if attached_effect(player) != Some(flame) || !s2sdk::IsValidEntHandle(flame) || s2sdk::GetEntityClassname(flame).as_str() != "entityflame" {
        return false;
    }
    let flame_pointer = s2sdk::EntHandleToEntPointer(flame);
    flame_pointer != 0 && s2sdk::EntPointerToEntHandle(flame_pointer) == flame && flame_owner_handle(flame_pointer) == player.pawn_handle
}

pub(crate) fn remove_flame(handle: i32) {
    if handle != -1 && s2sdk::IsValidEntHandle(handle) && s2sdk::GetEntityClassname(handle).as_str() == "entityflame" {
        s2sdk::RemoveEntity(handle);
    }
}

pub(crate) fn genuine_ground_burn(skip_plugin_rules: bool, damage_type: u32, inflictor_class: &str) -> bool {
    !skip_plugin_rules && damage_type & 8 != 0 && inflictor_class == "inferno"
}

pub(crate) fn flame_tick_damage(skip_plugin_rules: bool, damage_type: u32, inflictor_class: &str) -> bool {
    !skip_plugin_rules && damage_type & 8 != 0 && inflictor_class == "entityflame"
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Life {
    task: PlayerTask,
    player: LivePlayer,
    deadline: f64,
    flame: Option<i32>,
    ignite_pending: bool,
    waiting_external_effect: bool,
    damage_sources: [Option<(f64, funrounds_core::AfterburnSettings)>; 2],
}

#[derive(Default)]
pub(crate) struct Afterburns {
    lives: HashMap<i32, Life>,
    removals: Vec<i32>,
}

impl Afterburns {
    pub fn refresh(&mut self, task: PlayerTask, player: LivePlayer, now: f64, duration: f32) -> bool {
        if task.player.slot != player.slot
            || task.player.pawn_handle != player.pawn_handle as u32
            || !now.is_finite()
            || now < 0.0
            || !duration.is_finite()
            || duration <= 0.0
        {
            return false;
        }
        let deadline = now + f64::from(duration);
        if !deadline.is_finite() {
            return false;
        }
        match self.lives.get_mut(&player.slot) {
            Some(life) if life.task == task && life.player == player => life.deadline = life.deadline.max(deadline),
            _ => {
                self.clear_slot(player.slot);
                self.lives.insert(
                    player.slot,
                    Life {
                        task,
                        player,
                        deadline,
                        flame: None,
                        ignite_pending: false,
                        waiting_external_effect: false,
                        damage_sources: [None, None],
                    },
                );
            }
        }
        true
    }

    pub fn refresh_source(
        &mut self,
        task: PlayerTask,
        player: LivePlayer,
        now: f64,
        settings: funrounds_core::AfterburnSettings,
        hot_floor: bool,
    ) -> bool {
        if !self.refresh(task, player, now, settings.duration_seconds) {
            return false;
        }
        let life = self.matching_life_mut(task, player).expect("just refreshed life");
        life.damage_sources[usize::from(hot_floor)] = Some((now + f64::from(settings.duration_seconds), settings));
        true
    }

    pub fn tick_damage(&self, task: PlayerTask, player: LivePlayer, now: f64, health: i32) -> Option<f32> {
        self.lives
            .get(&player.slot)
            .filter(|life| life.task == task && life.player == player)?
            .damage_sources
            .iter()
            .flatten()
            .filter(|(deadline, _)| *deadline > now)
            .map(|(_, settings)| settings.tick_damage(health))
            .reduce(f32::max)
    }

    pub fn hot_floor_active(&self, task: PlayerTask, player: LivePlayer, now: f64) -> bool {
        self.lives
            .get(&player.slot)
            .is_some_and(|life| life.task == task && life.player == player && life.damage_sources[1].is_some_and(|(deadline, _)| deadline > now))
    }

    pub fn entries(&self) -> Vec<(PlayerTask, LivePlayer, f64)> {
        self.lives.values().map(|life| (life.task, life.player, life.deadline)).collect()
    }

    pub fn is_active(&self, task: PlayerTask, player: LivePlayer, now: f64) -> bool {
        self.lives
            .get(&player.slot)
            .is_some_and(|life| life.task == task && life.player == player && life.deadline > now)
    }

    pub fn queue_ignite(&mut self, task: PlayerTask, player: LivePlayer) -> bool {
        let Some(life) = self.matching_life_mut(task, player) else {
            return false;
        };
        if life.flame.is_some() || life.ignite_pending || life.waiting_external_effect {
            return false;
        }
        life.ignite_pending = true;
        true
    }

    pub fn begin_ignite(&mut self, task: PlayerTask, player: LivePlayer, now: f64) -> Option<f32> {
        let life = self.matching_life_mut(task, player)?;
        if !life.ignite_pending {
            return None;
        }
        life.ignite_pending = false;
        if !now.is_finite() || now < 0.0 || !life.deadline.is_finite() || life.deadline <= now {
            return None;
        }
        let remaining = life.deadline - now;
        (remaining > 0.0 && remaining <= f64::from(f32::MAX)).then_some(remaining as f32)
    }

    /// Returns true when the caller should queue a new ignition attempt.
    pub fn observe_attachment(&mut self, task: PlayerTask, player: LivePlayer, now: f64, attached: Option<i32>) -> bool {
        let Some(mut life) = self
            .lives
            .get(&player.slot)
            .copied()
            .filter(|life| life.task == task && life.player == player)
        else {
            return false;
        };
        if !now.is_finite() || now < 0.0 || !life.deadline.is_finite() || life.deadline <= now {
            self.clear_life(task);
            return false;
        }
        if attached.is_some() && attached == life.flame {
            life.waiting_external_effect = false;
            self.lives.insert(player.slot, life);
            return false;
        }
        let old_flame = life.flame.take();
        if attached.is_some() {
            life.waiting_external_effect = true;
            self.lives.insert(player.slot, life);
            if let Some(flame) = old_flame {
                self.queue_remove(flame);
            }
            return false;
        }
        life.waiting_external_effect = false;
        let queue = !life.ignite_pending;
        life.ignite_pending = true;
        self.lives.insert(player.slot, life);
        if let Some(flame) = old_flame {
            self.queue_remove(flame);
        }
        queue
    }

    pub fn record_flame(&mut self, task: PlayerTask, player: LivePlayer, flame: i32, now: f64) -> bool {
        let Some(mut life) = self
            .lives
            .get(&player.slot)
            .copied()
            .filter(|life| life.task == task && life.player == player)
        else {
            return false;
        };
        if flame == -1 || !now.is_finite() || life.deadline <= now {
            return false;
        }
        let previous = life.flame.replace(flame).filter(|previous| *previous != flame);
        life.ignite_pending = false;
        life.waiting_external_effect = false;
        self.lives.insert(player.slot, life);
        if let Some(previous) = previous {
            self.queue_remove(previous);
        }
        true
    }

    pub fn owns_flame(&self, task: PlayerTask, player: LivePlayer, flame: i32) -> bool {
        self.lives
            .get(&player.slot)
            .is_some_and(|life| life.task == task && life.player == player && life.flame == Some(flame))
    }

    /// Rebinds a same-pawn, same-round effect across a BOT takeover without extending its deadline.
    pub fn takeover_pawn(&mut self, task: PlayerTask, player: LivePlayer) {
        if task.player.slot != player.slot || task.player.pawn_handle != player.pawn_handle as u32 {
            return;
        }
        let Some(source_slot) = self
            .lives
            .iter()
            .find_map(|(slot, life)| (life.task.round == task.round && life.player.pawn_handle == player.pawn_handle).then_some(*slot))
        else {
            return;
        };
        let Some(life) = self.lives.remove(&source_slot) else { return };
        self.clear_slot(player.slot);
        self.lives.insert(
            player.slot,
            Life {
                task,
                player,
                ignite_pending: false,
                ..life
            },
        );
    }

    pub fn clear_life(&mut self, task: PlayerTask) {
        if self.lives.get(&task.player.slot).is_some_and(|life| life.task == task) {
            self.clear_slot(task.player.slot);
        }
    }

    pub fn clear_round(&mut self, round: RoundGeneration) {
        let slots = self
            .lives
            .iter()
            .filter_map(|(slot, life)| (life.task.round != round).then_some(*slot))
            .collect::<Vec<_>>();
        for slot in slots {
            self.clear_slot(slot);
        }
    }

    pub fn clear_all(&mut self) {
        for slot in self.lives.keys().copied().collect::<Vec<_>>() {
            self.clear_slot(slot);
        }
    }

    pub fn discard_map_state(&mut self) {
        self.lives.clear();
        self.removals.clear();
    }

    pub fn take_removals(&mut self) -> Vec<i32> {
        std::mem::take(&mut self.removals)
    }

    pub fn is_clean(&self) -> bool {
        self.lives.is_empty() && self.removals.is_empty()
    }

    fn matching_life_mut(&mut self, task: PlayerTask, player: LivePlayer) -> Option<&mut Life> {
        self.lives.get_mut(&player.slot).filter(|life| life.task == task && life.player == player)
    }

    fn clear_slot(&mut self, slot: i32) {
        if let Some(life) = self.lives.remove(&slot)
            && let Some(flame) = life.flame
        {
            self.queue_remove(flame);
        }
    }

    fn queue_remove(&mut self, flame: i32) {
        if flame != -1 && !self.removals.contains(&flame) {
            self.removals.push(flame);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use funrounds_core::{Capabilities, PlayerTracker, RoundController};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    static SCHEMA_READS: AtomicUsize = AtomicUsize::new(0);
    static SCHEMA_ELEMENT_WAS_ZERO: AtomicBool = AtomicBool::new(true);

    unsafe extern "C" fn scalar_schema_handle_read(_: usize, _: &Str, _: &Str, element: i32) -> i32 {
        if element != 0 {
            SCHEMA_ELEMENT_WAS_ZERO.store(false, Ordering::Relaxed);
        }
        SCHEMA_READS.fetch_add(1, Ordering::Relaxed);
        123
    }

    struct ResetSchemaImport;

    impl Drop for ResetSchemaImport {
        fn drop(&mut self) {
            unsafe { s2sdk::__s2sdk_GetEntSchemaEnt2 = None };
        }
    }

    fn task_for(round_number: u64, slot: i32, pawn_handle: u32) -> PlayerTask {
        let mut rounds = RoundController::new(None, Capabilities::default()).unwrap();
        for _ in 0..round_number {
            rounds.clear_active_round();
        }
        let round = rounds.generation();
        let mut players = PlayerTracker::default();
        assert!(players.connect(slot));
        let identity = players.spawn(slot, 1, pawn_handle).unwrap();
        PlayerTask { round, player: identity }
    }

    fn task(round_number: u64, pawn_handle: u32) -> PlayerTask {
        task_for(round_number, 1, pawn_handle)
    }

    fn player(pawn_handle: i32) -> LivePlayer {
        player_for(1, pawn_handle)
    }

    fn player_for(slot: i32, pawn_handle: i32) -> LivePlayer {
        LivePlayer {
            slot,
            controller_handle: 10 + slot,
            pawn_handle,
        }
    }

    #[test]
    fn scalar_effect_handle_schema_reads_use_array_element_zero() {
        let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _reset = ResetSchemaImport;
        crate::test_support::init_plugify_strings();
        SCHEMA_READS.store(0, Ordering::Relaxed);
        SCHEMA_ELEMENT_WAS_ZERO.store(true, Ordering::Relaxed);
        unsafe { s2sdk::__s2sdk_GetEntSchemaEnt2 = Some(scalar_schema_handle_read) };

        assert_eq!(attached_effect_handle(7), 123);
        assert_eq!(flame_owner_handle(8), 123);
        assert_eq!(SCHEMA_READS.load(Ordering::Relaxed), 2);
        assert!(SCHEMA_ELEMENT_WAS_ZERO.load(Ordering::Relaxed));
    }

    #[test]
    fn ground_hits_refresh_deadline_and_queue_one_ignition() {
        let task = task(4, 20);
        let player = player(20);
        let mut afterburn = Afterburns::default();
        assert!(afterburn.refresh(task, player, 3.0, 15.0));
        assert!(afterburn.queue_ignite(task, player));
        assert!(!afterburn.queue_ignite(task, player));
        assert_eq!(afterburn.begin_ignite(task, player, 4.0), Some(14.0));
        assert!(afterburn.record_flame(task, player, 30, 4.0));
        assert!(afterburn.refresh(task, player, 8.0, 15.0));
        assert_eq!(afterburn.entries(), [(task, player, 23.0)]);
        assert!(afterburn.is_active(task, player, 22.0));
        assert!(!afterburn.is_active(task, player, 23.0));
        assert!(!afterburn.is_active(
            task,
            LivePlayer {
                controller_handle: 99,
                ..player
            },
            22.0
        ));
        assert!(!afterburn.observe_attachment(task, player, 8.0, Some(30)));
        assert!(afterburn.owns_flame(task, player, 30));
    }

    #[test]
    fn hot_floor_and_inferno_share_one_flame_with_independent_damage_expiry() {
        let task = task(4, 20);
        let player = player(20);
        let mut afterburn = Afterburns::default();
        let inferno = funrounds_core::AfterburnSettings {
            duration_seconds: 15.0,
            damage_fraction: 0.01,
            minimum_damage: 1.0,
        };
        let floor = funrounds_core::AfterburnSettings {
            duration_seconds: 5.0,
            damage_fraction: 0.03,
            minimum_damage: 3.0,
        };
        assert!(afterburn.refresh_source(task, player, 0.0, inferno, false));
        assert!(afterburn.queue_ignite(task, player));
        assert_eq!(afterburn.begin_ignite(task, player, 0.0), Some(15.0));
        assert!(afterburn.record_flame(task, player, 30, 0.0));
        assert!(afterburn.refresh_source(task, player, 1.0, floor, true));
        assert_eq!(afterburn.entries(), [(task, player, 15.0)], "shorter floor burn cannot shorten inferno");
        assert!(!afterburn.queue_ignite(task, player), "only one managed flame is created");
        assert_eq!(afterburn.tick_damage(task, player, 2.0, 100), Some(3.0));
        assert_eq!(afterburn.tick_damage(task, player, 6.0, 100), Some(1.0));
        assert_eq!(afterburn.tick_damage(task, player, 15.0, 100), None);
        assert!(afterburn.take_removals().is_empty());
    }

    #[test]
    fn accepted_inferno_hit_with_delayed_damage_refreshes_before_skip_rules_replay() {
        let task = task(4, 20);
        let player = player(20);
        let mut afterburn = Afterburns::default();

        assert!(genuine_ground_burn(false, 8, "inferno"));
        assert!(afterburn.refresh(task, player, 1.0, 15.0));
        assert!(afterburn.queue_ignite(task, player));
        assert_eq!(afterburn.entries(), [(task, player, 16.0)]);

        // Another accepted ground tick refreshes even though its ignition is already queued.
        assert!(genuine_ground_burn(false, 8, "inferno"));
        assert!(afterburn.refresh(task, player, 5.0, 15.0));
        assert!(!afterburn.queue_ignite(task, player));
        assert_eq!(afterburn.entries(), [(task, player, 20.0)]);

        // DelayedDamage replays with skip_plugin_rules, so it cannot be mistaken for a new inferno contact.
        assert!(!genuine_ground_burn(true, 8, "inferno"));
        assert_eq!(afterburn.entries(), [(task, player, 20.0)]);
    }

    #[test]
    fn external_effect_is_left_alone_then_owned_flame_uses_remaining_duration() {
        let task = task(4, 20);
        let player = player(20);
        let mut afterburn = Afterburns::default();
        afterburn.refresh(task, player, 3.0, 15.0);
        assert!(!afterburn.observe_attachment(task, player, 4.0, Some(50)));
        assert!(afterburn.begin_ignite(task, player, 4.0).is_none());
        assert!(!afterburn.observe_attachment(task, player, 10.0, Some(50)));
        assert!(afterburn.observe_attachment(task, player, 12.0, None));
        assert_eq!(afterburn.begin_ignite(task, player, 12.0), Some(6.0));
        assert!(afterburn.record_flame(task, player, 30, 12.0));
        assert!(!afterburn.observe_attachment(task, player, 14.0, Some(30)));
        assert!(afterburn.observe_attachment(task, player, 15.0, None));
        assert_eq!(afterburn.take_removals(), [30]);
        assert_eq!(afterburn.begin_ignite(task, player, 15.0), Some(3.0));
    }

    #[test]
    fn life_and_round_cleanup_remove_only_owned_flame_and_takeover_preserves_it() {
        let old = task(4, 20);
        let player = player(20);
        let mut afterburn = Afterburns::default();
        afterburn.refresh(old, player, 3.0, 15.0);
        afterburn.queue_ignite(old, player);
        afterburn.begin_ignite(old, player, 3.0);
        afterburn.record_flame(old, player, 30, 3.0);

        let takeover = task_for(4, 2, 20);
        let takeover_player = player_for(2, 20);
        afterburn.takeover_pawn(takeover, takeover_player);
        assert!(!afterburn.is_active(old, player, 4.0));
        assert!(afterburn.is_active(takeover, takeover_player, 4.0));
        assert!(afterburn.owns_flame(takeover, takeover_player, 30));
        assert_eq!(afterburn.entries(), [(takeover, takeover_player, 18.0)]);

        afterburn.clear_life(takeover);
        assert_eq!(afterburn.take_removals(), [30]);
        afterburn.refresh(old, player, 3.0, 15.0);
        afterburn.queue_ignite(old, player);
        afterburn.begin_ignite(old, player, 3.0);
        afterburn.record_flame(old, player, 31, 3.0);
        afterburn.clear_round(task(1, 20).round);
        assert_eq!(afterburn.take_removals(), [31]);
        assert!(afterburn.is_clean());
    }

    #[test]
    fn only_ground_inferno_triggers_and_entityflame_requires_its_separate_owned_tick_path() {
        assert!(genuine_ground_burn(false, 8, "inferno"));
        assert!(!genuine_ground_burn(false, 0, "inferno"));
        assert!(!genuine_ground_burn(true, 8, "inferno"));
        assert!(!genuine_ground_burn(false, 8, "entityflame"));

        assert!(flame_tick_damage(false, 8, "entityflame"));
        assert!(!flame_tick_damage(false, 8, "inferno"));
        assert!(!flame_tick_damage(true, 8, "entityflame"));
    }
}
