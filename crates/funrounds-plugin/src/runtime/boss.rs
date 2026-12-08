// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{EventCapabilities, Runtime};
use crate::{capability::Probe, fault::Fault, game::LivePlayer, s2sdk};
use funrounds_core::v2::{GrantAssignment, GrantRecipient, OverlayPriority, ResolvedPoolEntry, RuleTeam};
use funrounds_core::{Capabilities, Phase, PlayerIdentity, PlayerTask};
use std::collections::HashMap;

pub(super) const BOSS_EVOLUTION_ORDER: u64 = 0;

/// Plan a boss skill only for a real incumbent handoff; core owns the weighted pool
/// expansion and samples the chosen pack once for that activation.
pub(super) fn plan_v2_evolution_handoff(
    mode: &funrounds_core::v2::Mode,
    config: &funrounds_core::v2::Config,
    previous: Option<funrounds_core::v2::GrantRecipient>,
    current: Option<funrounds_core::v2::GrantRecipient>,
    can_apply: impl Fn(funrounds_core::v2::GrantRecipient, &funrounds_core::v2::ResolvedPoolEntry) -> bool,
    rng: &mut impl rand::Rng,
) -> Option<funrounds_core::v2::PlannedGrant> {
    let settings = mode.world.boss_evolution.as_ref()?;
    funrounds_core::v2::draw_boss_handoff(settings, config, previous, current, can_apply, rng)
}

#[derive(Default)]
pub(super) struct State {
    evolution: Option<Evolution>,
    pub(super) battle: Option<super::boss_battle::Battle>,
    pub(super) battle_opening: Option<super::boss_battle::Opening>,
    skill_announcements: HashMap<i32, (PlayerTask, ResolvedPoolEntry)>,
}

struct Evolution {
    due: f32,
    incumbent: Option<PlayerIdentity>,
    retiring: Option<PlayerTask>,
    random_damage: bool,
    incumbent_skill: Option<ResolvedPoolEntry>,
    skill_pending: bool,
    handoff: Option<Handoff>,
}

struct Handoff {
    successor: Option<PlayerIdentity>,
    random_damage: bool,
    skill: Option<ResolvedPoolEntry>,
}

pub(super) fn probe(events: &EventCapabilities, capabilities: &mut Capabilities, reasons: &mut Vec<String>) {
    let mut evolution = Probe::default();
    evolution.require(events.combat_events, "events:player_spawn/player_death");
    crate::capability::imports!(evolution;
        __s2sdk_GetGameTime, __s2sdk_GetClientHealth, __s2sdk_SetClientHealth, __s2sdk_GetClientArmor, __s2sdk_SetClientArmor);
    capabilities.boss_evolution = evolution.record("boss_evolution", reasons);
    let mut held_jump = Probe::default();
    held_jump.require(events.combat_events, "events:player_spawn/player_death");
    held_jump.require(crate::autostrafe::player_bunnyhop_available(), "native:player automatic jump");
    capabilities.player_bunnyhop = held_jump.record("player_bunnyhop", reasons);
}

impl Runtime {
    pub(super) fn hud_boss(&self, task: PlayerTask, now: f32, snapshot: &mut super::hud::HudSnapshot) {
        if let Some(battle) = &self.boss.battle {
            battle.hud(task, snapshot);
        } else if let Some(evolution) = &self.boss.evolution {
            if evolution.incumbent == Some(task.player) {
                snapshot.boss_health(s2sdk::GetClientHealth(task.player.slot));
            }
            snapshot.until("hud.boss.evolution", Some(evolution.due), now);
        }
    }

    pub(super) fn begin_boss_cleanup(&mut self) {
        self.boss.evolution = None;
        self.boss.skill_announcements.clear();
        self.begin_boss_battle_cleanup();
    }

    pub(super) fn start_boss_evolution(&mut self) {
        self.boss.evolution = self
            .controller
            .current_mode()
            .and_then(|mode| mode.world.boss_evolution.as_ref())
            .map(|settings| Evolution {
                due: s2sdk::GetGameTime() + settings.heal_interval_seconds,
                incumbent: None,
                retiring: None,
                random_damage: false,
                incumbent_skill: None,
                skill_pending: false,
                handoff: None,
            });
    }

    pub(super) fn boss_random_damage(&self) -> bool {
        self.boss.evolution.as_ref().is_some_and(|evolution| evolution.random_damage)
    }

    pub(super) fn retire_boss_evolution(&mut self, identity: PlayerIdentity) {
        self.boss.skill_announcements.remove(&identity.slot);
        if let Some(evolution) = &mut self.boss.evolution
            && evolution.incumbent == Some(identity)
        {
            evolution.incumbent = None;
            evolution.retiring = Some(PlayerTask {
                player: identity,
                round: self.controller.generation(),
            });
            evolution.random_damage = false;
            evolution.incumbent_skill = None;
            evolution.skill_pending = false;
        }
    }

