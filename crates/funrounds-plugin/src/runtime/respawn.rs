// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{EngineAction, Runtime};
use crate::{damage, execute_valid_action, fault};
use crate::{game::LivePlayer, imomoe_native_base, s2sdk};
use funrounds_core::{Phase, PlayerTask, PlayerTracker, RespawnTiming, RoundGeneration, RoundRespawn};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct State {
    pub(super) dead: Vec<(PlayerTask, DeathTarget, i32, f32)>,
    pub(super) round: Vec<(PlayerTask, LivePlayer, i32, f32)>,
    pub(super) finishes: Vec<PlayerTask>,
    pub(super) personal: Vec<(PlayerTask, i32, i32, Option<plugify::Vec3>)>,
    pub(super) wave_start: Option<f32>,
    pub(super) death_spots: HashMap<i32, DeathSpot>,
}

#[derive(Clone, Copy)]
pub(super) struct DeathSpot {
    dead: PlayerTask,
    controller: i32,
    team: i32,
    position: plugify::Vec3,
}

impl DeathSpot {
    fn landing(self, task: PlayerTask, player: LivePlayer, team: i32) -> Option<Action> {
        (task.round == self.dead.round
            && task.player.is_spawn_after(self.dead.player)
            && player.controller_handle == self.controller
            && team == self.team)
            .then_some(Action::Landing(task, player, team, self.position))
    }
}

#[derive(Clone, Copy)]
pub(super) enum DeathTarget {
    ExactPawn(LivePlayer),
    WaveController(i32),
}

impl State {
    pub(super) fn start_wave(&mut self) {
        self.wave_start = Some(s2sdk::GetGameTime());
    }

    pub(super) fn queue_finish(&mut self, task: PlayerTask) {
        if !self.finishes.contains(&task) {
            self.finishes.push(task);
        }
    }

    pub(super) fn cancel_round_respawn(&mut self, slot: i32) {
        self.round.retain(|(task, ..)| task.player.slot != slot);
    }

    pub(super) fn cancel_player_respawns(&mut self, slot: i32) {
        self.dead.retain(|(task, ..)| task.player.slot != slot);
        self.personal.retain(|(task, ..)| task.player.slot != slot);
        self.death_spots.remove(&slot);
        self.cancel_round_respawn(slot);
    }

    pub(super) fn cancel_slots(&mut self, slots: &[i32]) {
        self.dead.retain(|(task, ..)| !slots.contains(&task.player.slot));
        self.personal.retain(|(task, ..)| !slots.contains(&task.player.slot));
        self.death_spots.retain(|slot, _| !slots.contains(slot));
        self.round.retain(|(task, ..)| !slots.contains(&task.player.slot));
        self.finishes.retain(|task| !slots.contains(&task.player.slot));
    }

    pub(super) fn clear_respawns(&mut self) {
        self.dead.clear();
        self.personal.clear();
        self.death_spots.clear();
        self.round.clear();
        self.wave_start = None;
    }

    pub(super) fn clear(&mut self) {
        self.clear_respawns();
        self.finishes.clear();
    }
}

impl Runtime {
    pub(super) fn respawn_settings(&self, slot: i32) -> Option<RespawnTiming> {
        if !s2sdk::IsClientInGame(slot) {
            return None;
        }
        let mode = self.controller.current_mode()?;
        let team = self.original_team_for_respawn(slot).unwrap_or_else(|| s2sdk::GetClientTeam(slot));
        if !matches!(team, s2sdk::CSTeam::T | s2sdk::CSTeam::CT) {
            return None;
        }
        if let Some(battle) = &mode.world.boss_battle {
            return (team == s2sdk::CSTeam::CT && self.boss_battle_allows_respawn(team as i32))
                .then_some(battle.ct_respawn)
                .flatten();
        }
        if let Some(state) = self.life_state(slot) {
            return state.mechanisms.respawn;
        }
        // Dead clients already on a team at activation have no sampled life.
        // Respawn is discrete, so reading the stack does not alter live RNG.
        let mut rng = <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(0);
        funrounds_core::v2::OverlayStack::team_base(mode, team == s2sdk::CSTeam::T)
            .resolve(&mut rng)
            .mechanisms
            .respawn
    }

