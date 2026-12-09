// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{EngineAction, Runtime, active_combat_phase};
use crate::{
    fault::{Fault, Mechanism},
    game::LivePlayer,
    parameters::Parameters,
    s2sdk,
};
use crate::{inspect_valid_action, process_healthshot_purchase};
use funrounds_core::PlayerTask;
use std::collections::HashMap;

#[derive(Clone, Copy)]
pub(crate) struct NativePolicy {
    amount: i32,
    allow_at_full: bool,
}

impl NativePolicy {
    pub(crate) fn parse_convar_bool(value: &str) -> Option<bool> {
        let trimmed = value.trim();
        if trimmed.eq_ignore_ascii_case("true") {
            Some(true)
        } else if trimmed.eq_ignore_ascii_case("false") {
            Some(false)
        } else {
            trimmed.parse::<f32>().ok().filter(|n| n.is_finite()).map(|n| n != 0.0)
        }
    }

    fn read() -> Result<Self, Fault> {
        let read_str = |name| {
            let handle = s2sdk::FindConVar(&plugify::Str::from_str(name));
            crate::parameters::valid_handle(handle).then(|| s2sdk::GetConVarValue(handle).to_string())
        };
        let amount = read_str("healthshot_health")
            .and_then(|value| value.parse::<f32>().ok())
            .filter(|value| value.is_finite())
            .ok_or_else(|| Fault::mechanism(Mechanism::Healthshot, "healthshot_health cannot be read".to_owned()))?;
        let allow_at_full = read_str("healthshot_allow_use_at_full")
            .as_deref()
            .and_then(Self::parse_convar_bool)
            .ok_or_else(|| Fault::mechanism(Mechanism::Healthshot, "healthshot_allow_use_at_full cannot be read".to_owned()))?;
        Ok(Self {
            amount: amount as i32,
            allow_at_full,
        })
    }

    fn applied_health(self, health: i32, cap: i32) -> Option<i32> {
        let next = health.saturating_add(self.amount).min(cap);
        (health < cap && next != health).then_some(next)
    }
}

#[derive(Clone, Copy)]
pub(crate) enum UsePolicy {
    Custom {
        base_health: i32,
        config: funrounds_core::HealthshotConfig,
    },
    Native {
        cap: i32,
        config: NativePolicy,
    },
}

#[derive(Default)]
pub(super) struct State {
    parameters: Parameters,
    hooks_requested: bool,
    hooks_ready: bool,
    pub(super) override_active: bool,
    native_policy: Option<NativePolicy>,
    faulted: bool,
    purchases: HashMap<i32, PlayerTask>,
}

impl State {
    pub(super) fn cancel_purchase(&mut self, slot: i32, actions: &mut Vec<EngineAction>) {
        self.purchases.remove(&slot);
        actions.retain(|action| !matches!(action, EngineAction::Healthshot(Action::Purchase { task, .. }) if task.player.slot == slot));
    }

    pub(super) fn cancel_purchases_for_slots(&mut self, slots: &[i32]) {
        self.purchases.retain(|slot, _| !slots.contains(slot));
    }

    fn finish_purchase(&mut self, task: PlayerTask) {
        if self.purchases.get(&task.player.slot) == Some(&task) {
            self.purchases.remove(&task.player.slot);
        }
    }

    pub(super) fn clear_round(&mut self) {
        self.purchases.clear();
    }

    pub(super) fn stop_hooks(&mut self) {
        self.hooks_ready = false;
    }

    pub(super) fn restore(&mut self) -> Result<(), Fault> {
        let result = self.parameters.set_healthshot_override(false);
        self.override_active = false;
        if result.is_ok() {
            self.native_policy = None;
        }
        result
    }

    pub(super) fn settled(&self, wanted: bool) -> bool {
        // An active lease matches a round demanding healthshot; otherwise the ConVars must be restored.
        override_settled(wanted, self.override_active, self.parameters.is_restored())
    }
}

fn override_settled(wanted: bool, active: bool, parameters_restored: bool) -> bool {
    wanted == active && (wanted || parameters_restored)
}

impl Runtime {
    pub(super) fn take_healthshot_hook_request(&mut self) -> bool {
        let requested = self.healthshot_configured() && !self.healthshot.hooks_requested;
        self.healthshot.hooks_requested |= requested;
        requested
    }

