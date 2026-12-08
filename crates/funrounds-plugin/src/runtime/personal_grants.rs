// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use crate::choice_hud::{self, Card, Pick, View};
use funrounds_core::v2::{
    self, CapabilityPack, GrantAssignment, GrantLifecycle, GrantRecipient, OverlayPriority, PlannedGrant, ResolvedPoolEntry, RuleTeam,
};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

#[derive(Clone)]
struct Offer {
    channel_id: String,
    priority: OverlayPriority,
    order: u64,
    timeout: f32,
    allow_skip_random: bool,
    passive: bool,
    is_clutch: bool,
    cards: Vec<ResolvedPoolEntry>,
    team_aura: Option<ResolvedPoolEntry>,
    aura_include_self: bool,
    lifecycle: GrantLifecycle,
    deadline: Option<f32>,
}

impl Offer {
    fn choose(&self, pick: Pick, rng: &mut impl rand::Rng) -> Option<&ResolvedPoolEntry> {
        match pick {
            Pick::Card(index) => self.cards.get(index),
            Pick::Random if self.allow_skip_random => v2::pick_timeout_fallback(&self.cards, rng),
            Pick::Random => None,
        }
    }
}

struct Choices {
    task: PlayerTask,
    queue: VecDeque<Offer>,
}

#[derive(Clone)]
struct PersistedGrant {
    channel_id: String,
    priority: OverlayPriority,
    order: u64,
    pack: CapabilityPack,
}

struct AliveAura {
    source: PlayerTask,
    recipient: PlayerTask,
    order: u64,
    channel_id: String,
    revoking: bool,
}

enum LeaderHandoff {
    Retire(Option<PlayerTask>),
    Deliver { leader: PlayerTask, delivery: LeaderDelivery },
}

enum LeaderDelivery {
    AwaitChoice,
    Entries(Vec<GrantStep>),
}

struct GrantStep {
    task: PlayerTask,
    overlay: (OverlayPriority, u64),
    entry: ResolvedPoolEntry,
    aura: bool,
}

fn leader_entries(
    leader: PlayerTask,
    overlay: (OverlayPriority, u64),
    entry: ResolvedPoolEntry,
    aura: Option<(ResolvedPoolEntry, bool)>,
    roster: &[(PlayerTask, i32)],
) -> LeaderDelivery {
    let mut steps = vec![GrantStep {
        task: leader,
        overlay,
        entry,
        aura: false,
    }];
    if let Some((aura, include_self)) = aura {
        steps.extend(aura_recipients(leader, include_self, roster).map(|task| GrantStep {
            task,
            overlay: (OverlayPriority::TeamAura, overlay.1 + 1),
            entry: aura.clone(),
            aura: true,
        }));
    }
    LeaderDelivery::Entries(steps)
}

fn aura_recipients(owner: PlayerTask, include_self: bool, roster: &[(PlayerTask, i32)]) -> impl Iterator<Item = PlayerTask> + '_ {
    let team = roster.iter().find(|(task, _)| *task == owner).map(|(_, team)| *team);
    roster
        .iter()
        .filter_map(move |&(task, candidate_team)| (Some(candidate_team) == team && (include_self || task != owner)).then_some(task))
}

#[derive(Clone)]
struct DisplayGrant {
    channel_id: String,
    id: String,
    name: Option<String>,
    name_key: Option<String>,
}

#[derive(Default)]
pub(super) struct State {
    pending_start: bool,
    choices: HashMap<i32, Choices>,
    /// Round-lifetime assignments survive pawn replacement for the same connection.
    picked: HashMap<u64, Vec<PersistedGrant>>,
    awarded_labels: HashMap<u64, Vec<DisplayGrant>>,
    active: BTreeMap<(i32, OverlayPriority, u64), (PlayerTask, CapabilityPack)>,
    active_channels: HashMap<String, Vec<(PlayerTask, OverlayPriority, u64)>>,
    alive_auras: Vec<AliveAura>,
    periodic_tasks: HashMap<String, PlayerTask>,
    pending_handoffs: HashMap<String, LeaderHandoff>,
    clutch_peaks: v2::ClutchRoundPeaks,
    triggered_clutch_channels: HashSet<String>,
    next_order: u64,
    pub(super) native_dirty: HashMap<i32, PlayerTask>,
    pub(super) first_damage: HashSet<u64>,
}

#[cfg(test)]
impl State {
    pub(super) fn aura_revocation_pending(&self, task: PlayerTask) -> bool {
        self.alive_auras.iter().any(|aura| aura.recipient == task && aura.revoking)
    }

    pub(super) fn pending_leader_overlay(&self, channel: &str) -> Option<(OverlayPriority, u64)> {
        match self.pending_handoffs.get(channel)? {
            LeaderHandoff::Deliver {
                delivery: LeaderDelivery::Entries(steps),
                ..
            } => steps.first().map(|step| step.overlay),
            _ => None,
        }
    }
}

fn rule_team(team: i32) -> Option<RuleTeam> {
    match team {
        2 => Some(RuleTeam::Terrorists),
        3 => Some(RuleTeam::CounterTerrorists),
        _ => None,
    }
}

impl Runtime {
    pub(super) fn schedule_personal_round(&mut self) {
        self.personal_grants.pending_start = self.controller.current_mode().is_some_and(|mode| !mode.grants.is_empty());
    }

    fn personal_roster(&self) -> Vec<(PlayerTask, i32)> {
        (0..s2sdk::GetMaxClients())
            .filter_map(|slot| {
                let player = LivePlayer::resolve(slot).filter(|&player| super::mutators::playing_pawn(player))?;
                let task = self.combat_task(player)?;
                (!self.personal_birth_aborted(task)).then(|| (task, s2sdk::GetClientTeam(slot) as i32))
            })
            .collect()
    }

    fn personal_birth_aborted(&self, task: PlayerTask) -> bool {
        self.equipment_lifecycle.birth_aborted(task)
            || self
                .effects
                .get(&task.player.slot)
                .is_some_and(|effect| effect.identity == task.player && effect.round == task.round && effect.birth_aborted())
    }