    pub(super) fn queue_rule_revive(&mut self, death: super::rules::DeathReceipt, at_death_spot: bool) -> bool {
        let Some(task) = death.dead_task(self) else { return false };
        self.respawning
            .personal
            .push((task, death.player.controller_handle, death.team, at_death_spot.then_some(death.origin)));
        true
    }

    pub(super) fn bind_personal_death_spot(&mut self, identity: funrounds_core::PlayerIdentity, player: LivePlayer) {
        if let Some(spot) = self.respawning.death_spots.remove(&player.slot)
            && let Some(action) = spot.landing(
                PlayerTask {
                    player: identity,
                    round: self.controller.generation(),
                },
                player,
                s2sdk::GetClientTeam(player.slot) as i32,
            )
        {
            self.engine_actions.push(EngineAction::Respawn(action));
        }
    }

    pub(super) fn queue_respawn(&mut self, slot: i32, timing: RespawnTiming) {
        if self.controller.phase() == Phase::Idle
            || !s2sdk::IsClientInGame(slot)
            || (matches!(timing, RespawnTiming::Delay(_)) && LivePlayer::resolve(slot).is_some())
        {
            return;
        }
        let team = self.original_team_for_respawn(slot).unwrap_or_else(|| s2sdk::GetClientTeam(slot)) as i32;
        if !matches!(team, 2 | 3) || !self.boss_battle_allows_respawn(team) {
            return;
        }
        self.connect(slot);
        let Some(task) = self.players.respawn_task(slot, self.controller.generation()) else {
            return;
        };
        if self.respawning.dead.iter().any(|(pending, ..)| *pending == task) {
            return;
        }
        let target = match timing {
            RespawnTiming::Delay(_) => LivePlayer::resolve_present(slot).map(DeathTarget::ExactPawn),
            // A dead connection can temporarily have no Pawn, or receive a different dead Pawn.
            RespawnTiming::Wave(_) => self.controllers.get(&slot).copied().map(DeathTarget::WaveController),
        };
        if let Some(target) = target
            && let Some(due) = timing.due_at(s2sdk::GetGameTime(), self.respawning.wave_start)
        {
            self.respawning.dead.push((task, target, team, due));
        }
    }

    pub(super) fn queue_round_respawn(&mut self, slot: i32, tick: i32, delay: f32) {
        if self.controller.phase() == Phase::Idle
            || !self
                .controller
                .current_mode()
                .is_some_and(|mode| mode.world.round_respawn == RoundRespawn::All)
            || !s2sdk::IsClientInGame(slot)
        {
            return;
        }
        let team = s2sdk::GetClientTeam(slot) as i32;
        if !matches!(team, 2 | 3) {
            return;
        }
        self.connect(slot);
        let Some(player) = LivePlayer::resolve_present(slot) else { return };
        if LivePlayer::resolve(slot).is_some()
            && self
                .players
                .identity(slot)
                .is_none_or(|identity| identity.pawn_handle != player.pawn_handle as u32)
        {
            // Register an alive player's current life without applying effects; its real spawn follows ForceRespawnClient.
            self.spawn(slot, tick, false);
        }
        let Some(task) = round_respawn_task(&self.players, self.controller.generation(), player) else {
            return;
        };
        if self.controllers.get(&slot) != Some(&player.controller_handle) {
            return;
        }
        let now = s2sdk::GetGameTime();
        if !now.is_finite() || !delay.is_finite() || delay < 0.0 {
            return;
        }
        if !self.respawning.round.iter().any(|(pending, ..)| *pending == task) {
            self.respawning.round.push((task, player, team, now + delay));
        }
    }

