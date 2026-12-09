// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{EventCapabilities, Runtime};
use crate::{
    RUNTIME, callbacks_active, contain_failure,
    fault::{Fault, Mechanism, Scope},
    game::{self, LivePlayer},
    imomoe_native_base,
    parameters::{self, Parameters},
    s2sdk,
};
use funrounds_core::v2::{self, BossBattleRound, BossBattleSettingsV2, OverlayPriority, ResolvedPoolEntry};
use funrounds_core::{Phase, PlayerIdentity, PlayerTask, PostBossOutcome, RoundGeneration};
use s2sdk::{CSRoundEndReason, CSTeam};
use std::collections::{BTreeMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};

const BATTLE_CONVARS: [(&str, f32); 4] = [
    ("mp_ignore_round_win_conditions", 1.0),
    ("mp_teammates_are_enemies", 0.0),
    ("mp_respawn_on_death_t", 0.0),
    ("mp_respawn_on_death_ct", 0.0),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    Assigning,
    Fighting,
    RestoringForFfa,
    Ffa,
    Settle(CSRoundEndReason),
    Settled,
    Cleanup,
}

pub(super) struct Battle {
    roles: BossBattleRound,
    teams: BTreeMap<i32, TeamLease>,
    stage: Stage,
    switching: Option<Switch>,
    params: Parameters,
    buffed: HashSet<u32>,
    pending_skills: BTreeMap<u32, ResolvedPoolEntry>,
    deadline: Option<f32>,
    freeze_hook: bool,
}

// A waiting opening owns only the admitted roster, not ConVars, teams or a hook.
pub(super) struct Opening {
    round: RoundGeneration,
    settings: BossBattleSettingsV2,
    roster: BTreeMap<i32, Entrant>,
}

impl Opening {
    fn has_two_births(&self) -> bool {
        self.roster.values().filter(|entrant| entrant.reported_birth).take(2).count() == 2
    }
}

struct Entrant {
    controller: i32,
    identity: PlayerIdentity,
    reported_birth: bool,
}

impl Battle {
    pub(super) fn hud(&self, task: funrounds_core::PlayerTask, snapshot: &mut super::hud::HudSnapshot) {
        match self.stage {
            Stage::Fighting if self.roles.is_boss(task.player.pawn_handle) => snapshot.boss_health(s2sdk::GetClientHealth(task.player.slot)),
            Stage::Fighting => snapshot.bosses(self.roles.surviving_count()),
            Stage::Ffa => snapshot.flag("hud.boss.ffa"),
            _ => {}
        }
    }
}

#[derive(Clone, Copy)]
struct TeamLease {
    controller: i32,
    original: CSTeam,
    assigned: CSTeam,
    installed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Switch {
    slot: i32,
    controller: i32,
    before: CSTeam,
    after: CSTeam,
}

pub(crate) enum Work {
    Switch(Switch),
    Settle(CSRoundEndReason),
}

pub(super) fn probe(events: &EventCapabilities, reasons: &mut Vec<String>) -> bool {
    let mut probe = parameters::convar_probe(BATTLE_CONVARS.map(|(name, _)| name));
    probe.require(events.combat_events, "events:player_spawn/player_death");
    probe.require(events.damage, "hook:entity_damage");
    crate::capability::imports!(probe;
        __s2sdk_SwitchClientTeam, __s2sdk_GetClientTeam, __s2sdk_TerminateRound);
    let force_respawn = unsafe { imomoe_native_base::__imomoe_native_base_ForceRespawnClient };
    probe.require(force_respawn.is_some(), "import:ForceRespawnClient");
    probe.include(game::team_score_probe());
    probe.require(
        unsafe {
            match (
                imomoe_native_base::__imomoe_native_base_HasPlayerFreezeMovementSupport,
                imomoe_native_base::__imomoe_native_base_SetPlayerFreezeMovement,
            ) {
                (Some(query), Some(_)) => query(),
                _ => false,
            }
        },
        "native:player freeze movement",
    );
    probe.record("boss_battle", reasons)
}

fn current_team(slot: i32, controller: i32) -> Option<CSTeam> {
    (s2sdk::IsClientInGame(slot) && s2sdk::PlayerSlotToEntHandle(slot) == controller).then(|| s2sdk::GetClientTeam(slot))
}

impl Runtime {
    #[cfg(test)]
    pub(super) fn seed_boss_fight_fixture(&mut self, roles: BossBattleRound) {
        self.boss.battle = Some(Battle {
            roles,
            teams: BTreeMap::new(),
            stage: Stage::Fighting,
            switching: None,
            params: Parameters::default(),
            buffed: HashSet::new(),
            pending_skills: BTreeMap::new(),
            deadline: None,
            freeze_hook: false,
        });
    }