    fn personal_live(&self, task: PlayerTask) -> bool {
        !self.personal_birth_aborted(task)
            && LivePlayer::resolve(task.player.slot)
                .is_some_and(|player| self.combat_task(player) == Some(task) && self.visual_effect_ready(task, player))
    }

    fn recipients(roster: &[(PlayerTask, i32)]) -> Vec<GrantRecipient> {
        roster
            .iter()
            .filter_map(|(task, team)| {
                Some(GrantRecipient {
                    player: task.player.slot,
                    team: rule_team(*team)?,
                })
            })
            .collect()
    }

    fn occupied_world_keys(&self) -> &std::collections::BTreeSet<v2::MutatorKey> {
        self.mutators
            .as_ref()
            .map_or_else(|| empty_world_keys(), |state| state.occupied_world_keys())
    }

    fn establish_personal_round(&mut self, now: f32) {
        let roster = self.personal_roster();
        if roster.is_empty() || roster.iter().any(|(task, _)| !self.personal_live(*task)) {
            return;
        }
        self.personal_grants.pending_start = false;
        let Some(mode) = self.controller.current_mode().cloned() else { return };
        let Some(config) = self.controller.config().cloned() else { return };
        let recipients = Self::recipients(&roster);
        let eligible_slots = recipients.iter().map(|recipient| recipient.player).collect::<HashSet<_>>();
        let occupied = self.occupied_world_keys().clone();
        let plans = plan_v2_channels(
            &mode,
            &config,
            &recipients,
            None,
            &occupied,
            |recipient, _| eligible_slots.contains(&recipient.player),
            &mut self.rng,
        );
        for (channel_id, grant) in plans {
            let Some(channel) = mode.grants.iter().find(|channel| channel.id == channel_id) else {
                continue;
            };
            let order = self.allocate_order();
            self.apply_planned(channel, order, grant, &roster, now);
        }
    }

    fn apply_planned(&mut self, channel: &v2::GrantChannel, order: u64, planned: PlannedGrant, roster: &[(PlayerTask, i32)], now: f32) {
        let task = roster
            .iter()
            .find(|(task, _)| task.player.slot == planned.recipient.player)
            .map(|(task, _)| *task);
        let Some(task) = task else { return };
        let primary_priority = channel.layer.overlay_priority();
        let channel_id = channel.id.as_str();
        let lifecycle = channel.lifecycle;
        match planned.assignment {
            GrantAssignment::Auto(entry) => {
                self.assign_entry(task, channel_id, lifecycle, (primary_priority, order * 2), &entry, now);
                self.apply_team_aura(
                    task,
                    channel_id,
                    planned.team_aura.as_ref().map(|aura| (aura, planned.aura_include_self)),
                    lifecycle,
                    order * 2 + 1,
                    (roster, now),
                );
            }
            GrantAssignment::ChoiceOffer {
                offers,
                timeout_seconds,
                allow_skip_random,
                passive,
            } => {
                let is_clutch = matches!(channel.select, v2::GrantSelect::ClutchUnderdog { .. });
                let resolved_passive = passive.unwrap_or(is_clutch);
                self.enqueue_choice(
                    task,
                    Offer {
                        channel_id: channel_id.to_owned(),
                        priority: primary_priority,
                        order: order * 2,
                        timeout: timeout_seconds,
                        allow_skip_random,
                        passive: resolved_passive,
                        is_clutch,
                        cards: offers,
                        team_aura: planned.team_aura,
                        aura_include_self: planned.aura_include_self,
                        lifecycle,
                        deadline: None,
                    },
                );
            }
        }
    }

    fn apply_entry(&mut self, task: PlayerTask, channel_id: &str, overlay: (OverlayPriority, u64), entry: &ResolvedPoolEntry, now: f32) -> bool {
        let (priority, order) = overlay;
        let applied = self.apply_pack(task, priority, order, Some(*entry.pack.clone()), now);
        if applied {
            self.track_channel_pack(channel_id, task, priority, order);
            let labels = self
                .personal_grants
                .awarded_labels
                .entry(task.player.connection_generation())
                .or_default();
            if !labels.iter().any(|existing| existing.id == entry.id) {
                labels.push(DisplayGrant {
                    channel_id: channel_id.to_owned(),
                    id: entry.id.clone(),
                    name: entry.name.clone(),
                    name_key: entry.name_key.clone(),
                });
            }
            let name = self.entry_name(task.player.slot, entry);
            self.say(task.player.slot, "choice.selected", &[("name", &name)]);
            let banner_grant = self.banner_grant_text(task.player.slot);
            crate::round_banner_hud::update_grant(task.player.slot, &banner_grant);
        }
        applied
    }

    fn assign_entry(
        &mut self,
        task: PlayerTask,
        channel_id: &str,
        lifecycle: GrantLifecycle,
        overlay: (OverlayPriority, u64),
        entry: &ResolvedPoolEntry,
        now: f32,
    ) {
        if lifecycle == GrantLifecycle::Round {
            self.save_round_entry(task, channel_id, overlay, entry);
        }
        self.apply_entry(task, channel_id, overlay, entry, now);
    }

    fn save_round_entry(&mut self, task: PlayerTask, channel_id: &str, (priority, order): (OverlayPriority, u64), entry: &ResolvedPoolEntry) {
        self.personal_grants
            .picked
            .entry(task.player.connection_generation())
            .or_default()
            .push(PersistedGrant {
                channel_id: channel_id.to_owned(),
                priority,
                order,
                pack: *entry.pack.clone(),
            });
    }

    fn apply_team_aura(
        &mut self,
        owner: PlayerTask,
        channel_id: &str,
        aura: Option<(&ResolvedPoolEntry, bool)>,
        lifecycle: GrantLifecycle,
        order: u64,
        roster: (&[(PlayerTask, i32)], f32),
    ) {
        let (roster, now) = roster;
        let Some((aura, include_self)) = aura else { return };
        for task in aura_recipients(owner, include_self, roster) {
            if lifecycle == GrantLifecycle::AliveBound {
                self.track_alive_aura(owner, task, order, channel_id);
            }
            self.assign_entry(task, channel_id, lifecycle, (OverlayPriority::TeamAura, order), aura, now);
        }
    }