    fn healthshot_configured(&self) -> bool {
        self.controller
            .config()
            .is_some_and(|config| config.active_modes().any(|mode| super::mode_demands(config, mode, "healthshot")))
    }

    pub(crate) fn healthshot_hook_ready(&mut self) {
        self.healthshot.hooks_ready = true;
    }

    pub(crate) fn healthshot_hook_failure(&mut self, reason: impl Into<String>) {
        self.healthshot.hooks_ready = false;
        let reason = reason.into();
        self.capability_reasons.push(format!("healthshot:[{reason}]"));
        self.disable_healthshot(reason);
    }

    pub(super) fn disable_healthshot(&mut self, reason: String) {
        self.healthshot.faulted = true;
        // Healthshot is not a round-selection dependency.
        if self.faults.exclude(Mechanism::Healthshot, reason.clone()) {
            self.publish_capabilities();
            crate::logging::emit!(Error, "healthshot", "event=capability_unavailable capability=healthshot reason={reason}");
        }
    }

    pub(super) fn healthshot_active(&self) -> bool {
        self.healthshot.hooks_ready
            && !self.healthshot.faulted
            && self.controller.enabled()
            && self.healthshot_configured()
            && self.faults.capabilities().healthshot
    }

    pub(super) fn healthshot_override_wanted(&self) -> bool {
        self.healthshot_active() && self.classic_round() && self.demands("healthshot")
    }

    pub(super) fn sync_healthshot_override(&mut self) -> Result<(), Fault> {
        let wanted = self.healthshot_override_wanted();
        if self.healthshot.settled(wanted) {
            return Ok(());
        }
        if wanted {
            let policy = self.healthshot.native_policy.map_or_else(NativePolicy::read, Ok)?;
            self.healthshot.parameters.set_healthshot_override(true)?;
            self.healthshot.native_policy = Some(policy);
            self.healthshot.override_active = true;
        } else {
            self.healthshot.restore()?;
        }
        if !wanted {
            self.healthshot.purchases.clear();
            self.engine_actions
                .retain(|action| !matches!(action, EngineAction::Healthshot(Action::Purchase { .. })));
        }
        Ok(())
    }

    pub(crate) fn reject_healthshot_use(&self, pawn_handle: i32, weapon_handle: i32) -> bool {
        if !self.healthshot_active() || !self.healthshot.override_active {
            return false;
        }
        let Some(player) = LivePlayer::resolve_pawn_owner(pawn_handle) else {
            return true;
        };
        if !s2sdk::IsValidEntHandle(weapon_handle)
            || s2sdk::GetEntityClassname(weapon_handle).as_str() != "weapon_healthshot"
            || !s2sdk::GetClientWeapons(player.slot).iter().any(|handle| *handle == weapon_handle)
        {
            return true;
        }
        match self.healthshot_use_policy(player) {
            Some(UsePolicy::Custom { base_health, config }) => matches!(
                funrounds_core::use_healthshot(config, s2sdk::GetClientHealth(player.slot), base_health),
                funrounds_core::HealthshotOutcome::NotConsumed
            ),
            Some(UsePolicy::Native { cap, config }) => !config.allow_at_full && s2sdk::GetClientHealth(player.slot) >= cap,
            None => true,
        }
    }

    fn healthshot_use_policy(&self, player: LivePlayer) -> Option<UsePolicy> {
        if let Some(config) = self.player_state(player).and_then(|state| state.mechanisms.healthshot) {
            let task = self.combat_task(player)?;
            return Some(UsePolicy::Custom {
                base_health: self.chickens.base_health(task).ok()?,
                config,
            });
        }
        let config = self.healthshot.native_policy?;
        let cap = crate::effects::read_max_health(player).ok()?;
        Some(UsePolicy::Native { cap, config })
    }

    pub(crate) fn queue_healthshot_use(&mut self, pawn_handle: i32, weapon_handle: i32) {
        if !self.healthshot_active() || !self.healthshot.override_active {
            return;
        }
        let Some(player) = LivePlayer::resolve_pawn_owner(pawn_handle) else {
            return;
        };
        if !s2sdk::IsValidEntHandle(weapon_handle)
            || s2sdk::GetEntityClassname(weapon_handle).as_str() != "weapon_healthshot"
            || !s2sdk::GetClientWeapons(player.slot).iter().any(|handle| *handle == weapon_handle)
        {
            return;
        }
        let Some(task) = self.combat_task(player) else { return };
        let Some(policy) = self.healthshot_use_policy(player) else { return };
        self.engine_actions.push(EngineAction::Healthshot(Action::Use { task, player, policy }));
    }

