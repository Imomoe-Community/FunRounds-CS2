// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

pub(crate) mod c4_revenge;
pub(crate) mod placement;

use super::{EngineAction, Runtime, active_combat_phase};
use crate::{
    fault::{Fault, Recovery},
    game::{self, LivePlayer},
    s2sdk,
};
use crate::{process_chicken_blast, process_chicken_eat, process_chicken_purchase, process_chicken_spawn};
use funrounds_core::{Phase, PlayerIdentity, PlayerTask, PlayerTracker, RoundGeneration};
use plugify::Str;
use rand::RngExt;
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq)]
struct PendingChickenBlastKill {
    round: RoundGeneration,
    victim: PlayerIdentity,
    tick: i32,
    damage_frame_token: Option<u64>,
    source: crate::chicken_entities::KillWeaponSource,
}

impl PendingChickenBlastKill {
    fn matches(&self, round: RoundGeneration, victim: PlayerIdentity, attacker: PlayerIdentity, tick: i32, frame_token: Option<u64>) -> bool {
        self.round == round
            && self.victim == victim
            && self.source.attacker == attacker
            && self.tick == tick
            && self.damage_frame_token.is_none_or(|expected| frame_token == Some(expected))
    }
}

fn chicken_weapon_source_readback_matches(
    source: &crate::chicken_entities::KillWeaponSource,
    owner: i32,
    inventory: &[i32],
    classname: &str,
    item_definition: u16,
) -> bool {
    owner == source.attacker.pawn_handle as i32
        && inventory.contains(&source.handle)
        && source.classname == classname
        && source.item_definition == item_definition
}

fn capture_chicken_damage_weapon_source(
    damage: crate::chicken_entities::EntityDamageSource,
    players: &PlayerTracker,
    controllers: &HashMap<i32, i32>,
) -> Option<crate::chicken_entities::KillWeaponSource> {
    let item_definition_reader = unsafe { crate::effects::__s2sdk_GetWeaponItemDefinition }.expect("required native ABI checked at startup");
    for slot in 0..s2sdk::GetMaxClients() {
        let Some(player) = LivePlayer::resolve(slot) else { continue };
        if (s2sdk::GetClientTeam(slot) as i32) < 2
            || player.pawn_handle != damage.attacker
            || controllers.get(&slot) != Some(&player.controller_handle)
        {
            continue;
        }
        let Some(attacker) = players
            .identity(slot)
            .filter(|identity| identity.pawn_handle == player.pawn_handle as u32)
        else {
            continue;
        };
        let inventory = s2sdk::GetClientWeapons(slot);
        for handle in [damage.ability, damage.inflictor] {
            if handle == -1
                || !s2sdk::IsValidEntHandle(handle)
                || s2sdk::GetEntityOwner(handle) != player.pawn_handle
                || !inventory.iter().any(|owned| *owned == handle)
            {
                continue;
            }
            let classname = s2sdk::GetEntityClassname(handle).to_string();
            if !classname.starts_with("weapon_") {
                continue;
            }
            let item_definition = unsafe { item_definition_reader(handle) };
            return Some(crate::chicken_entities::KillWeaponSource {
                attacker,
                handle,
                classname,
                item_definition,
            });
        }
    }
    None
}

pub(super) fn chicken_weapon_source_is_current(
    source: &crate::chicken_entities::KillWeaponSource,
    players: &PlayerTracker,
    controllers: &HashMap<i32, i32>,
) -> bool {
    let Some(player) = LivePlayer::resolve(source.attacker.slot) else {
        return false;
    };
    if players.identity(player.slot) != Some(source.attacker)
        || controllers.get(&player.slot) != Some(&player.controller_handle)
        || player.pawn_handle != source.attacker.pawn_handle as i32
    {
        return false;
    }
    if !s2sdk::IsValidEntHandle(source.handle) {
        return false;
    }
    let owner = s2sdk::GetEntityOwner(source.handle);
    let inventory = s2sdk::GetClientWeapons(player.slot).iter().copied().collect::<Vec<_>>();
    let classname = s2sdk::GetEntityClassname(source.handle).to_string();
    let item_definition_reader = unsafe { crate::effects::__s2sdk_GetWeaponItemDefinition }.expect("required native ABI checked at startup");
    let item_definition = unsafe { item_definition_reader(source.handle) };
    chicken_weapon_source_readback_matches(source, owner, &inventory, &classname, item_definition)
}

fn use_button_rising_edge(states: &mut HashMap<i32, (PlayerIdentity, bool)>, identity: PlayerIdentity, down: bool) -> bool {
    let rising = down && !states.get(&identity.slot).is_some_and(|(old, was_down)| *old == identity && *was_down);
    if down {
        states.insert(identity.slot, (identity, true));
    } else if states.get(&identity.slot).is_some_and(|(old, _)| *old == identity) {
        states.remove(&identity.slot);
    }
    rising
}

#[derive(Default)]
pub(super) struct State {
    pub(super) entities: crate::chicken_entities::Chickens,
    pub(super) ready: bool,
    follow_block_support: bool,
    revenge_c4: c4_revenge::State,
    pub(super) use_buttons: HashMap<i32, (PlayerIdentity, bool)>,
    pub(super) spawn_round: Option<RoundGeneration>,
    blast_kills: HashMap<i32, PendingChickenBlastKill>,
    blast_deaths: HashMap<(i32, u64), (i32, PlayerTask, i32)>,
    ended: Option<(RoundGeneration, funrounds_core::ChickenConfig)>,
    pub(super) cleanup: Vec<i32>,
    pub(super) purchases: HashMap<i32, PlayerTask>,
    placement_cache: placement::MapCache,
}

impl State {
    pub(super) fn new(ready: bool, follow_block_support: bool) -> Self {
        Self {
            ready,
            follow_block_support,
            ..Self::default()
        }
    }

    pub(super) fn set_c4_revenge_damage_hook(&mut self, ready: bool) {
        self.revenge_c4.damage_hook_ready = ready;
    }

    pub(super) fn cancel_purchase(&mut self, slot: i32, actions: &mut Vec<EngineAction>) {
        self.purchases.remove(&slot);
        actions.retain(|action| !matches!(action, EngineAction::Chicken(Action::Purchase { task, .. }) if task.player.slot == slot));
    }

    pub(super) fn cancel_purchases_for_slots(&mut self, slots: &[i32]) {
        self.purchases.retain(|slot, _| !slots.contains(slot));
    }