    fn respawn_current(&self, task: PlayerTask, target: DeathTarget, team: i32, now: f32) -> Option<LivePlayer> {
        if !(self.boss_battle_allows_respawn(team)
            && respawn_window_open(self.controller.phase(), self.team_match.as_ref().map(|game| game.remaining(now)))
            && self.players.validates_respawn(task, self.controller.generation()))
        {
            return None;
        }
        let slot = task.player.slot;
        let current = LivePlayer::resolve_present(slot)?;
        respawn_target(
            target,
            Some(current),
            team,
            s2sdk::GetClientTeam(slot) as i32,
            LivePlayer::resolve(slot).is_some(),
        )
    }

    pub(super) fn round_respawn_current(&self, task: PlayerTask, player: LivePlayer, team: i32, now: f32) -> bool {
        self.boss_battle_allows_respawn(team)
            && round_respawn_task_valid(&self.players, task, self.controller.generation(), player)
            && respawn_window_open(self.controller.phase(), self.team_match.as_ref().map(|game| game.remaining(now)))
            && LivePlayer::resolve_present(task.player.slot).is_some_and(|current| {
                round_respawn_target_valid(
                    self.controller
                        .current_mode()
                        .is_some_and(|mode| mode.world.round_respawn == RoundRespawn::All),
                    self.controller.phase(),
                    player,
                    Some(current),
                    team,
                    s2sdk::GetClientTeam(task.player.slot) as i32,
                )
            })
    }

    pub(super) fn low_health_finish_current(&self, task: PlayerTask, player: LivePlayer) -> bool {
        self.controller.phase() != Phase::Idle
            && self.controller.current_mode().is_some_and(|mode| {
                matches!(
                    mode.world.self_damage,
                    Some(funrounds_core::SelfDamage::MissPenalty) | Some(funrounds_core::SelfDamage::Native { .. })
                )
            })
            && self.players.validates(task, self.controller.generation(), player.pawn_handle as u32)
            && LivePlayer::resolve(player.slot) == Some(player)
            && funrounds_core::low_health_finish(s2sdk::GetClientHealth(player.slot))
    }

    fn personal_respawn_current(&self, task: PlayerTask, controller: i32, team: i32, now: f32) -> bool {
        self.wave_respawn_eligible(task, controller, team, now) && LivePlayer::resolve(task.player.slot).is_none()
    }

    fn wave_respawn_eligible(&self, task: PlayerTask, controller: i32, team: i32, now: f32) -> bool {
        let slot = task.player.slot;
        self.players.validates_respawn(task, self.controller.generation())
            && self.boss_battle_allows_respawn(team)
            && respawn_window_open(self.controller.phase(), self.team_match.as_ref().map(|game| game.remaining(now)))
            && self.controllers.get(&slot) == Some(&controller)
            && s2sdk::IsClientInGame(slot)
            && s2sdk::PlayerSlotToEntHandle(slot) == controller
            && self.original_team_for_respawn(slot).unwrap_or_else(|| s2sdk::GetClientTeam(slot)) as i32 == team
    }