    pub(super) fn rebind_boss_evolution(&mut self, previous: Option<PlayerTask>, adopted: PlayerTask) {
        self.boss
            .skill_announcements
            .retain(|_, (task, _)| task.player.pawn_handle != adopted.player.pawn_handle);
        let Some(evolution) = &mut self.boss.evolution else { return };
        if evolution.incumbent.is_some_and(|player| player.pawn_handle == adopted.player.pawn_handle) {
            evolution.incumbent = Some(adopted.player);
        }
        if evolution
            .retiring
            .is_some_and(|task| task.round == adopted.round && task.player.pawn_handle == adopted.player.pawn_handle)
        {
            evolution.retiring = Some(adopted);
        }
        if let (Some(previous), Some(handoff)) = (previous, &mut evolution.handoff)
            && handoff.successor == Some(previous.player)
        {
            handoff.successor = Some(adopted.player);
        }
    }

    pub(super) fn boss_evolution_kill(&self, victim: i32, attacker: i32) {
        if self.boss.evolution.is_none() || victim == attacker || self.controller.phase() != Phase::Running {
            return;
        }
        let Some(player) = LivePlayer::resolve(attacker).filter(|player| self.combat_task(*player).is_some()) else {
            return;
        };
        let Some(settings) = self.controller.current_mode().and_then(|mode| mode.world.boss_evolution.as_ref()) else {
            return;
        };
        let (health, armor) = settings
            .kill_growth
            .grow(s2sdk::GetClientHealth(player.slot), s2sdk::GetClientArmor(player.slot));
        s2sdk::SetClientHealth(player.slot, health);
        if self.player_state(player).is_none_or(|state| state.mechanisms.energy_shield.is_none()) {
            s2sdk::SetClientArmor(player.slot, armor);
        }
    }

    pub(super) fn update_boss_evolution(&mut self, now: f32) -> Result<(), Fault> {
        let Some(evolution) = &mut self.boss.evolution else { return Ok(()) };
        if now < evolution.due {
            return if evolution.handoff.is_some() {
                self.settle_boss_handoff(now)
            } else {
                self.apply_pending_boss_skill(now)
            };
        }
        let incumbent = evolution.incumbent;
        let Some(mode) = self.controller.current_mode() else { return Ok(()) };
        let Some(settings) = mode.world.boss_evolution.as_ref() else {
            return Ok(());
        };
        evolution.due = now + settings.heal_interval_seconds;
        let mut players = (0..s2sdk::GetMaxClients())
            .filter_map(LivePlayer::resolve)
            .filter(|live| matches!(s2sdk::GetClientTeam(live.slot) as i32, 2 | 3))
            .filter_map(|live| self.combat_task(live))
            .map(|task| (task.player, s2sdk::GetClientHealth(task.player.slot)))
            .collect::<Vec<_>>();
        let (next, exceeded_threshold) = settings.advance(&mut players, incumbent);
        let nominee_random_damage = exceeded_threshold && settings.random_damage.is_some();
        for &(identity, health) in &players {
            s2sdk::SetClientHealth(identity.slot, health);
        }
        let evolution = self.boss.evolution.as_mut().expect("active election");
        evolution.random_damage = settings.random_damage.is_some()
            && players
                .iter()
                .any(|(player, health)| Some(*player) == incumbent && settings.threshold_hp.exceeded(*health, players.len()));
        // An empty seat must not abandon the previous pawn's retirement receipt.
        if next == incumbent && (next.is_some() || evolution.retiring.is_none()) {
            if evolution.handoff.take().is_some()
                && let Some(task) = evolution.retiring.take()
            {
                // The old overlay may already be stripped while native equipment cleanup is pending.
                evolution.skill_pending |= evolution.incumbent_skill.is_some()
                    && self
                        .birth_layers
                        .get(&task.player.slot)
                        .is_none_or(|(owner, layers, _)| *owner != task || layers.pack((OverlayPriority::Boss, BOSS_EVOLUTION_ORDER)).is_none());
            }
            self.reconcile_periodic_leaders(next, now);
            return self.apply_pending_boss_skill(now);
        }
        if let Some(handoff) = &mut evolution.handoff
            && next == handoff.successor
        {
            handoff.random_damage = nominee_random_damage;
            return self.settle_boss_handoff(now);
        }
        let recipient = |player: PlayerIdentity| GrantRecipient {
            player: player.slot,
            team: if s2sdk::GetClientTeam(player.slot) == s2sdk::CSTeam::T {
                RuleTeam::Terrorists
            } else {
                RuleTeam::CounterTerrorists
            },
        };
        let skill = self
            .controller
            .config()
            .and_then(|config| plan_v2_evolution_handoff(mode, config, incumbent.map(recipient), next.map(recipient), |_, _| true, &mut self.rng))
            .and_then(|plan| match plan.assignment {
                GrantAssignment::Auto(skill) => Some(skill),
                GrantAssignment::ChoiceOffer { .. } => None,
            });
        let round = self.controller.generation();
        let evolution = self.boss.evolution.as_mut().expect("active election");
        evolution.retiring = evolution.retiring.or_else(|| incumbent.map(|player| PlayerTask { round, player }));
        evolution.handoff = Some(Handoff {
            successor: next,
            random_damage: nominee_random_damage,
            skill,
        });
        self.settle_boss_handoff(now)
    }