    pub(super) fn forget_input(&mut self, slot: i32) {
        self.use_buttons.remove(&slot);
    }

    pub(super) fn discard_map_state(&mut self) {
        self.ended = None;
        self.blast_deaths.clear();
        self.entities.discard_map_state();
        self.revenge_c4.discard_map();
        self.cleanup.clear();
        self.placement_cache.clear();
    }

    fn finish_purchase(&mut self, task: PlayerTask) {
        if self.purchases.get(&task.player.slot) == Some(&task) {
            self.purchases.remove(&task.player.slot);
        }
    }

    fn clear_round_work(&mut self, actions: &mut Vec<EngineAction>) {
        self.use_buttons.clear();
        self.purchases.clear();
        self.blast_kills.clear();
        actions.retain(|action| {
            !matches!(
                action,
                EngineAction::Chicken(
                    Action::Spawn { .. }
                        | Action::SpawnRevengeC4 { .. }
                        | Action::RevengeC4(_)
                        | Action::ResolveDeath { .. }
                        | Action::Purchase { .. }
                        | Action::Eat { .. }
                )
            )
        });
        self.spawn_round = None;
        self.revenge_c4.clear_round();
    }

    pub(super) fn clear_pending_chicken_blast_for_life(&mut self, identity: PlayerIdentity) {
        self.blast_kills
            .retain(|slot, pending| *slot != identity.slot && pending.victim != identity && pending.source.attacker != identity);
    }

    pub(super) fn clear_pending_chicken_blast_for_slot(&mut self, slot: i32) {
        self.blast_kills
            .retain(|victim, pending| *victim != slot && pending.source.attacker.slot != slot);
    }

    pub(super) fn expire_chicken_blast_kills(&mut self, tick: i32, round: RoundGeneration, players: &funrounds_core::PlayerTracker) {
        self.blast_deaths.retain(|_, (hit_tick, _, _)| *hit_tick == tick);
        self.blast_kills.retain(|slot, pending| {
            pending.tick == tick
                && pending.round == round
                && players.identity(*slot) == Some(pending.victim)
                && players.identity(pending.source.attacker.slot) == Some(pending.source.attacker)
        });
    }

    pub(super) fn cleanup_complete(&self, round_transition: bool) -> bool {
        (self.entities.is_empty() || (round_transition && (self.ended.is_some() || self.entities.has_only_active_chickens())))
            && self.cleanup.is_empty()
            && self.revenge_c4.is_clean()
    }
}

#[derive(Clone, Copy)]
struct Harm {
    task: PlayerTask,
    source: i32,
    fatal: bool,
}

thread_local! {
    static ACTIVE_HARM: std::cell::Cell<Option<Harm>> = const { std::cell::Cell::new(None) };
}

struct HarmGuard(Option<Harm>);

impl Drop for HarmGuard {
    fn drop(&mut self) {
        ACTIVE_HARM.set(self.0.take());
    }
}

pub(crate) fn settle_harm(task: PlayerTask, source: i32, action: impl FnOnce()) {
    let _scope = HarmGuard(ACTIVE_HARM.replace(Some(Harm { task, source, fatal: false })));
    action();
    if ACTIVE_HARM.get().is_some_and(|harm| !harm.fatal)
        && let Some(runtime) = crate::RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut()
    {
        runtime.record_surviving_chicken_harm(task);
    }
}

fn mark_fatal_harm(task: PlayerTask, source: i32) {
    if let Some(harm) = ACTIVE_HARM.get()
        && harm.task == task
        && harm.source == source
    {
        ACTIVE_HARM.set(Some(Harm { fatal: true, ..harm }));
    }
}

impl Runtime {
    pub(crate) fn chicken_use_configured(&self) -> bool {
        self.controller.config().is_some_and(|config| {
            config
                .chicken
                .is_some_and(|chicken| chicken.eating.enabled || chicken.revenge.c4.is_some())
        })
    }

    pub(crate) fn chicken_follow_block_supported(&self) -> bool {
        self.ordinary_chickens.follow_block_support
    }

    /// Following belongs to ordinary chicken ecology, independently from E eating.
    pub(crate) fn chicken_follow_block_desired(&self) -> bool {
        self.controller.enabled() && self.faults.recovery != Recovery::Stopped && self.ordinary_chickens_enabled()
    }

    pub(crate) fn observe_chicken_use_target(&mut self, pawn_handle: i32, target_handle: i32, in_use: bool) {
        let Some(player) = LivePlayer::resolve_pawn_owner(pawn_handle) else {
            return;
        };
        if self.controllers.get(&player.slot) != Some(&player.controller_handle) {
            return;
        }
        let Some(identity) = self
            .players
            .identity(player.slot)
            .filter(|identity| identity.pawn_handle == pawn_handle as u32)
        else {
            return;
        };
        if !in_use {
            use_button_rising_edge(&mut self.ordinary_chickens.use_buttons, identity, false);
            return;
        }
        let Some(task) = self.combat_task(player) else { return };
        if self.observe_c4_revenge_use(task, player, target_handle) {
            return;
        }
        self.discover_ordinary_chicken(target_handle);
        if !self.use_target_hook_ready
            || !self.ordinary_chickens.ready
            || !self.ordinary_chickens_enabled()
            || !self.controller.enabled()
            || !matches!(self.controller.phase(), Phase::Preparing | Phase::Running | Phase::Warmup)
            || !s2sdk::IsValidEntHandle(target_handle)
            || s2sdk::GetEntityClassname(target_handle).as_str() != "chicken"
            || !self.ordinary_chickens.entities.contains(target_handle, self.controller.generation())
        {
            return;
        }
        let Some(config) = self.controller.config().and_then(|config| config.chicken) else {
            return;
        };
        let Some(mode) = self.controller.current_mode() else { return };
        if !config.eating.enabled_for_mode(mode.world.chicken_eating) {
            return;
        }
        let current_health = s2sdk::GetClientHealth(player.slot);
        let Some(base_health) = self.chickens.base_health(task).ok() else {
            return;
        };
        // A selector may report no target before finding a chicken during the same press.
        // Only a valid consumable target spends this press; releases are polled independently.
        if self
            .ordinary_chickens
            .use_buttons
            .get(&identity.slot)
            .is_some_and(|(old, down)| *old == identity && *down)
            || !self.ordinary_chickens.entities.mark_consumed(target_handle, task.round)
        {
            return;
        }
        let now = f64::from(s2sdk::GetGameTime());
        let grudge = self.chickens.grudge(identity, &self.players);
        let outcome = match self
            .chickens
            .consume(task, (current_health, base_health), now, config, grudge, &mut self.rng)
        {
            Ok(outcome) => outcome,
            Err(_) => {
                self.ordinary_chickens.entities.release_consumed(target_handle, task.round);
                return;
            }
        };
        use_button_rising_edge(&mut self.ordinary_chickens.use_buttons, identity, true);
        self.mark_chicken_target_claimed(identity, s2sdk::GetGameTickCount(), target_handle);
        self.engine_actions.push(EngineAction::Chicken(Action::Eat {
            task,
            player,
            chicken: target_handle,
            outcome,
        }));
    }