    fn track_alive_aura(&mut self, source: PlayerTask, recipient: PlayerTask, order: u64, channel_id: &str) {
        if !self
            .personal_grants
            .alive_auras
            .iter()
            .any(|aura| aura.recipient == recipient && aura.order == order)
        {
            self.personal_grants.alive_auras.push(AliveAura {
                source,
                recipient,
                order,
                channel_id: channel_id.to_owned(),
                revoking: false,
            });
        }
    }

    fn apply_pack(&mut self, task: PlayerTask, priority: OverlayPriority, order: u64, pack: Option<CapabilityPack>, now: f32) -> bool {
        let Some(pack) = pack else {
            return self.revoke_grant(task, priority, order, now);
        };
        let key = (task.player.slot, priority, order);
        if self
            .personal_grants
            .active
            .get(&key)
            .is_some_and(|(owner, active)| *owner == task && *active == pack)
        {
            return true;
        }
        if let Err(fault) = self.set_player_pack(task, priority, order, Some(pack.clone()), now) {
            self.record_fault(fault);
            false
        } else {
            self.personal_grants.active.insert(key, (task, pack));
            true
        }
    }

    fn allocate_order(&mut self) -> u64 {
        // Order zero is reserved for boss evolution. Each grant owns two
        // adjacent orders for its primary and aura packs.
        self.personal_grants.next_order += 1;
        self.personal_grants.next_order
    }

    fn track_channel_pack(&mut self, channel_id: &str, task: PlayerTask, priority: OverlayPriority, order: u64) {
        let active = self.personal_grants.active_channels.entry(channel_id.to_owned()).or_default();
        if !active.contains(&(task, priority, order)) {
            active.push((task, priority, order));
        }
    }

    fn enqueue_choice(&mut self, task: PlayerTask, offer: Offer) {
        self.personal_grants
            .choices
            .entry(task.player.slot)
            .or_insert_with(|| Choices {
                task,
                queue: VecDeque::new(),
            })
            .queue
            .push_back(offer);
    }

    pub(super) fn update_personal_round(&mut self, now: f32) {
        if !matches!(self.controller.phase(), Phase::Preparing | Phase::Running) {
            return;
        }
        if self.personal_grants.pending_start {
            self.establish_personal_round(now);
        }
        self.observe_clutch_peaks();
        if self.controller.phase() == Phase::Running && !self.personal_grants.pending_start {
            self.evaluate_clutch_grants(now);
        }
        self.revoke_departed_auras(now);
        self.drain_personal_handoffs(now);
        self.reconcile_persisted(now);
        let slots: Vec<_> = self.personal_grants.choices.keys().copied().collect();
        for slot in slots {
            let Some(choices) = self.personal_grants.choices.get(&slot) else {
                continue;
            };
            let task = choices.task;
            if !self.personal_live(task) {
                if self.personal_birth_aborted(task) || !LivePlayer::resolve(slot).is_some_and(|player| self.combat_task(player) == Some(task)) {
                    self.abandon_personal_player(slot);
                }
                continue;
            }
            let Some(offer) = choices.queue.front() else { continue };
            if offer.deadline.is_some_and(|deadline| now >= deadline) {
                let Some(entry) = v2::pick_timeout_fallback(&offer.cards, &mut self.rng).cloned() else {
                    self.abandon_personal_player(slot);
                    continue;
                };
                self.finish_choice(slot, entry, now);
                if self.personal_grants.choices.contains_key(&slot) {
                    self.show_choice(slot, now);
                }
            } else if let Some(deadline) = offer.deadline {
                let remaining = ((deadline - now).ceil() as u32).max(1);
                choice_hud::update_countdown(slot, remaining);
            } else {
                self.show_choice(slot, now);
            }
        }
    }

    fn reconcile_persisted(&mut self, now: f32) {
        for (task, _) in self.personal_roster() {
            self.reconcile_saved_grants(task, now);
        }
    }

    fn reconcile_saved_grants(&mut self, task: PlayerTask, now: f32) {
        if !self.personal_live(task) || self.rules.has_takeover_revocation(task) {
            return;
        }
        let grants = self
            .personal_grants
            .picked
            .get(&task.player.connection_generation())
            .cloned()
            .unwrap_or_default();
        for grant in grants {
            if self.apply_pack(task, grant.priority, grant.order, Some(grant.pack), now) {
                self.track_channel_pack(&grant.channel_id, task, grant.priority, grant.order);
            }
        }
    }

    /// Called once per boss election, with the exact elected life.
    pub(super) fn reconcile_periodic_leaders(&mut self, incumbent: Option<funrounds_core::PlayerIdentity>, now: f32) {
        let current = incumbent.and_then(|incumbent| {
            self.personal_roster()
                .into_iter()
                .find(|(task, _)| task.player == incumbent)
                .map(|(task, _)| task)
        });
        for id in self.periodic_leader_channels() {
            match self.personal_grants.pending_handoffs.get_mut(&id) {
                Some(LeaderHandoff::Retire(next)) => *next = current,
                Some(LeaderHandoff::Deliver { leader, .. }) if Some(*leader) == current => (),
                None if self.personal_grants.periodic_tasks.get(&id).copied() == current => (),
                _ => {
                    self.clear_channel(&id, now);
                    self.personal_grants.pending_handoffs.insert(id, LeaderHandoff::Retire(current));
                }
            }
        }
        self.revoke_departed_auras(now);
        self.drain_personal_handoffs(now);
    }

    fn periodic_leader_channels(&self) -> Vec<String> {
        self.controller
            .current_mode()
            .into_iter()
            .flat_map(|mode| &mode.grants)
            .filter(|channel| matches!(channel.select, v2::GrantSelect::PeriodicLeader {}))
            .map(|channel| channel.id.clone())
            .collect()
    }

    pub(super) fn retire_periodic_leader_grants(&mut self, now: f32) -> bool {
        let channels = self.periodic_leader_channels();
        if channels.is_empty() {
            return true;
        }
        for id in &channels {
            self.personal_grants.pending_handoffs.remove(id);
            self.clear_channel(id, now);
        }
        self.revoke_departed_auras(now);
        for id in &channels {
            self.revoke_channel_packs(id, now);
        }
        channels.iter().all(|id| self.channel_retired(id))
    }