    pub(super) fn request_healthshot(&mut self, slot: i32) -> Result<String, String> {
        let Some(player) = LivePlayer::resolve(slot) else {
            return Ok(String::new());
        };
        if !self.healthshot_active()
            || !self.healthshot.override_active
            || !active_combat_phase(self.controller.phase())
            || self.player_state(player).is_none_or(|state| state.mechanisms.healthshot.is_none())
        {
            return Err(self.text(slot, "healthshot.unavailable", &[]));
        }
        if !matches!(s2sdk::GetClientTeam(slot) as i32, 2 | 3) {
            return Err(self.text(slot, "healthshot.team_required", &[]));
        }
        if self.healthshot.purchases.contains_key(&slot) {
            return Ok(String::new());
        }
        if Self::owns_healthshot(player) {
            return Err(self.text(slot, "healthshot.already_owned", &[]));
        }
        let task = self.combat_task(player).ok_or(self.text(slot, "player.life_pending", &[]))?;
        let prices = self.controller.config().ok_or(self.text(slot, "config.unavailable", &[]))?.prices;
        let price = crate::cash::PurchasePrice {
            cash: prices.healthshot_cash,
            score: prices.healthshot_score,
        };
        self.healthshot.purchases.insert(slot, task);
        self.engine_actions
            .push(EngineAction::Healthshot(Action::Purchase { task, player, price }));
        Ok(String::new())
    }

    pub(super) fn owns_healthshot(player: LivePlayer) -> bool {
        s2sdk::GetClientWeapons(player.slot)
            .iter()
            .copied()
            .any(|handle| s2sdk::IsValidEntHandle(handle) && s2sdk::GetEntityClassname(handle).as_str() == "weapon_healthshot")
    }

    pub(crate) fn healthshot_buyer_current(&self, task: PlayerTask, player: LivePlayer) -> bool {
        self.healthshot_active()
            && self.healthshot.override_active
            && active_combat_phase(self.controller.phase())
            && self.player_state(player).is_some_and(|state| state.mechanisms.healthshot.is_some())
            && self.healthshot.purchases.get(&player.slot) == Some(&task)
            && self.players.validates(task, self.controller.generation(), player.pawn_handle as u32)
            && self.controllers.get(&player.slot) == Some(&player.controller_handle)
            && LivePlayer::resolve(player.slot) == Some(player)
    }

    pub(crate) fn finish_healthshot_purchase(&mut self, task: PlayerTask) {
        self.healthshot.finish_purchase(task);
    }

    pub(super) fn update_healthshot(&mut self) {
        if let Err(error) = self.sync_healthshot_override() {
            self.disable_healthshot(error.to_string());
        }
    }
}

#[cfg(test)]
impl State {
    pub(super) fn active_fixture() -> Self {
        Self {
            hooks_ready: true,
            override_active: true,
            ..Self::default()
        }
    }
}

pub enum Action {
    Use {
        task: PlayerTask,
        player: LivePlayer,
        policy: UsePolicy,
    },
    Purchase {
        task: PlayerTask,
        player: LivePlayer,
        price: crate::cash::PurchasePrice,
    },
}

impl Action {
    pub(super) fn involves(&self, slots: &[i32]) -> bool {
        match self {
            Self::Use { task, .. } | Self::Purchase { task, .. } => slots.contains(&task.player.slot),
        }
    }
}

impl Runtime {
    pub(super) fn healthshot_action_current(&self, action: &Action) -> bool {
        match action {
            Action::Use { task, player, .. } => {
                self.healthshot_active()
                    && self.players.validates(*task, self.controller.generation(), player.pawn_handle as u32)
                    && LivePlayer::resolve(player.slot) == Some(*player)
                    && self.controllers.get(&player.slot) == Some(&player.controller_handle)
            }
            Action::Purchase { task, player, .. } => self.healthshot_buyer_current(*task, *player) && !Self::owns_healthshot(*player),
        }
    }
}