    pub(super) fn start_boss_battle(&mut self) -> Result<(), Fault> {
        let Some(settings) = self.controller.current_mode().and_then(|mode| mode.world.boss_battle.clone()) else {
            return Ok(());
        };
        if self.boss.battle.is_some() || self.boss.battle_opening.is_some() {
            return Ok(());
        }
        let round = self.controller.generation();
        let roster = self
            .controllers
            .iter()
            .filter_map(|(&slot, &controller)| {
                let identity = self.players.connection_identity(slot)?;
                let birth_task = PlayerTask { round, player: identity };
                let reported_birth = self.combat.lives.get(&slot).is_some_and(|(task, _)| *task == birth_task)
                    || self
                        .pending
                        .iter()
                        .any(|(task, _, action)| *task == birth_task && *action == super::PendingAction::Loadout);
                Some((
                    slot,
                    Entrant {
                        controller,
                        identity,
                        reported_birth,
                    },
                ))
            })
            .collect();
        self.try_boss_battle_opening(Opening { round, settings, roster })
    }

    pub(super) fn boss_battle_birth_ready(&mut self, expected: PlayerTask, bound: PlayerIdentity) -> Result<(), Fault> {
        let Some(opening) = &mut self.boss.battle_opening else { return Ok(()) };
        let Some(entrant) = opening.roster.get_mut(&expected.player.slot) else {
            return Ok(());
        };
        if opening.round != expected.round || !entrant.reported_birth || entrant.identity != expected.player {
            return Ok(());
        }
        entrant.identity = bound;
        let opening = self.boss.battle_opening.take().expect("matched Boss opening");
        self.try_boss_battle_opening(opening)
    }

    pub(super) fn forget_boss_battle_entrant(&mut self, slot: i32) {
        if let Some(opening) = &mut self.boss.battle_opening
            && opening.roster.remove(&slot).is_some_and(|entrant| entrant.reported_birth)
            && !opening.has_two_births()
        {
            self.boss.battle_opening = None;
        }
    }

    fn try_boss_battle_opening(&mut self, mut opening: Opening) -> Result<(), Fault> {
        if self.controller.phase() != Phase::Preparing || self.controller.generation() != opening.round {
            return Ok(());
        }
        let mut playing = Vec::new();
        let mut teams = BTreeMap::new();
        opening.roster.retain(|&slot, entrant| {
            let controller = entrant.controller;
            if self.players.connection_identity(slot) != Some(entrant.identity) || !s2sdk::IsValidEntHandle(controller) {
                return false;
            }
            let Some(original @ (CSTeam::T | CSTeam::CT)) = current_team(slot, controller) else {
                return false;
            };
            let pawn = entrant.identity.pawn_handle;
            if entrant.reported_birth
                && LivePlayer::resolve(slot).is_some_and(|player| {
                    player.controller_handle == controller && player.pawn_handle as u32 == pawn && player.pawn_controller().is_some()
                })
            {
                playing.push((slot, pawn));
            }
            teams.insert(
                slot,
                TeamLease {
                    controller,
                    original,
                    assigned: CSTeam::CT,
                    installed: false,
                },
            );
            true
        });
        let pawns = playing.iter().map(|&(_, pawn)| pawn).collect::<Vec<_>>();
        let Some(roles) = BossBattleRound::select_roles(opening.settings.count, opening.settings.post_boss_outcome, &pawns, &mut self.rng) else {
            if opening.has_two_births() {
                self.boss.battle_opening = Some(opening);
            }
            return Ok(());
        };
        for (slot, pawn) in playing {
            if roles.is_boss(pawn) {
                teams.get_mut(&slot).expect("ready opening entrant has a team").assigned = CSTeam::T;
            }
        }

        let battle = self.boss.battle.insert(Battle {
            roles,
            teams,
            stage: Stage::Assigning,
            switching: None,
            params: Parameters::default(),
            buffed: HashSet::new(),
            pending_skills: BTreeMap::new(),
            deadline: None,
            freeze_hook: false,
        });
        // Install before any native team change or possible death. Keep the
        // lease through restoration so a native CT win cannot race the FFA.
        for (name, value) in BATTLE_CONVARS {
            battle
                .params
                .set_number(name, value)
                .map_err(|error| Fault::mechanism(Mechanism::BossBattle, error.to_string()))?;
        }
        // Retain the cleanup obligation even if only one of the native hooks installed.
        battle.freeze_hook = opening.settings.freeze_boss_during_prep;
        if battle.freeze_hook && !imomoe_native_base::SetPlayerFreezeMovement(true, freeze_eligible) {
            return Err(Fault::mechanism(Mechanism::BossBattle, "freeze movement hook activation failed"));
        }
        Ok(())
    }