    fn revoke_channel_packs(&mut self, channel_id: &str, now: f32) {
        let packs = self.personal_grants.active_channels.get(channel_id).cloned().unwrap_or_default();
        for (task, priority, order) in packs {
            if !self
                .personal_grants
                .alive_auras
                .iter()
                .any(|aura| priority == OverlayPriority::TeamAura && aura.recipient == task && aura.order == order)
            {
                self.revoke_grant(task, priority, order, now);
            }
        }
    }

    fn channel_retired(&self, channel_id: &str) -> bool {
        !self.personal_grants.active_channels.contains_key(channel_id)
            && !self.personal_grants.alive_auras.iter().any(|aura| aura.channel_id == channel_id)
    }

    fn drain_personal_handoffs(&mut self, now: f32) {
        if self.personal_grants.pending_handoffs.is_empty() {
            return;
        }
        let Some(mode) = self.controller.current_mode().cloned() else { return };
        let Some(config) = self.controller.config().cloned() else { return };
        let roster = self.personal_roster();
        let recipients = Self::recipients(&roster);
        let occupied = self.occupied_world_keys().clone();
        for channel in &mode.grants {
            let Some(mut handoff) = self.personal_grants.pending_handoffs.remove(&channel.id) else {
                continue;
            };
            if let LeaderHandoff::Retire(next) = handoff {
                self.revoke_channel_packs(&channel.id, now);
                if !self.channel_retired(&channel.id) {
                    self.personal_grants.pending_handoffs.insert(channel.id.clone(), handoff);
                    continue;
                }
                let Some(leader) = next else { continue };
                let team = roster.iter().find(|(task, _)| *task == leader).and_then(|(_, team)| rule_team(*team));
                let Some(team) = team.filter(|_| self.personal_live(leader) && !self.rules.has_takeover_revocation(leader)) else {
                    self.personal_grants.pending_handoffs.insert(channel.id.clone(), handoff);
                    continue;
                };
                let plan = v2::plan_grant_channel(
                    channel,
                    &config,
                    v2::GrantContext {
                        recipients: &recipients,
                        leader: Some(GrantRecipient {
                            player: leader.player.slot,
                            team,
                        }),
                        occupied_world_keys: &occupied,
                    },
                    |recipient, _| recipient.player == leader.player.slot,
                    &mut self.rng,
                )
                .into_iter()
                .next();
                let Some(plan) = plan else {
                    self.personal_grants.periodic_tasks.insert(channel.id.clone(), leader);
                    continue;
                };
                let order = self.allocate_order();
                let delivery = match plan.assignment {
                    GrantAssignment::Auto(entry) => leader_entries(
                        leader,
                        (channel.layer.overlay_priority(), order * 2),
                        entry,
                        plan.team_aura.map(|aura| (aura, plan.aura_include_self)),
                        &roster,
                    ),
                    GrantAssignment::ChoiceOffer { .. } => {
                        self.apply_planned(channel, order, plan, &roster, now);
                        LeaderDelivery::AwaitChoice
                    }
                };
                handoff = LeaderHandoff::Deliver { leader, delivery };
            }
            if let LeaderHandoff::Deliver {
                leader,
                delivery: LeaderDelivery::Entries(ref mut steps),
            } = handoff
                && self.personal_live(leader)
                && !self.rules.has_takeover_revocation(leader)
            {
                steps.retain(|step| {
                    let task = step.task;
                    if self.players.identity(task.player.slot) != Some(task.player) || self.personal_birth_aborted(task) {
                        return false;
                    }
                    if !self.personal_live(task) || self.rules.has_takeover_revocation(task) {
                        return true;
                    }
                    if step.aura && s2sdk::GetClientTeam(task.player.slot) != s2sdk::GetClientTeam(leader.player.slot) {
                        return false;
                    }
                    if step.aura && channel.lifecycle == GrantLifecycle::AliveBound {
                        self.track_alive_aura(leader, task, step.overlay.1, &channel.id);
                    }
                    if !self.apply_entry(task, &channel.id, step.overlay, &step.entry, now) {
                        return true;
                    }
                    if channel.lifecycle == GrantLifecycle::Round {
                        self.save_round_entry(task, &channel.id, step.overlay, &step.entry);
                    }
                    false
                });
                if steps.is_empty() {
                    self.personal_grants.periodic_tasks.insert(channel.id.clone(), leader);
                    continue;
                }
            }
            self.personal_grants.pending_handoffs.insert(channel.id.clone(), handoff);
        }
    }

    fn clear_channel(&mut self, channel_id: &str, now: f32) {
        self.personal_grants.periodic_tasks.remove(channel_id);
        let choice_slots = self
            .personal_grants
            .choices
            .iter()
            .filter_map(|(&slot, choices)| choices.queue.iter().any(|offer| offer.channel_id == channel_id).then_some(slot))
            .collect::<Vec<_>>();
        for slot in choice_slots {
            let choices = self.personal_grants.choices.get_mut(&slot).expect("selected choice slot");
            let front_removed = choices.queue.front().is_some_and(|offer| offer.channel_id == channel_id);
            choices.queue.retain(|offer| offer.channel_id != channel_id);
            if front_removed {
                choice_hud::close_slot(slot);
                if choices.queue.is_empty() {
                    self.personal_grants.choices.remove(&slot);
                } else {
                    self.show_choice(slot, now);
                }
            }
        }
        for aura in &mut self.personal_grants.alive_auras {
            if aura.channel_id == channel_id {
                aura.revoking = true;
            }
        }
        for picked in self.personal_grants.picked.values_mut() {
            picked.retain(|grant| grant.channel_id != channel_id);
        }
        for labels in self.personal_grants.awarded_labels.values_mut() {
            labels.retain(|grant| grant.channel_id != channel_id);
        }
    }