    pub(super) fn collect_respawn_actions(&mut self, now: f32, actions: &mut Vec<EngineAction>) {
        for (task, controller, team, position) in std::mem::take(&mut self.respawning.personal) {
            if self.personal_respawn_current(task, controller, team, now) {
                actions.push(EngineAction::Respawn(Action::Personal(task, controller, team, position)));
            }
        }
        for (task, target, team, due) in std::mem::take(&mut self.respawning.dead) {
            if let DeathTarget::WaveController(controller) = target {
                if !self.wave_respawn_eligible(task, controller, team, now) {
                    continue;
                }
                self.respawning.dead.push((task, target, team, due));
                if now >= due && self.respawn_current(task, target, team, now).is_some() {
                    actions.push(EngineAction::Respawn(Action::Wave(task, controller, team)));
                }
                continue;
            }
            let Some(player) = self.respawn_current(task, target, team, now) else {
                if self.players.validates_respawn(task, self.controller.generation())
                    && respawn_window_open(self.controller.phase(), self.team_match.as_ref().map(|game| game.remaining(now)))
                    && self
                        .original_team_for_respawn(task.player.slot)
                        .is_some_and(|original| original as i32 == team)
                {
                    self.respawning.dead.push((task, target, team, due));
                }
                continue;
            };
            if now < due {
                self.respawning.dead.push((task, target, team, due));
            } else {
                crate::logging::emit!(Debug, "respawn", "respawn slot={} team={team}", task.player.slot);
                actions.push(EngineAction::Respawn(Action::Player(task, player, team)));
            }
        }
        for (task, player, team, due) in std::mem::take(&mut self.respawning.round) {
            if !self.round_respawn_current(task, player, team, now) {
                continue;
            }
            if now < due {
                self.respawning.round.push((task, player, team, due));
            } else {
                crate::logging::emit!(Debug, "respawn", "round respawn slot={} team={team}", task.player.slot);
                actions.push(EngineAction::Respawn(Action::RoundStart(task, player, team)));
            }
        }
        for task in std::mem::take(&mut self.respawning.finishes) {
            if let Some(player) = LivePlayer::resolve(task.player.slot)
                && self.players.validates(task, self.controller.generation(), player.pawn_handle as u32)
                && self.controller.current_mode().is_some_and(|mode| {
                    matches!(
                        mode.world.self_damage,
                        Some(funrounds_core::SelfDamage::MissPenalty) | Some(funrounds_core::SelfDamage::Native { .. })
                    )
                })
                && funrounds_core::low_health_finish(s2sdk::GetClientHealth(player.slot))
            {
                actions.push(EngineAction::Respawn(Action::LowHealthFinish(
                    task,
                    player,
                    self.controller
                        .current_mode()
                        .is_some_and(|mode| matches!(mode.world.self_damage, Some(funrounds_core::SelfDamage::Native { amount }) if amount > 0.0)),
                )));
            }
        }
    }
}

fn respawn_target(target: DeathTarget, current: Option<LivePlayer>, team: i32, current_team: i32, alive: bool) -> Option<LivePlayer> {
    current.filter(|player| {
        matches!(team, 2 | 3)
            && current_team == team
            && !alive
            && match target {
                DeathTarget::ExactPawn(expected) => *player == expected,
                DeathTarget::WaveController(controller) => player.controller_handle == controller,
            }
    })
}

fn round_respawn_task(players: &PlayerTracker, round: RoundGeneration, player: LivePlayer) -> Option<PlayerTask> {
    if let Some(identity) = players
        .identity(player.slot)
        .filter(|identity| identity.pawn_handle == player.pawn_handle as u32)
    {
        return Some(PlayerTask { player: identity, round });
    }
    players.respawn_task(player.slot, round)
}

fn round_respawn_task_valid(players: &PlayerTracker, task: PlayerTask, round: RoundGeneration, player: LivePlayer) -> bool {
    task.player.slot == player.slot
        && if task.player.pawn_handle == u32::MAX {
            players.validates_respawn(task, round)
        } else {
            players.validates(task, round, player.pawn_handle as u32)
        }
}

fn round_respawn_target_valid(
    all_respawn: bool,
    phase: Phase,
    expected: LivePlayer,
    current: Option<LivePlayer>,
    team: i32,
    current_team: i32,
) -> bool {
    all_respawn && phase != Phase::Idle && current == Some(expected) && matches!(team, 2 | 3) && current_team == team
}

fn respawn_window_open(phase: Phase, remaining: Option<f32>) -> bool {
    phase == Phase::Preparing || phase == Phase::Warmup || (phase == Phase::Running && remaining.is_none_or(|seconds| seconds > 0.0))
}

pub enum Action {
    Player(PlayerTask, LivePlayer, i32),
    Wave(PlayerTask, i32, i32),
    Personal(PlayerTask, i32, i32, Option<plugify::Vec3>),
    Landing(PlayerTask, LivePlayer, i32, plugify::Vec3),
    RoundStart(PlayerTask, LivePlayer, i32),
    LowHealthFinish(PlayerTask, LivePlayer, bool),
}