    pub(crate) fn take_boss_battle_work(&mut self) -> Result<Option<Work>, Fault> {
        let Some(battle) = &mut self.boss.battle else { return Ok(None) };
        if battle.switching.is_some() {
            return Ok(None);
        }
        if battle.freeze_hook && (battle.deadline.is_some() || !matches!(battle.stage, Stage::Assigning | Stage::Fighting)) {
            if !imomoe_native_base::SetPlayerFreezeMovement(false, freeze_eligible) {
                // A live native movement callback cannot be left attached.
                return Err(Fault::global("Boss freeze movement hook removal failed"));
            }
            battle.freeze_hook = false;
        }
        if let Stage::Settle(reason) = battle.stage {
            battle.stage = Stage::Settled;
            return Ok(Some(Work::Settle(reason)));
        }
        let assigning = battle.stage == Stage::Assigning;
        if !assigning && !matches!(battle.stage, Stage::RestoringForFfa | Stage::Cleanup) {
            return Ok(None);
        }

        while let Some((&slot, lease)) = battle
            .teams
            .iter()
            .find(|(_, lease)| lease.original != lease.assigned && if assigning { !lease.installed } else { lease.installed })
        {
            let (before, after) = if assigning {
                (lease.original, lease.assigned)
            } else {
                (lease.assigned, lease.original)
            };
            if current_team(slot, lease.controller) != Some(before) {
                if assigning {
                    return Err(Fault::round("Boss team changed before split"));
                }
                // The controller is gone or someone else now owns this team.
                battle.teams.remove(&slot);
                continue;
            }
            let work = Switch {
                slot,
                controller: lease.controller,
                before,
                after,
            };
            battle.switching = Some(work);
            return Ok(Some(Work::Switch(work)));
        }
        match battle.stage {
            Stage::Assigning => {
                let names = battle
                    .teams
                    .iter()
                    .filter(|&(&slot, lease)| lease.assigned == CSTeam::T && current_team(slot, lease.controller) == Some(CSTeam::T))
                    .map(|(&slot, _)| game::player_name(slot))
                    .collect::<Vec<_>>()
                    .join(", ");
                battle.stage = Stage::Fighting;
                self.broadcast("boss.battle_selected", &[("players", &names)]);
            }
            Stage::RestoringForFfa => {
                battle.params.set_number("mp_teammates_are_enemies", 1.0)?;
                battle.stage = Stage::Ffa;
                crate::logging::emit!(Info, "boss", "boss_battle transition=ffa");
                self.broadcast("boss.battle_ffa", &[]);
            }
            Stage::Cleanup => {
                // Boss owns global team/round rules; ordinary rounds cannot inherit them.
                battle.params.restore().map_err(Fault::round)?;
                self.boss.battle = None;
            }
            _ => {}
        }
        Ok(None)
    }

    pub(crate) fn finish_boss_team_switch(&mut self, work: Switch) -> Result<(), Fault> {
        let Some(battle) = &mut self.boss.battle else { return Ok(()) };
        if battle.switching != Some(work) {
            return Ok(());
        }
        battle.switching = None;
        if current_team(work.slot, work.controller) != Some(work.after) {
            if battle.stage != Stage::Cleanup {
                return Err(Fault::round(format!("Boss team switch failed (slot={})", work.slot)));
            }
            return Err(Fault::mechanism(
                Mechanism::BossBattle,
                format!("team restoration failed slot={} controller={}", work.slot, work.controller),
            ));
        }
        if let Some(lease) = battle.teams.get_mut(&work.slot) {
            lease.installed = work.after == lease.assigned;
        }
        if self.diagnostics() {
            crate::logging::emit!(
                Debug,
                "boss",
                "boss_battle team slot={} from={} to={}",
                work.slot,
                work.before as i32,
                work.after as i32
            );
        }
        Ok(())
    }

    pub(super) fn owns_boss_team_event(&self, slot: i32, before: i32, after: i32) -> bool {
        self.boss.battle.as_ref().and_then(|battle| battle.switching).is_some_and(|work| {
            work.slot == slot && work.before as i32 == before && work.after as i32 == after && s2sdk::PlayerSlotToEntHandle(slot) == work.controller
        })
    }

    pub(super) fn relinquish_boss_team(&mut self, slot: i32) {
        if let Some(battle) = &mut self.boss.battle
            && let Some(lease) = battle.teams.get(&slot)
            && s2sdk::PlayerSlotToEntHandle(slot) == lease.controller
        {
            battle.teams.remove(&slot);
        }
    }