    pub(super) fn reconcile_personal_takeover(&mut self, owners: &[i32], task: PlayerTask, previous: Option<PlayerTask>) {
        for slot in owners.iter().copied().chain(std::iter::once(task.player.slot)) {
            choice_hud::close_slot(slot);
            self.personal_grants.choices.remove(&slot);
        }
        let Some(previous) = previous else { return };
        let mut restart_channels = Vec::new();
        for (id, handoff) in &mut self.personal_grants.pending_handoffs {
            match handoff {
                LeaderHandoff::Retire(successor) if *successor == Some(previous) => *successor = Some(task),
                LeaderHandoff::Deliver { leader, .. } if *leader == previous => {
                    restart_channels.push(id.clone());
                    *handoff = LeaderHandoff::Retire(Some(task));
                }
                _ => (),
            }
        }
        for id in restart_channels {
            self.clear_channel(&id, s2sdk::GetGameTime());
        }
        for aura in &mut self.personal_grants.alive_auras {
            if aura.recipient == previous {
                aura.recipient = task;
                aura.revoking = true;
            }
        }
        // Keep receipts bound to the physical pawn until its whole donor stack is gone.
        for packs in self.personal_grants.active_channels.values_mut() {
            for (owner, _, _) in packs {
                if *owner == previous {
                    *owner = task;
                }
            }
        }
        let active = &mut self.personal_grants.active;
        let rebound = active
            .iter()
            .filter(|(_, (owner, _))| *owner == previous)
            .map(|(key, _)| *key)
            .collect::<Vec<_>>();
        for key @ (_, priority, order) in rebound {
            let (_, pack) = active.remove(&key).expect("rebound grant key");
            active.insert((task.player.slot, priority, order), (task, pack));
        }
    }

    pub(super) fn finish_takeover_grants(&mut self, task: PlayerTask, keys: &[super::player_overlay::OverlayKey], now: f32) {
        for &(priority, order) in keys {
            self.untrack_grant(task, priority, order);
        }
        self.personal_grants
            .alive_auras
            .retain(|aura| aura.recipient != task || !keys.contains(&(OverlayPriority::TeamAura, aura.order)));
        self.reconcile_saved_grants(task, now);
    }

    fn untrack_grant(&mut self, task: PlayerTask, priority: OverlayPriority, order: u64) {
        let key = (task.player.slot, priority, order);
        if self.personal_grants.active.get(&key).is_some_and(|(owner, _)| *owner == task) {
            self.personal_grants.active.remove(&key);
        }
        self.personal_grants.active_channels.retain(|_, packs| {
            packs.retain(|entry| *entry != (task, priority, order));
            !packs.is_empty()
        });
    }

    fn revoke_grant(&mut self, task: PlayerTask, priority: OverlayPriority, order: u64, now: f32) -> bool {
        match self.remove_player_packs(task, &[(priority, order)], now) {
            Ok(true) => {
                self.untrack_grant(task, priority, order);
                true
            }
            Ok(false) => false,
            Err(fault) => {
                self.record_fault(fault);
                false
            }
        }
    }

    fn revoke_departed_auras(&mut self, now: f32) {
        let mut auras = std::mem::take(&mut self.personal_grants.alive_auras);
        auras.retain_mut(|aura| {
            aura.revoking |=
                self.players.identity(aura.source.player.slot) != Some(aura.source.player) || self.controller.generation() != aura.source.round;
            !aura.revoking || !self.revoke_grant(aura.recipient, OverlayPriority::TeamAura, aura.order, now)
        });
        self.personal_grants.alive_auras = auras;
    }

    pub(super) fn abandon_personal_player(&mut self, slot: i32) {
        choice_hud::close_slot(slot);
        self.personal_grants.choices.remove(&slot);
        let now = s2sdk::GetGameTime();
        for aura in &mut self.personal_grants.alive_auras {
            aura.revoking |= aura.source.player.slot == slot || aura.recipient.player.slot == slot;
        }
        self.revoke_departed_auras(now);
        let entries = self
            .personal_grants
            .active
            .iter()
            .filter_map(|(key, (task, _))| {
                (key.0 == slot
                    && !self
                        .personal_grants
                        .alive_auras
                        .iter()
                        .any(|aura| key.1 == OverlayPriority::TeamAura && aura.recipient == *task && aura.order == key.2))
                .then_some((*key, *task))
            })
            .collect::<Vec<_>>();
        for ((_, priority, order), task) in entries {
            self.apply_pack(task, priority, order, None, now);
        }
    }

    pub(super) fn forget_personal_grants(&mut self, slot: i32) {
        if let Some(connection) = self.players.connection_identity(slot) {
            self.personal_grants.picked.remove(&connection.connection_generation());
            self.personal_grants.awarded_labels.remove(&connection.connection_generation());
        }
    }

    pub(super) fn active_personal_grants_for_slot(&self, slot: i32) -> Vec<String> {
        let Some(connection) = self.players.connection_identity(slot) else {
            return Vec::new();
        };
        let Some(grants) = self.personal_grants.awarded_labels.get(&connection.connection_generation()) else {
            return Vec::new();
        };
        let mut names = Vec::new();
        for grant in grants {
            let label = self
                .entry_text(slot, grant.name.as_deref(), grant.name_key.as_deref())
                .unwrap_or_else(|| grant.id.clone());
            let plain = crate::i18n::plain_text(&label);
            if !plain.is_empty() && !names.contains(&plain) {
                names.push(plain);
            }
        }
        names
    }

    pub(super) fn banner_grant_text(&self, slot: i32) -> String {
        let grants = self.active_personal_grants_for_slot(slot);
        if grants.is_empty() {
            String::new()
        } else {
            self.text(slot, "banner.grant.prefix", &[("grants", &grants.join(" · "))])
        }
    }

    pub(super) fn reset_personal_round(&mut self) {
        let active = std::mem::take(&mut self.personal_grants.active);
        for ((slot, priority, order), (task, _)) in active {
            if LivePlayer::resolve(slot).is_some_and(|player| self.combat_task(player) == Some(task))
                && let Err(fault) = self.set_player_pack(task, priority, order, None, s2sdk::GetGameTime())
            {
                self.record_fault(fault);
            }
        }
        choice_hud::close_all();
        self.personal_grants = State::default();
    }

    pub(super) fn cancel_personal_choices(&mut self) {
        for slot in self.personal_grants.choices.keys().copied().collect::<Vec<_>>() {
            choice_hud::close_slot(slot);
        }
        self.personal_grants.choices.clear();
        self.personal_grants.pending_start = false;
    }