    fn settle_boss_handoff(&mut self, now: f32) -> Result<(), Fault> {
        let evolution = self.boss.evolution.as_ref().expect("active election");
        if let Some(task) = evolution.retiring {
            let pool_retired = self.remove_player_packs(task, &[(OverlayPriority::Boss, BOSS_EVOLUTION_ORDER)], now);
            let grants_retired = self.retire_periodic_leader_grants(now);
            if !pool_retired? || !grants_retired {
                return Ok(());
            }
        }
        let evolution = self.boss.evolution.as_mut().expect("active election");
        let handoff = evolution.handoff.take().expect("pending election");
        evolution.retiring = None;
        let next = handoff.successor.filter(|player| self.players.identity(player.slot) == Some(*player));
        evolution.incumbent = next;
        evolution.random_damage = next.is_some() && handoff.random_damage;
        evolution.incumbent_skill = next.and(handoff.skill);
        evolution.skill_pending = evolution.incumbent_skill.is_some();
        if let Some(player) = next {
            self.broadcast("boss.evolution_selected", &[("player", &crate::game::player_name(player.slot))]);
        }
        self.reconcile_periodic_leaders(next, now);
        self.apply_pending_boss_skill(now)
    }

    fn apply_pending_boss_skill(&mut self, now: f32) -> Result<(), Fault> {
        let Some(evolution) = self.boss.evolution.as_ref().filter(|evolution| evolution.skill_pending) else {
            return Ok(());
        };
        let Some(player) = evolution.incumbent else { return Ok(()) };
        let round = self.controller.generation();
        let task = PlayerTask { round, player };
        if self.rules.has_takeover_revocation(task)
            || self.equipment_lifecycle.overlay_request(task).is_some()
            || self.owned_live_task_player(task).is_none()
        {
            return Ok(());
        }
        if self
            .effects
            .get(&player.slot)
            .is_some_and(|effect| effect.identity == player && effect.round == round && !effect.has_pending_loadout())
        {
            let skill = evolution.incumbent_skill.clone().expect("pending incumbent skill");
            self.set_player_pack(task, OverlayPriority::Boss, BOSS_EVOLUTION_ORDER, Some(*skill.pack.clone()), now)?;
            if let Some(evolution) = &mut self.boss.evolution {
                evolution.skill_pending = false;
            }
            self.boss_skill_applied(task, skill);
        }
        Ok(())
    }

    pub(super) fn boss_skill_applied(&mut self, task: PlayerTask, skill: ResolvedPoolEntry) {
        self.boss.skill_announcements.insert(task.player.slot, (task, skill));
        if self.equipment_lifecycle.overlay_request(task).is_none() {
            self.finish_boss_skill_delivery(task);
        }
    }

    pub(super) fn finish_boss_skill_delivery(&mut self, task: PlayerTask) {
        let slot = task.player.slot;
        if !self.boss.skill_announcements.get(&slot).is_some_and(|(owner, _)| *owner == task) {
            return;
        }
        let (_, skill) = self.boss.skill_announcements.remove(&slot).expect("matching announcement");
        if self.owned_live_task_player(task).is_none()
            || !self.birth_layers.get(&slot).is_some_and(|(owner, layers, _)| {
                *owner == task && layers.pack((OverlayPriority::Boss, BOSS_EVOLUTION_ORDER)) == Some(skill.pack.as_ref())
            })
        {
            return;
        }
        let localized = skill
            .name_key
            .as_deref()
            .and_then(|key| self.texts.render(&crate::i18n::language(slot, &self.texts), key, &[]).ok());
        let name = localized.as_deref().or(skill.name.as_deref()).unwrap_or(&skill.id);
        self.say(slot, "boss.evolution_skill", &[("skill", name)]);
    }
}