    pub(crate) fn finish_chicken_use(&mut self, round: RoundGeneration, chicken: i32) {
        self.ordinary_chickens.entities.remove_chicken(chicken, round);
        self.public_properties.restore_model_scale(chicken);
    }

    pub(crate) fn record_surviving_chicken_harm(&mut self, task: PlayerTask) {
        if !self
            .controller
            .config()
            .and_then(|config| config.chicken)
            .is_some_and(|config| config.revenge.enabled)
        {
            return;
        }
        self.chickens.record_chicken_harm(task.player, &self.players);
        if self.diagnostics() && self.players.validates_connection(task.player) {
            crate::logging::emit!(
                Debug,
                "chicken",
                "chicken grudge actor={} harm_survived={}",
                task.player.slot,
                self.chickens.grudge(task.player, &self.players)
            );
        }
    }

    pub(super) fn observe_chicken_death(&mut self, victim: i32, attacker: i32) {
        let internal = crate::damage::take_chicken_death(victim, attacker);
        let blast = crate::damage::current_damage_frame_token()
            .and_then(|frame| self.ordinary_chickens.blast_deaths.remove(&(victim, frame)))
            .map(|(_, task, source)| (task, source));
        let Some((task, source)) = internal.map(|damage| (damage.task, damage.source)).or(blast) else {
            return;
        };
        if self.players.identity(victim) != Some(task.player)
            || !LivePlayer::resolve_present(victim).is_some_and(|live| {
                live.pawn_handle as u32 == task.player.pawn_handle && self.controllers.get(&victim) == Some(&live.controller_handle)
            })
        {
            return;
        }
        mark_fatal_harm(task, source);
        let before = self.chickens.grudge(task.player, &self.players);
        self.chickens.forgive_revenge(task.player, &self.players);
        if self.diagnostics() {
            let after = self.chickens.grudge(task.player, &self.players);
            crate::logging::emit!(Debug, "chicken", "chicken grudge victim={victim} source={source} death={before}->{after}");
        }
        if internal.is_some_and(|damage| damage.kind == crate::damage::ChickenDamageKind::Eating) {
            crate::sounds::tactical("funrounds.tactical.chicken_eat_fatal", task.player.pawn_handle as i32, 0.0);
            self.broadcast("chicken.announce.overeating", &[("player", &game::player_name(victim))]);
        }
    }

    pub(crate) fn observe_chicken_blast_frame(&mut self, damage: &crate::damage::Damage, victim: LivePlayer) {
        let Some((round, _)) = self.chicken_blast_context() else { return };
        let Some(source) = self
            .ordinary_chickens
            .entities
            .explosion_source(&[damage.inflictor, damage.attacker], round)
        else {
            return;
        };
        let Some(player) = self
            .players
            .identity(victim.slot)
            .filter(|identity| identity.pawn_handle == victim.pawn_handle as u32)
        else {
            return;
        };
        if let Some(frame) = crate::damage::current_damage_frame_token().filter(|frame| *frame != 0) {
            self.ordinary_chickens
                .blast_deaths
                .insert((victim.slot, frame), (s2sdk::GetGameTickCount(), PlayerTask { round, player }, source));
        }
    }

    pub(super) fn release_chicken_use_buttons(&mut self) {
        // The native target selector is not called on every released-input frame.
        // Button state 0 is current down state; transition masks must not keep the latch held.
        self.ordinary_chickens.use_buttons.retain(|slot, (identity, _)| {
            self.players.identity(*slot) == Some(*identity)
                && LivePlayer::resolve(*slot).is_some_and(|player| player.pawn_handle as u32 == identity.pawn_handle)
                && s2sdk::GetClientButtons(*slot, 0) & (1 << 5) != 0
        });
    }

    pub(super) fn update_chicken_digestion(&mut self, now: f64) {
        self.chickens.retain_round(self.controller.generation());
        let Some(config) = self.controller.config().and_then(|config| config.chicken) else {
            return;
        };
        if !now.is_finite() || now < 0.0 {
            return;
        }
        for slot in 0..s2sdk::GetMaxClients() {
            let Some(player) = LivePlayer::resolve(slot) else { continue };
            let Some(task) = self.combat_task(player) else { continue };
            let digestion_needed = !config.eating.enabled || matches!(self.chickens.undigested(task), Ok(count) if count > 0);
            if digestion_needed {
                let _ = self.chickens.digest_due(task, now, config);
            }
        }
    }

    pub fn take_chicken_cleanup(&mut self) -> Vec<i32> {
        let mut handles = self.ordinary_chickens.revenge_c4.take_cleanup();
        handles.append(&mut self.ordinary_chickens.cleanup);
        handles.append(&mut self.leave_chicken.take_retired());
        handles
    }

    pub fn finish_chicken_purchase(&mut self, task: PlayerTask) {
        self.ordinary_chickens.finish_purchase(task);
    }

    pub(crate) fn chicken_risk_finish_current(&self, task: PlayerTask, player: LivePlayer) -> bool {
        // The blast may synchronously end the round, but prestart invalidates it.
        self.controller.enabled()
            && self.chicken_blast_context().is_some_and(|(round, _)| task.round == round)
            && self.players.identity(player.slot) == Some(task.player)
            && self.controllers.get(&player.slot) == Some(&player.controller_handle)
            && LivePlayer::resolve(player.slot) == Some(player)
    }

    pub fn chicken_buyer_identity_current(&self, task: PlayerTask, player: LivePlayer) -> bool {
        self.on_game_thread()
            && self.players.validates_connection(task.player)
            && self.controllers.get(&player.slot) == Some(&player.controller_handle)
            && LivePlayer::resolve_present(player.slot) == Some(player)
    }