    fn entry_name(&self, slot: i32, entry: &ResolvedPoolEntry) -> String {
        self.entry_text(slot, entry.name.as_deref(), entry.name_key.as_deref())
            .unwrap_or_else(|| entry.id.clone())
    }

    fn entry_text(&self, slot: i32, literal: Option<&str>, key: Option<&str>) -> Option<String> {
        literal.map(str::to_owned).or_else(|| {
            let language = crate::i18n::language(slot, &self.texts);
            self.texts.render(&language, key?, &[]).ok()
        })
    }

    fn clutch_players(&self, roster: &[(PlayerTask, i32)]) -> Vec<v2::ClutchPlayer> {
        roster
            .iter()
            .filter_map(|(task, team)| {
                let recipient = GrantRecipient {
                    player: task.player.slot,
                    team: rule_team(*team)?,
                };
                let health = s2sdk::GetClientHealth(task.player.slot);
                (health > 0).then_some(v2::ClutchPlayer { recipient, health })
            })
            .collect()
    }

    fn observe_clutch_peaks(&mut self) {
        let has_clutch = self
            .controller
            .current_mode()
            .is_some_and(|mode| mode.grants.iter().any(|c| matches!(c.select, v2::GrantSelect::ClutchUnderdog { .. })));
        if !has_clutch {
            return;
        }
        let roster = self.personal_roster();
        let players = self.clutch_players(&roster);
        self.personal_grants.clutch_peaks.observe(&players);
    }

    fn evaluate_clutch_grants(&mut self, now: f32) {
        let Some(mode) = self.controller.current_mode().cloned() else { return };
        if !mode
            .grants
            .iter()
            .any(|channel| matches!(channel.select, v2::GrantSelect::ClutchUnderdog { .. }))
        {
            return;
        }
        let Some(config) = self.controller.config().cloned() else { return };
        let roster = self.personal_roster();
        if roster.is_empty() {
            return;
        }
        let players = self.clutch_players(&roster);
        self.personal_grants.clutch_peaks.observe(&players);
        let peaks = self.personal_grants.clutch_peaks;
        let occupied = self.occupied_world_keys().clone();
        let eligible_slots = players.iter().map(|player| player.recipient.player).collect::<HashSet<_>>();
        for channel in &mode.grants {
            if !matches!(channel.select, v2::GrantSelect::ClutchUnderdog { .. })
                || self.personal_grants.triggered_clutch_channels.contains(&channel.id)
            {
                continue;
            }
            let plans = v2::plan_clutch_grant_channel(
                channel,
                &config,
                &players,
                peaks,
                &occupied,
                |recipient, _| eligible_slots.contains(&recipient.player),
                &mut self.rng,
            );
            if plans.is_empty() {
                continue;
            }
            self.personal_grants.triggered_clutch_channels.insert(channel.id.clone());
            for grant in plans {
                let order = self.allocate_order();
                self.apply_planned(channel, order, grant, &roster, now);
            }
        }
    }

    fn choice_trigger_labels(&self, slot: i32) -> String {
        let zh = crate::i18n::language(slot, &self.texts).starts_with("zh");
        let defaults = funrounds_core::default_capture_triggers();
        let triggers = self
            .controller
            .config()
            .and_then(|config| config.choice_card.as_ref())
            .map_or(defaults.as_slice(), |settings| settings.capture_triggers.as_slice());
        format_trigger_labels(triggers, zh)
    }

    pub(crate) fn choice_capture_triggers(&self) -> Vec<String> {
        self.controller
            .config()
            .and_then(|config| config.choice_card.as_ref())
            .map_or_else(funrounds_core::default_capture_triggers, |settings| settings.capture_triggers.clone())
    }

    fn choice_layout_resource(&self) -> Option<String> {
        self.controller
            .config()
            .and_then(|config| config.choice_card.as_ref())
            .map(|choice| choice.layout_resource.clone())
    }

    fn build_choice_view(&self, slot: i32, offer: &Offer) -> (View, Option<String>) {
        let title_key = if offer.is_clutch {
            "choice.clutch"
        } else {
            match offer.priority {
                OverlayPriority::SkillPick => "choice.skill",
                OverlayPriority::SoloMutator => "choice.solo",
                _ => "choice.badge",
            }
        };
        let header = [
            self.text(slot, "choice.badge", &[]),
            self.text(slot, title_key, &[]),
            self.text(slot, "choice.subtitle", &[]),
        ];
        let cards: Vec<Card> = offer
            .cards
            .iter()
            .map(|entry| Card {
                tone: entry.tone,
                badge: self.text(
                    slot,
                    match entry.tone {
                        funrounds_core::AbilityTone::Positive => "choice.positive",
                        funrounds_core::AbilityTone::Negative => "choice.negative",
                        funrounds_core::AbilityTone::Wild => "choice.wild",
                        funrounds_core::AbilityTone::Neutral => "choice.neutral",
                    },
                    &[],
                ),
                title: self.entry_name(slot, entry),
                description: self
                    .entry_text(slot, entry.description.as_deref(), entry.description_key.as_deref())
                    .unwrap_or_default(),
                hint: self.text(slot, "choice.hint", &[]),
            })
            .collect();
        let passive_hint = offer.passive.then(|| {
            let triggers = self.choice_trigger_labels(slot);
            if triggers.is_empty() {
                self.text(slot, "choice.passive_hint_chat", &[])
            } else {
                self.text(slot, "choice.passive_hint_keys", &[("keys", &triggers)])
            }
        });
        let view = View {
            header,
            cards,
            skip: offer.allow_skip_random.then(|| self.text(slot, "choice.skip", &[])),
            passive_hint: passive_hint.clone(),
            release: offer.passive.then(|| self.text(slot, "choice.release", &[])),
        };
        (view, passive_hint)
    }