impl Action {
    pub(super) fn involves(&self, slots: &[i32]) -> bool {
        match self {
            Self::Player(task, ..)
            | Self::Personal(task, ..)
            | Self::Landing(task, ..)
            | Self::Wave(task, ..)
            | Self::RoundStart(task, ..)
            | Self::LowHealthFinish(task, ..) => slots.contains(&task.player.slot),
        }
    }
}

impl Runtime {
    pub(super) fn respawn_action_current(&self, action: &Action) -> bool {
        match action {
            Action::Player(task, player, team) => self
                .respawn_current(*task, DeathTarget::ExactPawn(*player), *team, s2sdk::GetGameTime())
                .is_some(),
            Action::Personal(task, controller, team, _) => self.personal_respawn_current(*task, *controller, *team, s2sdk::GetGameTime()),
            Action::Landing(task, player, team, _) => {
                self.classic_round()
                    && LivePlayer::resolve(player.slot) == Some(*player)
                    && self.combat_task(*player) == Some(*task)
                    && s2sdk::GetClientTeam(player.slot) as i32 == *team
            }
            Action::Wave(task, controller, team) => self.wave_respawn_index(*task, *controller, *team).is_some(),
            Action::RoundStart(task, player, team) => self.round_respawn_current(*task, *player, *team, s2sdk::GetGameTime()),
            Action::LowHealthFinish(task, player, _) => self.low_health_finish_current(*task, *player),
        }
    }
    fn wave_respawn_index(&self, task: PlayerTask, controller: i32, team: i32) -> Option<usize> {
        let now = s2sdk::GetGameTime();
        if !self.wave_respawn_eligible(task, controller, team, now)
            || self.respawn_current(task, DeathTarget::WaveController(controller), team, now).is_none()
        {
            return None;
        }
        self.respawning.dead.iter().position(|(expected, target, queued_team, due)| {
            *expected == task && *queued_team == team && now >= *due && matches!(target, DeathTarget::WaveController(handle) if *handle == controller)
        })
    }

    pub(super) fn claim_wave_respawn(&mut self, task: PlayerTask, controller: i32, team: i32) -> bool {
        let Some(index) = self.wave_respawn_index(task, controller, team) else {
            return false;
        };
        self.respawning.dead.remove(index);
        true
    }
}