    pub(super) fn ordinary_chickens_enabled(&self) -> bool {
        self.controller.config().is_some_and(|config| config.chicken.is_some())
            && self.controller.current_mode().is_some_and(|mode| mode.world.ordinary_chickens)
    }

    pub(super) fn cleanup_ordinary_chickens(&mut self) {
        self.ordinary_chickens.ended = None;
        self.ordinary_chickens.blast_deaths.clear();
        self.clear_chicken_round_work();
        let registered = self.ordinary_chickens.entities.registered_handles();
        let chickens = self.ordinary_chickens.entities.clear();
        for handle in registered {
            self.public_properties.restore_model_scale(handle);
        }
        self.ordinary_chickens.cleanup.extend(chickens);
        crate::CHICKEN_DAMAGE_ACTIVE.store(false, std::sync::atomic::Ordering::Release);
    }

    pub(super) fn clear_chicken_round_work(&mut self) {
        self.chickens.clear_eating();
        self.ordinary_chickens.clear_round_work(&mut self.engine_actions);
    }

    pub(super) fn advance_chicken_round(&mut self, round: RoundGeneration) {
        self.ordinary_chickens.ended = None;
        self.ordinary_chickens.blast_deaths.clear();
        self.advance_chicken_round_if_alive(round, |handle| {
            if !s2sdk::IsValidEntHandle(handle) || s2sdk::GetEntityClassname(handle).as_str() != "chicken" {
                return false;
            }
            crate::chicken_entities::health(handle).is_some_and(|(health, life_state)| health > 0 && life_state == 0)
        });
    }

    pub(super) fn advance_chicken_round_if_alive(&mut self, round: RoundGeneration, alive: impl FnMut(i32) -> bool) {
        self.ordinary_chickens.blast_kills.retain(|_, pending| pending.round == round);
        let registered = self.ordinary_chickens.entities.registered_handles();
        let stale = self.ordinary_chickens.entities.advance_round(round, alive);
        for handle in registered {
            if !self.ordinary_chickens.entities.contains(handle, round) {
                self.public_properties.restore_model_scale(handle);
            }
        }
        self.ordinary_chickens.cleanup.extend(stale);
        crate::CHICKEN_DAMAGE_ACTIVE.store(
            self.ordinary_chickens.ready && self.controller.enabled() && self.ordinary_chickens_enabled(),
            std::sync::atomic::Ordering::Release,
        );
    }

    #[cfg(test)]
    pub fn track_chicken(&mut self, round: RoundGeneration, handle: i32) -> bool {
        self.track_chicken_with_scale(round, handle, None)
    }

    fn track_chicken_with_scale(&mut self, round: RoundGeneration, handle: i32, scale: Option<&funrounds_core::v2::DrawValue<f32>>) -> bool {
        if !self.ordinary_chickens.ready
            || !self.ordinary_chickens_enabled()
            || self.controller.generation() != round
            || !matches!(self.controller.phase(), Phase::Preparing | Phase::Running | Phase::Warmup)
            || !self.ordinary_chickens.entities.track(handle, round)
        {
            return false;
        }
        self.public_properties
            .scale_model(handle, super::public_properties::ScaleKind::OrdinaryChicken, scale, &mut self.rng);
        crate::CHICKEN_DAMAGE_ACTIVE.store(true, std::sync::atomic::Ordering::Release);
        true
    }

    pub(crate) fn track_placed_chicken(&mut self, round: RoundGeneration, handle: i32, origin: plugify::Vec3, scale: f32) -> bool {
        if !self.track_fixed_scale_chicken(round, handle, scale) {
            return false;
        }
        if placement::clear(origin, handle) {
            return true;
        }
        self.finish_chicken_use(round, handle);
        false
    }

    pub(crate) fn track_fixed_scale_chicken(&mut self, round: RoundGeneration, handle: i32, scale: f32) -> bool {
        let scale = funrounds_core::v2::DrawValue::Fixed(scale);
        self.track_chicken_with_scale(round, handle, Some(&scale))
    }

    pub(crate) fn chicken_retaliation_current(&self, task: PlayerTask, player: LivePlayer, chicken: i32) -> bool {
        self.combat_task(player) == Some(task) && self.chicken_blast_current(task.round, chicken)
    }

    fn discover_ordinary_chickens(&mut self) {
        if !self.ordinary_chickens.ready || !self.controller.enabled() || !self.ordinary_chickens_enabled() {
            return;
        }
        crate::CHICKEN_DAMAGE_ACTIVE.store(true, std::sync::atomic::Ordering::Release);
        let mut handle = -1;
        loop {
            let previous = handle;
            handle = s2sdk::FindEntityByClassname(handle, &Str::from_str("chicken"));
            if handle == -1 {
                break;
            }
            if handle == previous || !s2sdk::IsValidEntHandle(handle) {
                self.record_fault(Fault::operation(
                    "ordinary_chicken.enumeration",
                    format!("handle={handle} previous={previous}: repeated or invalid chicken handle"),
                ));
                break;
            }
            self.discover_ordinary_chicken(handle);
        }
    }

    fn discover_ordinary_chicken(&mut self, handle: i32) {
        if !self.ordinary_chickens.ready
            || !self.controller.enabled()
            || !self.ordinary_chickens_enabled()
            || !matches!(self.controller.phase(), Phase::Preparing | Phase::Running | Phase::Warmup)
            || self.bombs.is_carrier_chicken(handle)
            || self.chicken_revenge_protects(handle)
            || !s2sdk::IsValidEntHandle(handle)
            || s2sdk::GetEntityClassname(handle).as_str() != "chicken"
        {
            return;
        }
        if self.ordinary_chickens.entities.discover(handle, self.controller.generation()) {
            self.public_properties
                .scale_model(handle, super::public_properties::ScaleKind::OrdinaryChicken, None, &mut self.rng);
            crate::CHICKEN_DAMAGE_ACTIVE.store(true, std::sync::atomic::Ordering::Release);
        }
    }

    pub(super) fn chicken_blast_context(&self) -> Option<(RoundGeneration, funrounds_core::ChickenConfig)> {
        if !self.ordinary_chickens.ready || !self.controller.enabled() {
            return None;
        }
        if self.controller.phase() == Phase::Idle {
            return self.ordinary_chickens.ended;
        }
        if !self.ordinary_chickens_enabled() {
            return None;
        }
        self.controller.config()?.chicken.map(|config| (self.controller.generation(), config))
    }