    pub(super) fn boss_battle_allows_respawn(&self, team: i32) -> bool {
        self.controller.current_mode().is_none_or(|mode| mode.world.boss_battle.is_none())
            || (team == CSTeam::CT as i32 && self.boss.battle.as_ref().is_some_and(|battle| battle.stage == Stage::Fighting))
    }

    pub(crate) fn blocks_boss_friendly_damage(&self, players: &game::DamagePlayers) -> bool {
        self.boss.battle.as_ref().is_some_and(|battle| battle.stage == Stage::Fighting)
            && self
                .controller
                .current_mode()
                .and_then(|mode| mode.world.boss_battle.as_ref())
                .is_some_and(|settings| settings.block_challenger_ff)
            && matches!((players.victim, players.attacker), (Some(victim), Some(attacker)) if victim != attacker &&
                s2sdk::GetClientTeam(victim.slot) == CSTeam::CT && s2sdk::GetClientTeam(attacker.slot) == CSTeam::CT)
    }

    pub(super) fn boss_battle_eliminate(&mut self, identity: PlayerIdentity) {
        let Some(battle) = &mut self.boss.battle else { return };
        battle.pending_skills.remove(&identity.pawn_handle);
        if matches!(battle.stage, Stage::Fighting | Stage::Assigning)
            && let Some(outcome) = battle.roles.eliminate(identity.pawn_handle)
        {
            battle.stage = match outcome {
                PostBossOutcome::Ffa => Stage::RestoringForFfa,
                PostBossOutcome::CtWin => Stage::Settle(CSRoundEndReason::CTWin),
            };
            self.respawning.clear_respawns();
        }
    }

    pub(super) fn renew_boss_battle_skill_for_takeover(&mut self, task: PlayerTask) {
        let pawn = task.player.pawn_handle;
        if self.boss.battle.as_ref().is_some_and(|battle| {
            battle.stage == Stage::Fighting
                && battle.roles.is_boss(pawn)
                && battle.buffed.contains(&pawn)
                && !battle.pending_skills.contains_key(&pawn)
        }) && let Some(skill) = self.draw_battle_skill()
        {
            self.boss.battle.as_mut().expect("active battle").pending_skills.insert(pawn, skill);
        }
    }

    fn draw_battle_skill(&mut self) -> Option<ResolvedPoolEntry> {
        let settings = self.controller.current_mode()?.world.boss_battle.as_ref()?;
        let config = self.controller.config()?;
        let pool = v2::expand_pool(&settings.boss_pool, &config.presets, &[], &[]);
        let selected = v2::draw_weighted_without_replacement(&pool, 1, &mut self.rng);
        selected.first().map(|entry| entry.sample_fixed(&mut self.rng))
    }

    pub(super) fn boss_battle_end_freeze(&mut self) -> Result<(), Fault> {
        self.boss.battle_opening = None;
        if let Some(battle) = &mut self.boss.battle {
            battle.deadline = Some(s2sdk::GetGameTime() + game::round_duration().map_err(Fault::round)?);
        }
        Ok(())
    }