pub(crate) fn execute(action: Action) -> Result<(), Box<dyn std::error::Error>> {
    match action {
        Action::Use { task, player, policy } => {
            let action = EngineAction::Healthshot(Action::Use { task, player, policy });
            if inspect_valid_action(&action, |_| ())?.is_none() {
                return Ok(());
            }
            let slot = player.slot;
            let current = s2sdk::GetClientHealth(slot);
            let next = match policy {
                UsePolicy::Custom { config, base_health } => match funrounds_core::use_healthshot(config, current, base_health) {
                    funrounds_core::HealthshotOutcome::Applied { health, .. } => Some(health),
                    funrounds_core::HealthshotOutcome::NotConsumed => None,
                },
                UsePolicy::Native { cap, config } => config.applied_health(current, cap),
            };
            if let Some(next) = next {
                s2sdk::SetClientHealth(slot, next);
            }
        }
        Action::Purchase { task, player, price } => process_healthshot_purchase(task, player, price),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stock_heal_keeps_the_native_cap_during_a_custom_round() {
        let native = NativePolicy {
            amount: 35,
            allow_at_full: false,
        };
        assert_eq!(native.applied_health(50, 100), Some(85));
        assert_eq!(native.applied_health(80, 100), Some(100));
        assert_eq!(native.applied_health(120, 100), None);
    }

    #[test]
    fn native_policy_convar_bool_accepts_text_and_numeric_values() {
        assert_eq!(NativePolicy::parse_convar_bool("true"), Some(true));
        assert_eq!(NativePolicy::parse_convar_bool(" TRUE "), Some(true));
        assert_eq!(NativePolicy::parse_convar_bool("1"), Some(true));
        assert_eq!(NativePolicy::parse_convar_bool("false"), Some(false));
        assert_eq!(NativePolicy::parse_convar_bool("0"), Some(false));
        assert_eq!(NativePolicy::parse_convar_bool("0.0"), Some(false));
        assert_eq!(NativePolicy::parse_convar_bool(""), None);
        assert_eq!(NativePolicy::parse_convar_bool("invalid"), None);
    }

    #[test]
    fn override_settlement_tracks_active_lease_and_pending_restore() {
        assert!(override_settled(true, true, false));
        assert!(!override_settled(true, false, true));
        assert!(!override_settled(false, true, false));
        assert!(!override_settled(false, false, false));
        assert!(override_settled(false, false, true));
    }

    #[test]
    fn purchase_cancellation_and_completion_preserve_other_lives() {
        let mut players = funrounds_core::PlayerTracker::default();
        let round = funrounds_core::v2::RoundController::new(None, funrounds_core::Capabilities::default())
            .unwrap()
            .generation();
        players.connect(2);
        players.connect(3);
        let first = PlayerTask {
            round,
            player: players.spawn(2, 1, 200).unwrap(),
        };
        let other = PlayerTask {
            round,
            player: players.spawn(3, 1, 300).unwrap(),
        };
        let next = PlayerTask {
            round,
            player: players.spawn(2, 2, 201).unwrap(),
        };
        let purchase = |task: PlayerTask| {
            EngineAction::Healthshot(Action::Purchase {
                task,
                player: LivePlayer {
                    slot: task.player.slot,
                    controller_handle: task.player.slot + 100,
                    pawn_handle: task.player.pawn_handle as i32,
                },
                price: crate::cash::PurchasePrice::cash_only(500),
            })
        };
        let mut state = State::active_fixture();
        state.purchases.insert(first.player.slot, first);
        state.purchases.insert(other.player.slot, other);
        let mut actions = vec![
            purchase(first),
            purchase(other),
            EngineAction::Chicken(crate::runtime::chickens::Action::Remove(500)),
        ];

        state.cancel_purchase(first.player.slot, &mut actions);
        assert_eq!(state.purchases.get(&first.player.slot), None);
        assert_eq!(state.purchases.get(&other.player.slot), Some(&other));
        assert!(
            matches!(actions.as_slice(), [EngineAction::Healthshot(Action::Purchase { task, .. }), EngineAction::Chicken(crate::runtime::chickens::Action::Remove(500))] if *task == other)
        );

        state.purchases.insert(next.player.slot, next);
        state.finish_purchase(first);
        assert_eq!(state.purchases.get(&next.player.slot), Some(&next));
        state.finish_purchase(next);
        assert_eq!(state.purchases.get(&next.player.slot), None);

        state.clear_round();
        assert!(state.purchases.is_empty());
        assert!(state.settled(true));
    }
}