pub(crate) fn execute(action: Action) -> Result<(), Box<dyn std::error::Error>> {
    match action {
        Action::Player(task, player, team) => execute_valid_action(EngineAction::Respawn(Action::Player(task, player, team)), || {
            s2sdk::RespawnClient(task.player.slot);
            Ok(())
        })?,
        Action::Personal(task, controller, team, position) => {
            let current = {
                let mut guard = crate::RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
                guard.as_mut().is_some_and(|runtime| {
                    if !crate::callbacks_active()
                        || !runtime.on_game_thread()
                        || !runtime.action_valid(&EngineAction::Respawn(Action::Personal(task, controller, team, position)))
                    {
                        return false;
                    }
                    if let Some(position) = position {
                        runtime.respawning.death_spots.insert(
                            task.player.slot,
                            DeathSpot {
                                dead: task,
                                controller,
                                team,
                                position,
                            },
                        );
                    }
                    true
                })
            };
            if current {
                s2sdk::RespawnClient(task.player.slot);
            }
        }
        Action::Landing(task, player, team, position) => {
            execute_valid_action(EngineAction::Respawn(Action::Landing(task, player, team, position)), || {
                settle_death_spot(player, super::spatial_transfer::historical_destination_clear(player, position), || {
                    let angles = s2sdk::GetClientEyeAngles(player.slot);
                    s2sdk::TeleportEntity(player.pawn_handle, &position, &angles, &plugify::Vec3::default());
                })
            })?
        }
        Action::Wave(task, controller, team) => {
            let claimed = {
                let mut guard = crate::RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
                guard.as_mut().is_some_and(|runtime| {
                    crate::callbacks_active() && runtime.on_game_thread() && runtime.claim_wave_respawn(task, controller, team)
                })
            };
            if claimed {
                crate::logging::emit!(Debug, "respawn", "respawn slot={} team={team}", task.player.slot);
                s2sdk::RespawnClient(task.player.slot);
            }
        }
        Action::RoundStart(task, player, team) => execute_valid_action(EngineAction::Respawn(Action::RoundStart(task, player, team)), || {
            imomoe_native_base::ForceRespawnClient(task.player.slot);
            Ok(())
        })?,
        Action::LowHealthFinish(task, player, numeric) => {
            execute_valid_action(EngineAction::Respawn(Action::LowHealthFinish(task, player, numeric)), || {
                let slot = task.player.slot;
                let handle = player.pawn_handle;
                let zero = plugify::Vec3 { x: 0.0, y: 0.0, z: 0.0 };
                let applied = if numeric {
                    damage::finish_self_damage(handle)?
                } else {
                    damage::apply_native_damage(
                        damage::NativeDamageCall {
                            victim: handle,
                            inflictor: handle,
                            attacker: handle,
                            force: &zero,
                            position: &zero,
                            amount: 1.0,
                            damage_type: damage::DMG_HEADSHOT,
                            weapon: -1,
                            skip_plugin_rules: false,
                        },
                        fault::Mechanism::NativeSelfDamage,
                        "native low-health finish rejected after identity validation",
                    )?
                };
                crate::logging::emit!(Debug, "respawn", "low-health finish slot={slot} pawn={handle} damage={applied}");
                Ok(())
            })?
        }
    }
    Ok(())
}