    pub(super) fn retain_ended_chickens(&mut self, context: Option<(RoundGeneration, funrounds_core::ChickenConfig)>) {
        self.ordinary_chickens.ended = context;
    }

    pub(super) fn has_ended_chickens(&self) -> bool {
        self.ordinary_chickens.ended.is_some()
    }

    pub(super) fn close_ended_chickens(&mut self) {
        if self.ordinary_chickens.ended.is_some() {
            self.advance_chicken_round(self.controller.generation());
        }
    }

    pub fn track_chicken_explosion(&mut self, round: RoundGeneration, handle: i32, source: i32) -> bool {
        self.chicken_blast_current(round, source) && self.ordinary_chickens.entities.track_explosion(handle, round, source)
    }

    pub fn finish_chicken_explosion(&mut self, round: RoundGeneration, handle: i32) {
        self.ordinary_chickens.entities.remove_explosion(handle, round);
    }

    pub fn chicken_blast_damage(&self, damage: &crate::damage::Damage) -> bool {
        self.chicken_blast_context().is_some_and(|(round, _)| {
            self.ordinary_chickens
                .entities
                .explosion_source(&[damage.inflictor, damage.attacker], round)
                .is_some()
        })
    }

    pub(crate) fn observe_chicken_blast_player_damage(&mut self, damage: &crate::damage::Damage, players: &game::DamagePlayers) {
        let Some(victim) = players.victim else { return };
        let Some(victim_identity) = self
            .players
            .identity(victim.slot)
            .filter(|identity| identity.pawn_handle == victim.pawn_handle as u32)
        else {
            self.ordinary_chickens.blast_kills.remove(&victim.slot);
            return;
        };
        let round = self.controller.generation();
        if !self.classic_round()
            || !active_combat_phase(self.controller.phase())
            || !self.ordinary_chickens_enabled()
            || !self.chicken_blast_damage(damage)
        {
            self.ordinary_chickens.blast_kills.remove(&victim.slot);
            return;
        }
        let Some(source) = self
            .ordinary_chickens
            .entities
            .blast_kill_weapon_source(&[damage.inflictor, damage.attacker, damage.weapon], round)
        else {
            self.ordinary_chickens.blast_kills.remove(&victim.slot);
            return;
        };
        if !chicken_weapon_source_is_current(&source, &self.players, &self.controllers) {
            self.ordinary_chickens.blast_kills.remove(&victim.slot);
            return;
        }
        self.ordinary_chickens.blast_kills.insert(
            victim.slot,
            PendingChickenBlastKill {
                round,
                victim: victim_identity,
                tick: s2sdk::GetGameTickCount(),
                damage_frame_token: crate::damage::current_damage_frame_token().filter(|token| *token != 0),
                source,
            },
        );
    }

    pub(super) fn take_chicken_blast_kill_weapon(
        &mut self,
        victim_slot: i32,
        attacker_slot: i32,
    ) -> Option<crate::chicken_entities::KillWeaponSource> {
        let pending = self.ordinary_chickens.blast_kills.remove(&victim_slot)?;
        let victim = self.players.identity(victim_slot)?;
        let attacker = self.players.identity(attacker_slot)?;
        let frame = crate::damage::current_damage_frame_token().filter(|token| *token != 0);
        if pending.matches(self.controller.generation(), victim, attacker, s2sdk::GetGameTickCount(), frame)
            && chicken_weapon_source_is_current(&pending.source, &self.players, &self.controllers)
        {
            Some(pending.source)
        } else {
            None
        }
    }

    pub(super) fn chicken_revenge_protects(&self, handle: i32) -> bool {
        self.ordinary_chickens.revenge_c4.protects(handle)
    }

    pub fn chicken_damage_blocked(&mut self, damage: crate::chicken_entities::EntityDamageSource) -> bool {
        if self.chicken_revenge_protects(damage.victim) {
            return true;
        }
        self.discover_ordinary_chicken(damage.victim);
        let Some((round, config)) = self.chicken_blast_context() else {
            return false;
        };
        let blocked = self.ordinary_chickens.entities.damage_blocked(damage, round, config.damage_chain);
        if !blocked {
            let players = &self.players;
            let controllers = &self.controllers;
            self.ordinary_chickens.entities.record_lethal_attacker(
                damage,
                round,
                || {
                    if config.revenge.enabled {
                        LivePlayer::resolve_pawn_owner(damage.attacker).and_then(|live| {
                            (controllers.get(&live.slot) == Some(&live.controller_handle))
                                .then(|| players.identity(live.slot))
                                .flatten()
                                .filter(|identity| identity.pawn_handle as i32 == damage.attacker)
                        })
                    } else {
                        None
                    }
                },
                || capture_chicken_damage_weapon_source(damage, players, controllers),
            );
        }
        blocked
    }