    pub(super) fn update_boss_battle(&mut self, now: f32) -> Result<(), Fault> {
        let Some(battle) = &self.boss.battle else { return Ok(()) };
        let stage = battle.stage;
        let timed_out = battle.deadline.is_some_and(|deadline| now >= deadline);
        if stage == Stage::Ffa {
            let mut playing = (0..s2sdk::GetMaxClients())
                .filter_map(LivePlayer::resolve)
                .map(|player| s2sdk::GetClientTeam(player.slot))
                .filter(|team| matches!(team, CSTeam::T | CSTeam::CT));
            let first = playing.next();
            let last_survivor = first.is_some() && playing.next().is_none();
            if self.controller.phase() == Phase::Running && (timed_out || last_survivor || first.is_none()) {
                let reason = match (last_survivor, first) {
                    (true, Some(CSTeam::T)) => CSRoundEndReason::TerroristWin,
                    (true, Some(CSTeam::CT)) => CSRoundEndReason::CTWin,
                    _ => CSRoundEndReason::Draw,
                };
                self.boss.battle.as_mut().expect("same battle").stage = Stage::Settle(reason);
            }
            return Ok(());
        }
        if stage != Stage::Fighting {
            return Ok(());
        }
        if timed_out {
            self.boss.battle.as_mut().expect("same battle").stage = Stage::Settle(CSRoundEndReason::TerroristWin);
            self.respawning.clear_respawns();
            return Ok(());
        }
        let round = self.controller.generation();
        let bosses = self
            .effects
            .values()
            .filter(|effect| effect.round == round && !effect.has_pending_loadout() && battle.roles.is_boss(effect.identity.pawn_handle))
            .filter_map(|effect| {
                let task = PlayerTask {
                    round,
                    player: effect.identity,
                };
                let player = self.owned_live_task_player(task)?;
                (s2sdk::GetClientTeam(player.slot) == CSTeam::T).then_some((task, player))
            })
            .collect::<Vec<_>>();
        let Some(settings) = self.controller.current_mode().and_then(|mode| mode.world.boss_battle.as_ref()) else {
            return Ok(());
        };
        let (health_factor, armor_factor) = (settings.boss_health_multiplier, settings.boss_armor_multiplier);
        for &(task, player) in &bosses {
            let slot = player.slot;
            let pawn = task.player.pawn_handle;
            if self.boss.battle.as_ref().expect("active battle").buffed.contains(&pawn) {
                continue;
            }
            let health = s2sdk::GetClientHealth(slot);
            let armor = s2sdk::GetClientArmor(slot);
            let health = funrounds_core::capped_growth(
                health,
                (f64::from(health) * f64::from(health_factor)) as i64,
                funrounds_core::MAX_SETTLED_HEALTH,
            );
            s2sdk::SetClientHealth(slot, health);
            let armor = if self.player_state(player).is_some_and(|state| state.mechanisms.energy_shield.is_some()) {
                armor // A Boss does not multiply the active energy shield's armor value.
            } else {
                let raised = funrounds_core::capped_growth(
                    armor,
                    (f64::from(armor) * f64::from(armor_factor)) as i64,
                    funrounds_core::MAX_NATIVE_ARMOR,
                );
                s2sdk::SetClientArmor(slot, raised);
                raised
            };
            self.boss.battle.as_mut().expect("active battle").buffed.insert(pawn);
            let skill = self.draw_battle_skill();
            if self.diagnostics() {
                crate::logging::emit!(
                    Debug,
                    "boss",
                    "boss_battle draw slot={slot} pawn={} health={health} armor={armor} group={}",
                    player.pawn_handle,
                    skill.as_ref().map_or("none", |skill| skill.id.as_str())
                );
            }
            if let Some(skill) = skill {
                self.boss.battle.as_mut().expect("active battle").pending_skills.insert(pawn, skill);
            }
        }
        for (task, _) in bosses {
            let pawn = task.player.pawn_handle;
            let Some(skill) = self.boss.battle.as_ref().expect("active battle").pending_skills.get(&pawn).cloned() else {
                continue;
            };
            match self.set_player_pack(task, OverlayPriority::Boss, 0, Some(*skill.pack.clone()), now) {
                Ok(()) => {
                    self.boss.battle.as_mut().expect("active battle").pending_skills.remove(&pawn);
                    self.boss_skill_applied(task, skill);
                }
                Err(fault) if fault.scope == Scope::Cancelled => continue,
                Err(fault) if matches!(fault.scope, Scope::Operation(_)) => self.record_fault(fault),
                Err(fault) => return Err(fault),
            }
        }
        Ok(())
    }

    pub(super) fn begin_boss_battle_cleanup(&mut self) {
        self.boss.battle_opening = None;
        if let Some(battle) = &mut self.boss.battle {
            battle.stage = Stage::Cleanup;
        }
    }

    pub(crate) fn boss_battle_needs_cleanup(&self) -> bool {
        self.boss.battle.is_some()
    }
}

unsafe extern "C" fn freeze_eligible(slot: i32, pawn: i32, controller: i32) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        callbacks_active()
            && RUNTIME.try_lock().is_ok_and(|guard| {
                guard.as_ref().is_some_and(|runtime| {
                    runtime.on_game_thread()
                        && runtime.classic_enabled()
                        && runtime.controller.phase() == Phase::Preparing
                        && runtime
                            .combat_task(LivePlayer {
                                slot,
                                pawn_handle: pawn,
                                controller_handle: controller,
                            })
                            .is_some()
                        && runtime
                            .boss
                            .battle
                            .as_ref()
                            .is_some_and(|battle| battle.stage == Stage::Fighting && battle.roles.is_boss(pawn as u32))
                })
            })
    }))
    .unwrap_or_else(|_| {
        contain_failure("Boss freeze movement callback panic contained");
        false
    })
}

pub(crate) fn switch_team(work: Switch) {
    if current_team(work.slot, work.controller) == Some(work.before) {
        s2sdk::SwitchClientTeam(work.slot, work.after);
    }
}