    fn show_choice(&mut self, slot: i32, now: f32) {
        while let Some((task, offer)) = self
            .personal_grants
            .choices
            .get(&slot)
            .and_then(|choices| choices.queue.front().map(|offer| (choices.task, offer.clone())))
        {
            if offer.deadline.is_some() {
                return;
            }
            if s2sdk::IsFakeClient(slot) {
                if let Some(entry) = v2::pick_timeout_fallback(&offer.cards, &mut self.rng).cloned() {
                    self.finish_choice(slot, entry, now);
                } else {
                    self.abandon_personal_player(slot);
                }
                continue;
            }
            let (view, passive_hint) = self.build_choice_view(slot, &offer);
            let layout = self.choice_layout_resource();
            if offer.passive {
                let opened = layout.is_some_and(|layout| choice_hud::open(&layout, task, &view, true));
                let hint = passive_hint.as_deref().unwrap_or("");
                if opened {
                    if offer.is_clutch {
                        self.say(slot, "choice.clutch_prompt", &[("hint", hint)]);
                    }
                } else {
                    let choices_summary = view
                        .cards
                        .iter()
                        .enumerate()
                        .map(|(i, card)| format!("{}. {}", i + 1, crate::i18n::plain_text(&card.title)))
                        .collect::<Vec<_>>()
                        .join(" · ");
                    self.say(slot, "choice.passive_chat_fallback", &[("choices", &choices_summary), ("hint", hint)]);
                }
                self.personal_grants.choices.get_mut(&slot).unwrap().queue.front_mut().unwrap().deadline = Some(now + offer.timeout);
                let remaining = (offer.timeout.ceil() as u32).max(1);
                choice_hud::update_countdown(slot, remaining);
                return;
            }
            if let Some(ref resource) = layout
                && crate::custom_hud::layout_mounted(&plugify::Str::from_str(resource))
                && (crate::quick_defuse_hud::is_open(slot) || crate::custom_hud::has_hud_capture(slot))
            {
                return;
            }
            let opened = layout.is_some_and(|layout| choice_hud::open(&layout, task, &view, false));
            if opened {
                self.personal_grants.choices.get_mut(&slot).unwrap().queue.front_mut().unwrap().deadline = Some(now + offer.timeout);
                let remaining = (offer.timeout.ceil() as u32).max(1);
                choice_hud::update_countdown(slot, remaining);
                return;
            }
            if let Some(entry) = v2::pick_timeout_fallback(&offer.cards, &mut self.rng).cloned() {
                self.finish_choice(slot, entry, now);
            } else {
                self.abandon_personal_player(slot);
            }
        }
    }

    fn finish_choice(&mut self, slot: i32, entry: ResolvedPoolEntry, now: f32) {
        choice_hud::close_slot(slot);
        let Some(choices) = self.personal_grants.choices.get_mut(&slot) else {
            return;
        };
        let task = choices.task;
        let Some(offer) = choices.queue.pop_front() else { return };
        if choices.queue.is_empty() {
            self.personal_grants.choices.remove(&slot);
        }
        let team = self.personal_roster();
        if let Some(LeaderHandoff::Deliver {
            leader,
            delivery: delivery @ LeaderDelivery::AwaitChoice,
        }) = self.personal_grants.pending_handoffs.get_mut(&offer.channel_id)
            && *leader == task
        {
            *delivery = leader_entries(
                task,
                (offer.priority, offer.order),
                entry,
                offer.team_aura.map(|aura| (aura, offer.aura_include_self)),
                &team,
            );
            return;
        }
        self.assign_entry(task, &offer.channel_id, offer.lifecycle, (offer.priority, offer.order), &entry, now);
        self.apply_team_aura(
            task,
            &offer.channel_id,
            offer.team_aura.as_ref().map(|aura| (aura, offer.aura_include_self)),
            offer.lifecycle,
            offer.order + 1,
            (&team, now),
        );
    }

    pub(crate) fn choose_card(&mut self, slot: i32, expected: PlayerTask, pick: Pick) -> bool {
        let Some(choices) = self.personal_grants.choices.get(&slot) else {
            return false;
        };
        if expected != choices.task || !self.personal_live(choices.task) {
            return false;
        }
        let now = s2sdk::GetGameTime();
        let Some(offer) = choices.queue.front() else { return false };
        if offer.deadline.is_none_or(|deadline| now >= deadline) {
            return false;
        }
        let Some(entry) = offer.choose(pick, &mut self.rng).cloned() else {
            return false;
        };
        self.finish_choice(slot, entry, now);
        if self.personal_grants.choices.contains_key(&slot) {
            self.show_choice(slot, now);
        }
        true
    }

    pub(crate) fn pick_choice_command(&mut self, slot: i32, pick: Option<Pick>) -> Result<bool, String> {
        if slot < 0 {
            return Err(self.text(slot, "menu.player_only", &[]));
        }
        let Some(choices) = self.personal_grants.choices.get(&slot) else {
            return Err(self.text(slot, "choice.pick.none", &[]));
        };
        let task = choices.task;
        if !self.personal_live(task) {
            return Err(self.text(slot, "choice.pick.none", &[]));
        }
        let Some(offer) = choices.queue.front().cloned() else {
            return Err(self.text(slot, "choice.pick.none", &[]));
        };
        let Some(pick) = pick else {
            if !offer.passive {
                return Ok(false);
            }
            if choice_hud::has_passive_hud(slot) {
                return Ok(true);
            }
            let current_menu = unsafe { s2sdk::__s2sdk_GetClientMenu }.map_or(0, |get| unsafe { get(slot) });
            if crate::quick_defuse_hud::is_open(slot) || (crate::custom_hud::has_hud_capture(slot) && current_menu == 0) {
                return Err(self.text(slot, "choice.pick.busy", &[]));
            }
            let (view, _) = self.build_choice_view(slot, &offer);
            let Some(layout) = self.choice_layout_resource() else {
                return Err(self.text(slot, "choice.pick.unavailable", &[]));
            };
            if choice_hud::open(&layout, task, &view, false) {
                let remaining = offer
                    .deadline
                    .map_or_else(|| offer.timeout.ceil() as u32, |d| (d - s2sdk::GetGameTime()).ceil().max(1.0) as u32)
                    .max(1);
                choice_hud::update_countdown(slot, remaining);
                return Ok(false);
            }
            return Err(self.text(slot, "choice.pick.unavailable", &[]));
        };
        match pick {
            Pick::Card(index) if index >= offer.cards.len() => {
                return Err(self.text(slot, "choice.pick.invalid", &[("max", &offer.cards.len().to_string())]));
            }
            Pick::Random if !offer.allow_skip_random => {
                return Err(self.text(slot, "choice.pick.skip_disabled", &[]));
            }
            _ => {}
        }
        if !self.choose_card(slot, task, pick) {
            return Err(self.text(slot, "choice.pick.none", &[]));
        }
        Ok(false)
    }
}