    pub(super) fn queue_chicken_population(&mut self) {
        if !self.ordinary_chickens.ready
            || !self.classic_enabled()
            || !matches!(self.controller.phase(), Phase::Preparing | Phase::Running | Phase::Warmup)
        {
            return;
        }
        if !self.ordinary_chickens_enabled() {
            self.cleanup_ordinary_chickens();
            return;
        }
        let round = self.controller.generation();
        let ordinary_needed = self.ordinary_chickens.spawn_round != Some(round);
        self.refresh_c4_revenge_support();
        let revenge = self
            .c4_revenge_settings()
            .filter(|_| self.ordinary_chickens.revenge_c4.planned != Some(round));
        if !ordinary_needed && revenge.is_none() {
            return;
        }
        let Some(config) = self.controller.config().and_then(|config| config.chicken) else {
            return;
        };
        let mut effective_players = 0_u32;
        let mut players = Vec::new();
        for slot in 0..s2sdk::GetMaxClients() {
            if !s2sdk::IsClientInGame(slot) || !matches!(s2sdk::GetClientTeam(slot) as i32, 2 | 3) {
                continue;
            }
            effective_players += 1;
            if let Some(player) = LivePlayer::resolve(slot) {
                players.push((player.pawn_handle, s2sdk::GetEntityAbsOrigin(player.pawn_handle)));
            }
        }
        if players.is_empty() {
            return;
        }
        if self.c4_revenge_population_pending(round) {
            return;
        }
        let ordinary_count = if ordinary_needed {
            self.discover_ordinary_chickens();
            let count = config.spawn.target_count(effective_players);
            let population = self.ordinary_chickens.entities.active_handles(round).len();
            let maximum = config.spawn.maximum_population(count);
            if population as u64 > u64::from(maximum) {
                let owned = self.ordinary_chickens.entities.owned_handles(round);
                let excess = ((population as u64 - u64::from(maximum)) as usize).min(owned.len());
                for handle in owned.into_iter().take(excess) {
                    if self.ordinary_chickens.entities.remove_chicken(handle, round) {
                        self.public_properties.restore_model_scale(handle);
                        self.ordinary_chickens.cleanup.push(handle);
                    }
                }
                crate::CHICKEN_DAMAGE_ACTIVE.store(
                    self.ordinary_chickens.ready && self.controller.enabled() && self.ordinary_chickens_enabled(),
                    std::sync::atomic::Ordering::Release,
                );
                crate::logging::emit!(
                    Debug,
                    "chicken",
                    "chicken population trim round={round:?} maximum={maximum} removed={excess}"
                );
                0
            } else if population >= config.spawn.refill_threshold(count) as usize {
                0
            } else {
                count as usize
            }
        } else {
            0
        };

        let revenge_count = revenge.map_or(0, |settings| usize::from(settings.max_alive));
        let requested = ordinary_count + revenge_count;
        let mut planned_ordinary = 0;
        let mut planned_revenge = 0;
        if requested != 0 {
            let occupied = self
                .ordinary_chickens
                .entities
                .active_handles(round)
                .into_iter()
                .filter_map(crate::chicken_entities::position)
                .collect::<Vec<_>>();
            for (kind, origin) in placement::plan(
                &mut self.ordinary_chickens.placement_cache,
                ordinary_count,
                revenge_count,
                &players,
                &occupied,
                sample_scale,
                &mut self.rng,
            ) {
                let action = match kind {
                    placement::Kind::Ordinary(scale) => {
                        planned_ordinary += 1;
                        Action::Spawn { round, origin, scale }
                    }
                    placement::Kind::Revenge => {
                        planned_revenge += 1;
                        Action::SpawnRevengeC4 { round, origin }
                    }
                };
                self.engine_actions.push(EngineAction::Chicken(action));
            }
        }
        if ordinary_needed {
            self.ordinary_chickens.spawn_round = Some(round);
        }
        if revenge.is_some() {
            self.ordinary_chickens.revenge_c4.planned = Some(round);
        }
        if requested != 0 {
            crate::logging::emit!(
                Debug,
                "chicken",
                "chicken spawn plan round={round:?} ordinary={planned_ordinary} revenge={planned_revenge} requested={requested} effective_players={effective_players}"
            );
        }
    }

    pub(super) fn poll_chickens(&mut self) -> Vec<EngineAction> {
        let Some((round, config)) = self.chicken_blast_context() else {
            return Vec::new();
        };
        let live_round = round == self.controller.generation();
        let mut actions = Vec::new();
        if live_round {
            self.discover_ordinary_chickens();
            self.poll_c4_revenge(&mut actions);
        }
        for handle in self.ordinary_chickens.entities.active_handles(round) {
            let Some((health, life_state)) = crate::chicken_entities::health(handle) else {
                // Removal without a readable dead state is not a kill and must not blast.
                self.ordinary_chickens.entities.remove_chicken(handle, round);
                self.public_properties.restore_model_scale(handle);
                continue;
            };
            if (health > 0 && life_state != 2) || !self.ordinary_chickens.entities.mark_dead(handle, round) {
                continue;
            }
            let attacker = self.ordinary_chickens.entities.killer(handle, round);
            if let Some(player) = attacker.and_then(LivePlayer::resolve_pawn_owner)
                && self.combat_task(player).is_some()
            {
                self.say(player.slot, "chicken.killed", &[]);
            }
            let strike = (live_round && config.revenge.enabled)
                .then(|| self.ordinary_chickens.entities.lethal_strike(handle, round))
                .flatten();
            let blast = crate::chicken_entities::position(handle).and_then(|origin| {
                self.ordinary_chickens
                    .entities
                    .take_blast_config(handle, round, config.kill_blast)
                    .map(|config| (origin, config))
            });
            if strike.is_some() || blast.is_some() {
                actions.push(EngineAction::Chicken(Action::ResolveDeath {
                    round,
                    chicken: handle,
                    attacker,
                    blast,
                    strike,
                }));
            }
        }

        actions
    }

    pub(super) fn request_chicken(&mut self, slot: i32) -> Result<String, String> {
        let Some(player) = LivePlayer::resolve(slot) else {
            return Ok(String::new());
        };
        if !self.ordinary_chickens.ready
            || !self.classic_enabled()
            || !active_combat_phase(self.controller.phase())
            || !self.ordinary_chickens_enabled()
        {
            return Err(self.text(slot, "chicken.unavailable", &[]));
        }
        if !matches!(s2sdk::GetClientTeam(slot) as i32, 2 | 3) {
            return Err(self.text(slot, "chicken.team_required", &[]));
        }
        let task = self.combat_task(player).ok_or(self.text(slot, "player.life_pending", &[]))?;
        if self.ordinary_chickens.purchases.contains_key(&slot) {
            return Ok(String::new());
        }
        let config = self.controller.config().ok_or(self.text(slot, "config.unavailable", &[]))?;
        let price = crate::cash::PurchasePrice {
            cash: config.prices.chicken_cash,
            score: config.prices.chicken_score,
        };
        let player_origin = s2sdk::GetEntityAbsOrigin(player.pawn_handle);
        if !player_origin.x.is_finite() || !player_origin.y.is_finite() || !player_origin.z.is_finite() {
            return Err(self.text(slot, "chicken.position_invalid", &[]));
        }
        self.ordinary_chickens.purchases.insert(slot, task);
        self.engine_actions.push(EngineAction::Chicken(Action::Purchase {
            task,
            player,
            price,
            origin: player_origin,
        }));
        Ok(String::new())
    }

    pub(super) fn chicken_spawn_current(&self, round: RoundGeneration) -> bool {
        self.ordinary_chickens.ready
            && self.ordinary_chickens_enabled()
            && self.controller.generation() == round
            && matches!(self.controller.phase(), Phase::Preparing | Phase::Running | Phase::Warmup)
    }

    pub(crate) fn chicken_blast_current(&self, round: RoundGeneration, chicken: i32) -> bool {
        self.chicken_blast_context().is_some_and(|(active, _)| active == round) && self.ordinary_chickens.entities.contains(chicken, round)
    }