fn settle_death_spot(player: LivePlayer, destination: Result<bool, &'static str>, teleport: impl FnOnce()) -> Result<(), fault::Fault> {
    match destination {
        Ok(true) => teleport(),
        Ok(false) => crate::logging::emit!(
            Debug,
            "respawn",
            "revive death spot occupied; using spawn slot={} pawn={}",
            player.slot,
            player.pawn_handle
        ),
        Err(error) => {
            return Err(fault::Fault::operation_for_slot(
                "revive_death_spot",
                player.slot,
                format!("hull query failed pawn={}: {error}; using spawn", player.pawn_handle),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{DeathTarget, respawn_target};

    #[test]
    fn an_occupied_death_spot_and_a_failed_hull_query_both_keep_spawn_but_only_failure_faults() {
        let player = super::LivePlayer {
            slot: 2,
            controller_handle: 102,
            pawn_handle: 200,
        };
        super::settle_death_spot(player, Ok(true), || ()).unwrap();
        super::settle_death_spot(player, Ok(false), || panic!("must not use occupied spot")).unwrap();
        let error = super::settle_death_spot(player, Err("trace unavailable"), || panic!("must not use unchecked spot")).unwrap_err();
        assert!(error.to_string().contains("hull query failed pawn=200: trace unavailable"));
    }

    #[test]
    fn team_respawn_works_during_freeze_without_starting_the_score_timer() {
        use funrounds_core::Phase;
        assert!(super::respawn_window_open(Phase::Preparing, None));
        assert!(super::respawn_window_open(Phase::Running, Some(3.0)));
        assert!(!super::respawn_window_open(Phase::Running, Some(0.0)));
        assert!(super::respawn_window_open(Phase::Running, None));
        assert!(!super::respawn_window_open(Phase::Idle, Some(30.0)));
    }

    #[test]
    fn only_pending_waves_can_follow_a_dead_controllers_replaced_pawn() {
        let player = crate::game::LivePlayer {
            slot: 1,
            controller_handle: 0x4001,
            pawn_handle: 0x4002,
        };
        let replaced_pawn = crate::game::LivePlayer {
            pawn_handle: 0x8002,
            ..player
        };
        let replaced_controller = crate::game::LivePlayer {
            controller_handle: 0x8001,
            ..player
        };
        let exact = DeathTarget::ExactPawn(player);
        let wave = DeathTarget::WaveController(player.controller_handle);

        assert_eq!(respawn_target(exact, Some(replaced_pawn), 3, 3, false), None);
        assert_eq!(respawn_target(wave, Some(replaced_pawn), 3, 3, false), Some(replaced_pawn));
        for target in [exact, wave] {
            assert_eq!(respawn_target(target, Some(player), 3, 3, false), Some(player));
            assert_eq!(respawn_target(target, Some(player), 3, 2, false), None);
            assert_eq!(respawn_target(target, Some(player), 3, 3, true), None);
            assert_eq!(respawn_target(target, None, 3, 3, false), None);
            assert_eq!(respawn_target(target, Some(replaced_controller), 3, 3, false), None);
        }
    }

    #[test]
    fn all_player_round_respawn_requires_the_same_live_life_and_playing_team() {
        use funrounds_core::Phase;

        let player = crate::game::LivePlayer {
            slot: 1,
            controller_handle: 0x4001,
            pawn_handle: 0x4002,
        };
        assert!(super::round_respawn_target_valid(true, Phase::Preparing, player, Some(player), 2, 2));
        assert!(super::round_respawn_target_valid(true, Phase::Running, player, Some(player), 3, 3));
        assert!(!super::round_respawn_target_valid(false, Phase::Preparing, player, Some(player), 2, 2));
        assert!(!super::round_respawn_target_valid(true, Phase::Idle, player, Some(player), 2, 2));
        assert!(!super::round_respawn_target_valid(true, Phase::Preparing, player, None, 2, 2));
        assert!(!super::round_respawn_target_valid(
            true,
            Phase::Preparing,
            player,
            Some(crate::game::LivePlayer {
                pawn_handle: 0x8002,
                ..player
            }),
            2,
            2,
        ));
        assert!(!super::round_respawn_target_valid(
            true,
            Phase::Preparing,
            player,
            Some(crate::game::LivePlayer {
                controller_handle: 0x8001,
                ..player
            }),
            2,
            2,
        ));
        assert!(!super::round_respawn_target_valid(true, Phase::Preparing, player, Some(player), 2, 3));
        assert!(!super::round_respawn_target_valid(true, Phase::Preparing, player, Some(player), 1, 1));
    }

    #[test]
    fn all_round_respawn_builds_live_and_dead_tasks_and_cancels_after_external_spawn() {
        let round = funrounds_core::v2::RoundController::new(None, funrounds_core::Capabilities::default())
            .unwrap()
            .generation();
        let mut players = funrounds_core::PlayerTracker::default();
        players.connect(1);

        let alive = crate::game::LivePlayer {
            slot: 1,
            controller_handle: 0x4001,
            pawn_handle: 0x4002,
        };
        players.spawn(alive.slot, 1, alive.pawn_handle as u32).unwrap();
        let alive_task = super::round_respawn_task(&players, round, alive).unwrap();
        assert!(super::round_respawn_task_valid(&players, alive_task, round, alive));

        let externally_spawned = crate::game::LivePlayer {
            pawn_handle: 0x8002,
            ..alive
        };
        players.spawn(externally_spawned.slot, 2, externally_spawned.pawn_handle as u32).unwrap();
        assert!(!super::round_respawn_task_valid(&players, alive_task, round, alive));

        players.death(externally_spawned.slot);
        let dead_task = super::round_respawn_task(&players, round, externally_spawned).unwrap();
        assert_eq!(dead_task.player.pawn_handle, u32::MAX);
        assert!(super::round_respawn_task_valid(&players, dead_task, round, externally_spawned));

        players.spawn(externally_spawned.slot, 3, 0xc002);
        assert!(!super::round_respawn_task_valid(&players, dead_task, round, externally_spawned));
    }
}