pub(crate) fn format_trigger_labels(triggers: &[String], zh: bool) -> String {
    triggers
        .iter()
        .map(|trigger| match trigger.to_ascii_lowercase().as_str() {
            "player_ping" => {
                if zh {
                    "中键".to_owned()
                } else {
                    "MOUSE3".to_owned()
                }
            }
            "autobuy" => "F3".to_owned(),
            "rebuy" => "F4".to_owned(),
            "drop" => "G".to_owned(),
            other => other.to_ascii_uppercase(),
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn plan_v2_channels<'a>(
    mode: &'a v2::Mode,
    config: &v2::Config,
    recipients: &[GrantRecipient],
    leader: Option<GrantRecipient>,
    occupied_world_keys: &std::collections::BTreeSet<v2::MutatorKey>,
    can_apply: impl Fn(GrantRecipient, &ResolvedPoolEntry) -> bool,
    rng: &mut impl rand::Rng,
) -> Vec<(&'a str, PlannedGrant)> {
    let mut plans = Vec::new();
    for channel in &mode.grants {
        plans.extend(
            v2::plan_grant_channel(
                channel,
                config,
                v2::GrantContext {
                    recipients,
                    leader,
                    occupied_world_keys,
                },
                &can_apply,
                rng,
            )
            .into_iter()
            .map(|grant| (channel.id.as_str(), grant)),
        );
    }
    plans
}

fn empty_world_keys() -> &'static std::collections::BTreeSet<v2::MutatorKey> {
    static EMPTY: std::sync::OnceLock<std::collections::BTreeSet<v2::MutatorKey>> = std::sync::OnceLock::new();
    EMPTY.get_or_init(Default::default)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{SeedableRng, rngs::StdRng};

    #[test]
    fn v2_channel_planning_uses_core_selector_and_resolved_pack() {
        let config = v2::Config::parse(
            r#"{
                "schema_version": 2,
                "modes": [{
                    "id": "grant_test",
                    "enabled": true,
                    "name": "Grant Test",
                    "description": "Grant test mode",
                    "grants": [{
                        "id": "skill",
                        "layer": "skill_pick",
                        "select": { "kind": "all_players" },
                        "delivery": { "kind": "auto" },
                        "payload": { "self_pool": [{ "inline": { "modifiers": { "health": { "set": 200 } } } }] }
                    }]
                }]
            }"#,
        )
        .expect("valid v2 grant config");
        let recipients = [
            GrantRecipient {
                player: 2,
                team: RuleTeam::Terrorists,
            },
            GrantRecipient {
                player: 3,
                team: RuleTeam::CounterTerrorists,
            },
        ];
        let mut rng = StdRng::seed_from_u64(5);
        let plans = plan_v2_channels(&config.modes[0], &config, &recipients, None, empty_world_keys(), |_, _| true, &mut rng);

        assert_eq!(plans.len(), recipients.len());
        assert!(plans.iter().all(|(id, grant)| {
            *id == "skill" && matches!(&grant.assignment, GrantAssignment::Auto(entry) if entry.pack.modifier_layers[0].health.is_some())
        }));
    }

    #[test]
    fn v2_planner_routes_each_supported_selector_through_core() {
        let config = v2::Config::parse(
            r#"{
                "schema_version": 2,
                "presets": { "health": { "modifiers": { "health": { "set": 200 } } } },
                "modes": [{
                    "id": "selectors", "enabled": true, "name": "Selectors", "description": "Grant selectors",
                    "world": { "boss_evolution": {} },
                    "grants": [
                        { "id": "all", "select": { "kind": "all_players" }, "payload": { "self_pool": ["health"] } },
                        { "id": "teams", "select": { "kind": "per_team", "count": 1 }, "payload": { "self_pool": ["health"] } },
                        { "id": "random", "select": { "kind": "random_players", "count": 1, "chance": 1.0 }, "payload": { "self_pool": ["health"] } },
                        { "id": "drawn", "select": { "kind": "per_drawn_entry", "count": 1, "chance": 1.0 }, "payload": { "self_pool": ["health"] } },
                        { "id": "leader", "select": { "kind": "periodic_leader" }, "payload": { "self_pool": ["health"] } }
                    ]
                }]
            }"#,
        )
        .expect("valid selector config");
        let recipients = [
            GrantRecipient {
                player: 2,
                team: RuleTeam::Terrorists,
            },
            GrantRecipient {
                player: 3,
                team: RuleTeam::CounterTerrorists,
            },
        ];
        let leader = Some(recipients[1]);
        let mut rng = StdRng::seed_from_u64(17);
        let plans = plan_v2_channels(&config.modes[0], &config, &recipients, leader, empty_world_keys(), |_, _| true, &mut rng);
        let count = |id| plans.iter().filter(|(channel, _)| *channel == id).count();
        assert_eq!(count("all"), 2);
        assert_eq!(count("teams"), 2);
        assert_eq!(count("random"), 1);
        assert_eq!(count("drawn"), 1);
        assert_eq!(count("leader"), 1);
        assert!(plans.iter().all(|(_, grant)| matches!(grant.assignment, GrantAssignment::Auto(_))));
    }

    #[test]
    fn grant_layers_map_to_distinct_runtime_overlay_priorities() {
        assert_eq!(v2::GrantLayer::Boss.overlay_priority(), OverlayPriority::Boss);
        assert_eq!(v2::GrantLayer::TeamAura.overlay_priority(), OverlayPriority::TeamAura);
        assert_eq!(v2::GrantLayer::SoloMutator.overlay_priority(), OverlayPriority::SoloMutator);
        assert_eq!(v2::GrantLayer::SkillPick.overlay_priority(), OverlayPriority::SkillPick);
        assert_eq!(v2::GrantLayer::Role.overlay_priority(), OverlayPriority::Role);
    }
}
