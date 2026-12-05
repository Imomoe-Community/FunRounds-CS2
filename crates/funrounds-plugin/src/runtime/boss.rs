// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{EventCapabilities, Runtime};
use crate::{capability::Probe, fault::Fault, game::LivePlayer, s2sdk};
use funrounds_core::{BOSS_EVOLUTION_INTERVAL, Capabilities, Phase, PlayerIdentity, PlayerTask, boss_evolution_growth, boss_evolution_tick};

#[derive(Default)]
pub(super) struct State {
    evolution: Option<Evolution>,
    pub(super) battle: Option<super::boss_battle::Battle>,
    pub(super) battle_opening: Option<super::boss_battle::Opening>,
}

struct Evolution {
    due: f32,
    incumbent: Option<PlayerIdentity>,
    random_damage: bool,
    pending_skill: Option<funrounds_core::AbilityGroup>,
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

    pub(super) fn boss_overlay_owned_on_takeover(&self) -> bool {
        self.boss.evolution.is_some() || self.boss.battle.is_some()
    }
    pub(super) fn begin_boss_cleanup(&mut self) {
        self.boss.evolution = None;
        self.begin_boss_battle_cleanup();
    }

    pub(super) fn start_boss_evolution(&mut self) {
        self.boss.evolution = self
            .controller
            .current_mode()
            .and_then(|mode| mode.boss_evolution.as_ref())
            .map(|_| Evolution {
                due: s2sdk::GetGameTime() + BOSS_EVOLUTION_INTERVAL,
                incumbent: None,
                random_damage: false,
                pending_skill: None,
            });
    }

    pub(super) fn boss_random_damage(&self) -> bool {
        self.boss.evolution.as_ref().is_some_and(|evolution| evolution.random_damage)
    }

    pub(super) fn retire_boss_evolution(&mut self, identity: PlayerIdentity) {
        if let Some(evolution) = &mut self.boss.evolution
            && evolution.incumbent == Some(identity)
        {
            evolution.incumbent = None;
            evolution.random_damage = false;
            evolution.pending_skill = None;
        }
    }

    pub(super) fn retire_boss_evolution_for_takeover(&mut self, task: PlayerTask, now: f32) -> Result<(), Fault> {
        if let Some(evolution) = &mut self.boss.evolution
            && evolution
                .incumbent
                .is_some_and(|identity| identity.pawn_handle == task.player.pawn_handle)
        {
            evolution.incumbent = None;
            evolution.random_damage = false;
            evolution.pending_skill = None;
            self.set_player_overlay(task, Default::default(), now)?;
        }
        Ok(())
    }

    pub(super) fn boss_evolution_kill(&self, victim: i32, attacker: i32) {
        if self.boss.evolution.is_none() || victim == attacker || self.controller.phase() != Phase::Running {
            return;
        }
        let Some(player) = LivePlayer::resolve(attacker).filter(|player| self.combat_task(*player).is_some()) else {
            return;
        };
        let (health, armor) = boss_evolution_growth(s2sdk::GetClientHealth(player.slot), s2sdk::GetClientArmor(player.slot));
        s2sdk::SetClientHealth(player.slot, health);
        if !self.controller.current_mode().is_some_and(|mode| mode.energy_shield) {
            s2sdk::SetClientArmor(player.slot, armor);
        }
    }

    pub(super) fn update_boss_evolution(&mut self, now: f32) -> Result<(), Fault> {
        let Some(evolution) = &mut self.boss.evolution else { return Ok(()) };
        if now < evolution.due {
            return self.apply_pending_boss_skill(now);
        }
        evolution.due = now + BOSS_EVOLUTION_INTERVAL;
        let incumbent = evolution.incumbent;
        let Some(mode) = self.controller.current_mode() else { return Ok(()) };
        let (Some(settings), Some(pool)) = (mode.boss_evolution.as_ref(), mode.boss_abilities.clone()) else {
            return Ok(());
        };
        let mut players = (0..s2sdk::GetMaxClients())
            .filter_map(LivePlayer::resolve)
            .filter(|live| matches!(s2sdk::GetClientTeam(live.slot) as i32, 2 | 3))
            .filter_map(|live| self.combat_task(live))
            .map(|task| (task.player, s2sdk::GetClientHealth(task.player.slot)))
            .collect::<Vec<_>>();
        let (next, exceeded_threshold) = boss_evolution_tick(&mut players, incumbent, settings.threshold_hp);
        let random_damage = exceeded_threshold && settings.random_damage.is_some();
        for (identity, health) in players.iter().copied() {
            s2sdk::SetClientHealth(identity.slot, health);
        }
        let round = self.controller.generation();
        let pending_skill = if next != incumbent {
            if let Some(player) = incumbent {
                self.set_player_overlay(PlayerTask { round, player }, Default::default(), now)?;
            }
            next.map(|player| {
                let skill = pool.draw(&mut self.rng);
                if self.diagnostics() {
                    crate::logging::emit!(
                        Debug,
                        "boss",
                        "boss_evolution draw slot={} pawn={} group={}",
                        player.slot,
                        player.pawn_handle,
                        skill.key
                    );
                }
                skill.clone()
            })
        } else {
            self.boss.evolution.as_mut().expect("same evolution").pending_skill.take()
        };
        if let Some(evolution) = &mut self.boss.evolution {
            evolution.incumbent = next;
            evolution.random_damage = random_damage;
            evolution.pending_skill = pending_skill;
        }
        if let Some(player) = next.filter(|_| next != incumbent) {
            self.broadcast("boss.evolution_selected", &[("player", &crate::game::player_name(player.slot))]);
        }
        if self.diagnostics() {
            crate::logging::emit!(
                Debug,
                "boss",
                "boss_evolution tick time={now:.3} boss={:?} random_damage={random_damage} health={:?}",
                next.map(|player| player.slot),
                players.iter().map(|(player, hp)| (player.slot, hp)).collect::<Vec<_>>(),
            );
        }
        self.apply_pending_boss_skill(now)
    }

    fn apply_pending_boss_skill(&mut self, now: f32) -> Result<(), Fault> {
        let Some(evolution) = &mut self.boss.evolution else { return Ok(()) };
        let Some(player) = evolution.incumbent else { return Ok(()) };
        let round = self.controller.generation();
        if self
            .effects
            .get(&player.slot)
            .is_some_and(|effect| effect.identity == player && effect.round == round && !effect.has_pending_loadout())
        {
            let Some(skill) = evolution.pending_skill.take() else { return Ok(()) };
            let task = PlayerTask { round, player };
            self.set_player_overlay(task, skill.abilities, now)?;
            if LivePlayer::resolve(player.slot)
                .is_some_and(|live| self.combat_task(live) == Some(task) && self.player_overlay(live) == skill.abilities)
            {
                self.announce_boss_skill(player.slot, &skill);
            }
        }
        Ok(())
    }

    pub(super) fn announce_boss_skill(&self, slot: i32, skill: &funrounds_core::AbilityGroup) {
        let localized = skill
            .name_key
            .as_deref()
            .and_then(|key| self.texts.render(&crate::i18n::language(slot, &self.texts), key, &[]).ok());
        let name = localized.as_deref().or(skill.name.as_deref()).unwrap_or(&skill.key);
        self.say(slot, "boss.evolution_skill", &[("skill", name)]);
    }
}