    pub(super) fn chicken_purchase_current(&self, task: PlayerTask, player: LivePlayer) -> bool {
        self.ordinary_chickens.ready
            && self.ordinary_chickens_enabled()
            && self.classic_enabled()
            && active_combat_phase(self.controller.phase())
            && self.ordinary_chickens.purchases.get(&task.player.slot) == Some(&task)
            && self.players.validates(task, self.controller.generation(), player.pawn_handle as u32)
            && LivePlayer::resolve(player.slot) == Some(player)
            && self.controllers.get(&player.slot) == Some(&player.controller_handle)
    }

    pub(super) fn chicken_eat_current(&self, task: PlayerTask, player: LivePlayer, chicken: i32) -> bool {
        self.use_target_hook_ready
            && self.ordinary_chickens.ready
            && self.ordinary_chickens_enabled()
            && self.controller.enabled()
            && matches!(self.controller.phase(), Phase::Preparing | Phase::Running | Phase::Warmup)
            && self.controller.current_mode().is_some_and(|mode| {
                self.controller
                    .config()
                    .and_then(|config| config.chicken)
                    .is_some_and(|config| config.eating.enabled_for_mode(mode.world.chicken_eating))
            })
            && self.players.validates(task, self.controller.generation(), player.pawn_handle as u32)
            && LivePlayer::resolve(player.slot) == Some(player)
            && self.controllers.get(&player.slot) == Some(&player.controller_handle)
            && self.ordinary_chickens.entities.contains(chicken, task.round)
    }
}

fn sample_scale(rng: &mut rand::rngs::StdRng) -> f32 {
    if super::public_properties::State::model_scale_imports_available() {
        return funrounds_core::sample_ordinary_chicken_scale(rng);
    }
    1.0
}

pub enum Action {
    SpawnRevengeC4 {
        round: RoundGeneration,
        origin: plugify::Vec3,
    },
    RevengeC4(c4_revenge::Hit),
    Spawn {
        round: RoundGeneration,
        origin: plugify::Vec3,
        scale: f32,
    },
    ResolveDeath {
        round: RoundGeneration,
        chicken: i32,
        attacker: Option<i32>,
        blast: Option<(plugify::Vec3, funrounds_core::ChickenBlastConfig)>,
        strike: Option<crate::chicken_entities::LethalStrike>,
    },
    Remove(i32),
    Purchase {
        task: PlayerTask,
        player: LivePlayer,
        price: crate::cash::PurchasePrice,
        origin: plugify::Vec3,
    },
    Eat {
        task: PlayerTask,
        player: LivePlayer,
        chicken: i32,
        outcome: funrounds_core::ChickenEatOutcome,
    },
}

impl Action {
    pub(super) fn involves(&self, slots: &[i32]) -> bool {
        match self {
            Self::Purchase { task, .. } | Self::Eat { task, .. } => slots.contains(&task.player.slot),
            Self::RevengeC4(hit) => slots.contains(&hit.task.player.slot),
            Self::SpawnRevengeC4 { .. } | Self::Spawn { .. } | Self::ResolveDeath { .. } | Self::Remove(_) => false,
        }
    }
}

impl Runtime {
    pub(super) fn chickens_action_current(&self, action: &Action) -> bool {
        match action {
            Action::SpawnRevengeC4 { round, .. } => self.c4_revenge_spawn_current(*round),
            Action::RevengeC4(hit) => self.c4_revenge_hit_current(*hit),
            Action::Spawn { round, .. } => self.chicken_spawn_current(*round),
            Action::ResolveDeath { round, chicken, .. } => self.chicken_blast_current(*round, *chicken),
            Action::Remove(_) => true,
            Action::Purchase { task, player, .. } => self.chicken_purchase_current(*task, *player),
            Action::Eat { task, player, chicken, .. } => self.chicken_eat_current(*task, *player, *chicken),
        }
    }
}

pub(crate) fn execute(action: Action) {
    match action {
        Action::SpawnRevengeC4 { round, origin } => c4_revenge::spawn(round, origin),
        Action::RevengeC4(hit) => c4_revenge::hit(hit),
        Action::Spawn { round, origin, scale } => process_chicken_spawn(round, origin, scale),
        Action::ResolveDeath {
            round,
            chicken,
            attacker,
            blast,
            strike,
        } => {
            let explode = || {
                if let Some((origin, config)) = blast {
                    process_chicken_blast(round, chicken, attacker, origin, config, true);
                }
            };
            let strike = strike.filter(|_| {
                crate::engine_action_current(&EngineAction::Chicken(Action::ResolveDeath {
                    round,
                    chicken,
                    attacker,
                    blast,
                    strike,
                }))
            });
            let Some(strike) = strike else {
                explode();
                return;
            };
            let task = PlayerTask {
                round,
                player: strike.attacker,
            };
            let retaliates = crate::RUNTIME
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .as_mut()
                .is_some_and(|runtime| {
                    let Some((_, config)) = runtime.chicken_blast_context() else {
                        return false;
                    };
                    let grudge = runtime.chickens.grudge(task.player, &runtime.players);
                    config.revenge.kill_retaliates(grudge, runtime.rng.random_range(0..100))
                });
            settle_harm(task, chicken, || {
                explode();
                if retaliates && let Some(player) = LivePlayer::resolve(task.player.slot) {
                    crate::process_chicken_retaliation(task, player, chicken, strike.damage);
                }
            });
        }
        Action::Remove(handle) => crate::chicken_entities::remove(handle),
        Action::Eat {
            task,
            player,
            chicken,
            outcome,
        } => process_chicken_eat(task, player, chicken, outcome),
        Action::Purchase { task, player, price, origin } => process_chicken_purchase(task, player, price, origin),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chicken_use_is_one_interaction_per_e_press_and_resets_for_new_lives() {
        use funrounds_core::PlayerTracker;

        let mut players = PlayerTracker::default();
        players.connect(2);
        let first = players.connection_identity(2).unwrap();
        let mut states = HashMap::new();
        assert!(super::use_button_rising_edge(&mut states, first, true));
        assert!(!super::use_button_rising_edge(&mut states, first, true));
        assert!(!super::use_button_rising_edge(&mut states, first, false));
        assert!(super::use_button_rising_edge(&mut states, first, true));

        let next = players.spawn(2, 10, 0x2001).unwrap();
        assert_ne!(next, first);
        assert!(super::use_button_rising_edge(&mut states, next, true));
        assert!(!super::use_button_rising_edge(&mut states, next, true));
    }

    #[test]
    fn chicken_purchase_cancellation_removes_only_the_matching_players_pending_action() {
        use super::EngineAction;
        use funrounds_core::v2::{Capabilities, RoundController};
        use funrounds_core::{PlayerTask, PlayerTracker};

        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let mut players = PlayerTracker::default();
        players.connect(1);
        players.connect(2);
        let first = PlayerTask {
            round,
            player: players.spawn(1, 10, 101).unwrap(),
        };
        let second = PlayerTask {
            round,
            player: players.spawn(2, 20, 202).unwrap(),
        };
        let mut state = State {
            purchases: HashMap::from([(1, first), (2, second)]),
            ..State::default()
        };
        let live_player = |slot, controller_handle, pawn_handle| LivePlayer {
            slot,
            controller_handle,
            pawn_handle,
        };
        let mut actions = vec![
            EngineAction::Chicken(Action::Purchase {
                task: first,
                player: live_player(1, 11, 101),
                price: crate::cash::PurchasePrice::cash_only(1),
                origin: plugify::Vec3 { x: 1.0, y: 0.0, z: 0.0 },
            }),
            EngineAction::Chicken(Action::Purchase {
                task: second,
                player: live_player(2, 22, 202),
                price: crate::cash::PurchasePrice::cash_only(1),
                origin: plugify::Vec3 { x: 2.0, y: 0.0, z: 0.0 },
            }),
        ];

        state.cancel_purchase(1, &mut actions);

        assert!(!state.purchases.contains_key(&1));
        assert_eq!(state.purchases.get(&2), Some(&second));
        assert_eq!(actions.len(), 1);
        assert!(matches!(&actions[0], EngineAction::Chicken(Action::Purchase { task, .. }) if *task == second));
    }

    #[test]
    fn pending_chicken_blast_source_is_bound_to_round_lives_tick_and_damage_frame() {
        let mut players = funrounds_core::PlayerTracker::default();
        assert!(players.connect(2));
        assert!(players.connect(3));
        let attacker = players.spawn(2, 1, 0x8000_1100).unwrap();
        let victim = players.spawn(3, 1, 0x8000_2200).unwrap();
        let mut rounds = funrounds_core::v2::RoundController::new(None, funrounds_core::v2::Capabilities::default()).unwrap();
        let initial_round = rounds.generation();
        let mut rng = <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(3);
        assert!(rounds.start_round(rounds.round_key(1), false, &mut rng));
        let round = rounds.generation();
        let source = crate::chicken_entities::KillWeaponSource {
            attacker,
            handle: 0x8100_3300_u32 as i32,
            classname: "weapon_sg556".into(),
            item_definition: 39,
        };
        let pending = super::PendingChickenBlastKill {
            round,
            victim,
            tick: 44,
            damage_frame_token: Some(99),
            source,
        };
        assert!(pending.matches(round, victim, attacker, 44, Some(99)));
        assert!(!pending.matches(initial_round, victim, attacker, 44, Some(99)));
        assert!(!pending.matches(round, victim, attacker, 45, Some(99)));
        assert!(!pending.matches(round, victim, attacker, 44, Some(100)));

        let new_victim = players.spawn(3, 2, victim.pawn_handle).unwrap();
        assert_ne!(new_victim, victim);
        assert!(!pending.matches(round, new_victim, attacker, 44, Some(99)));
        let new_attacker = players.spawn(2, 2, attacker.pawn_handle).unwrap();
        assert_ne!(new_attacker, attacker);
        assert!(!pending.matches(round, victim, new_attacker, 44, Some(99)));
    }

    #[test]
    fn chicken_weapon_source_requires_the_exact_current_owned_inventory_entity() {
        let mut players = funrounds_core::PlayerTracker::default();
        assert!(players.connect(2));
        let attacker = players.spawn(2, 1, 0x8000_1100).unwrap();
        let source = crate::chicken_entities::KillWeaponSource {
            attacker,
            handle: 0x8100_3300_u32 as i32,
            classname: "weapon_m4a1".into(),
            item_definition: 16,
        };
        let inventory = [source.handle, 0x8100_4400_u32 as i32];
        assert!(super::chicken_weapon_source_readback_matches(
            &source,
            attacker.pawn_handle as i32,
            &inventory,
            "weapon_m4a1",
            16,
        ));
        assert!(!super::chicken_weapon_source_readback_matches(
            &source,
            0x8000_9900_u32 as i32,
            &inventory,
            "weapon_m4a1",
            16,
        ));
        assert!(!super::chicken_weapon_source_readback_matches(
            &source,
            attacker.pawn_handle as i32,
            &[inventory[1]],
            "weapon_m4a1",
            16,
        ));
        assert!(!super::chicken_weapon_source_readback_matches(
            &source,
            attacker.pawn_handle as i32,
            &inventory,
            "weapon_sg556",
            16,
        ));
    }
}
#[cfg(test)]
#[test]
fn ordinary_chicken_spawn_scale_preserves_the_three_weighted_bands() {
    use rand::SeedableRng;
    unsafe extern "C" fn get_scale(_: i32) -> f32 {
        1.0
    }
    unsafe extern "C" fn set_scale(_: i32, _: f32) {}
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let mut rng = rand::rngs::StdRng::seed_from_u64(732);
    let scales: Vec<_> = unsafe {
        let get = s2sdk::__s2sdk_GetEntityModelScale;
        let set = s2sdk::__s2sdk_SetEntityModelScale;
        s2sdk::__s2sdk_GetEntityModelScale = Some(get_scale);
        s2sdk::__s2sdk_SetEntityModelScale = Some(set_scale);
        let scales = (0..20_000).map(|_| sample_scale(&mut rng)).collect();
        s2sdk::__s2sdk_GetEntityModelScale = get;
        s2sdk::__s2sdk_SetEntityModelScale = set;
        scales
    };
    let mut counts = [0; 3];
    let mut extremes = [15.0f32, 0.5f32];
    for scale in scales {
        assert!((0.5..=15.0).contains(&scale));
        counts[if scale < 0.75 {
            0
        } else if scale <= 3.0 {
            1
        } else {
            2
        }] += 1;
        extremes = [extremes[0].min(scale), extremes[1].max(scale)];
    }
    assert!(extremes[0] < 0.51 && extremes[1] > 14.9);
    for (actual, expected) in counts.into_iter().zip([4_000_i32, 12_000, 4_000]) {
        assert!((actual - expected).abs() < 300, "scale band counts: {counts:?}");
    }
}
