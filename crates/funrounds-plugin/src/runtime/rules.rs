// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Adapter-side lifetime ownership for the v2 core rule tracker.
//!
//! The core owns matching, cooldowns, quotas, and feasible `pick_branch`
//! selection. This layer keys that state to a player life so a reused slot can
//! never inherit another player's rule budget.

use crate::fault::Mechanism;
use funrounds_core::{
    PlayerTask, TeamRelation,
    v2::{EventRule, ResolvedPlayerState, RuleContext, RuleDecision, RuleSource, RuleTracker, RuleTrigger},
};
use rand::{RngExt, seq::SliceRandom};
use std::collections::{BTreeMap, HashMap};

pub(crate) struct RulesAction {
    pub(crate) task: PlayerTask,
    pub(crate) target: Option<PlayerTask>,
    pub(crate) context: RuleContext,
    pub(crate) fired: Option<super::FiredWeapon>,
    pub(crate) damage: Option<RuleDamageReceipt>,
    pub(super) fire: Option<super::shooting::FireReceipt>,
    pub(super) death: Option<DeathReceipt>,
    placement_phase: f32,
    pub(crate) actions: Vec<funrounds_core::v2::RuleAction>,
}

#[derive(Clone, Copy)]
pub(super) struct DeathReceipt {
    pub task: PlayerTask,
    pub player: crate::game::LivePlayer,
    pub team: i32,
    pub origin: plugify::Vec3,
}

impl DeathReceipt {
    pub(super) fn capture(runtime: &super::Runtime, player: crate::game::LivePlayer) -> Option<Self> {
        let task = runtime.combat_task(player)?;
        let team = crate::s2sdk::GetClientTeam(player.slot) as i32;
        let origin = crate::s2sdk::GetEntityAbsOrigin(player.pawn_handle);
        (matches!(team, 2 | 3) && [origin.x, origin.y, origin.z].into_iter().all(f32::is_finite)).then_some(Self { task, player, team, origin })
    }

    pub(super) fn dead_task(self, runtime: &super::Runtime) -> Option<PlayerTask> {
        let round = runtime.controller.generation();
        (runtime.players.validates_damage_source(self.task, round, self.player.pawn_handle as u32)
            && runtime.controllers.get(&self.player.slot) == Some(&self.player.controller_handle)
            && crate::s2sdk::GetClientTeam(self.player.slot) as i32 == self.team)
            .then(|| runtime.players.respawn_task(self.player.slot, round))
            .flatten()
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct RuleReceipts<'a> {
    pub fired: Option<&'a super::FiredWeapon>,
    pub fire: Option<super::shooting::FireReceipt>,
    pub death: Option<DeathReceipt>,
    pub damage: Option<RuleDamageReceipt>,
    pub self_health: Option<i32>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct RuleDamageReceipt {
    pub(crate) health_loss: i32,
}

impl RulesAction {
    fn current_player(&self, actor: crate::game::LivePlayer) -> bool {
        super::recipes::runtime(|runtime| runtime.owned_live_task_player(self.task) == Some(actor)).unwrap_or(false)
    }

    pub(crate) fn current(&self, runtime: &super::Runtime) -> bool {
        if matches!(self.context.event, funrounds_core::v2::RuleEvent::Death) {
            return self
                .death
                .is_some_and(|death| death.task == self.task && death.dead_task(runtime).is_some());
        }
        runtime.owned_live_task_player(self.task).is_some()
    }

    pub(crate) fn target_for_action(&self, action: &funrounds_core::v2::RuleAction) -> Option<PlayerTask> {
        use funrounds_core::v2::{EnemyOrOtherTarget, SelfOrEnemyTarget, StealAmmoTarget};
        use funrounds_core::{SpatialTarget, ViewTurnTarget};
        let actor = Some(self.task);
        match action {
            funrounds_core::v2::RuleAction::SpatialTransfer { target, .. } => match target {
                SpatialTarget::Actor => actor,
                SpatialTarget::Enemy | SpatialTarget::Other => self.target,
            },
            funrounds_core::v2::RuleAction::TargetControl(_)
            | funrounds_core::v2::RuleAction::TemporaryChicken { .. }
            | funrounds_core::v2::RuleAction::TemporaryTeamConversion { .. }
            | funrounds_core::v2::RuleAction::Knockback { .. }
            | funrounds_core::v2::RuleAction::ChainDamage { .. } => self.target,
            funrounds_core::v2::RuleAction::WorldChicken { target, .. } => match target {
                EnemyOrOtherTarget::Enemy | EnemyOrOtherTarget::Other => self.target,
            },
            funrounds_core::v2::RuleAction::ViewTurn { target, .. } => match target {
                ViewTurnTarget::Actor => actor,
                ViewTurnTarget::Enemy | ViewTurnTarget::Both => self.target,
            },
            funrounds_core::v2::RuleAction::ApplyPreset { target, .. } => match target {
                SelfOrEnemyTarget::Actor => actor,
                SelfOrEnemyTarget::Enemy => self.target,
            },
            funrounds_core::v2::RuleAction::StealAmmo { target, .. } => match target {
                StealAmmoTarget::Actor => actor,
                StealAmmoTarget::Enemy => self.target,
            },
            _ => actor,
        }
    }
}

#[derive(Default)]
pub(crate) struct State {
    lives: HashMap<i32, (PlayerTask, RuleTracker<RuleUsageKey>)>,
    pub(super) takeover_revocations: HashMap<i32, (PlayerTask, Vec<super::player_overlay::OverlayKey>)>,
    buffs: HashMap<i32, Vec<TimedBuff>>,
    inspect_edges: HashMap<i32, (PlayerTask, bool)>,
    interval_clocks: HashMap<i32, IntervalClocks>,
    invulnerable: HashMap<i32, Invulnerability>,
    next_buff_order: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum RuleUsageKey {
    Slot(String),
    Source(RuleSource),
}

struct IntervalClocks {
    task: PlayerTask,
    started: BTreeMap<RuleSource, f64>,
}

#[derive(Clone, Copy)]
struct TimedBuff {
    task: PlayerTask,
    order: u64,
    until: f32,
}

#[derive(Clone, Copy)]
struct Invulnerability {
    task: PlayerTask,
    until: f32,
    clear_on_attack: bool,
}

impl State {
    pub(crate) fn forget(&mut self, slot: i32) {
        self.lives.remove(&slot);
        self.forget_life(slot);
    }

    pub(crate) fn forget_life(&mut self, slot: i32) {
        self.buffs.remove(&slot);
        self.takeover_revocations.remove(&slot);
        self.inspect_edges.remove(&slot);
        self.interval_clocks.remove(&slot);
        self.invulnerable.remove(&slot);
    }

    pub(super) fn record_buff(&mut self, task: PlayerTask, order: u64, until: f32) {
        self.buffs.entry(task.player.slot).or_default().push(TimedBuff { task, order, until });
    }

    pub(super) fn has_takeover_revocation(&self, task: PlayerTask) -> bool {
        self.takeover_revocations.get(&task.player.slot).is_some_and(|(owner, _)| *owner == task)
    }

    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn is_clean(&self) -> bool {
        self.lives.is_empty()
            && self.buffs.is_empty()
            && self.takeover_revocations.is_empty()
            && self.inspect_edges.is_empty()
            && self.interval_clocks.is_empty()
            && self.invulnerable.is_empty()
    }

    /// Evaluate the rules composed for this exact life. `lock_health` is only
    /// consulted for lethal events and must perform a synchronous verified write.
    fn evaluate_owned(
        &mut self,
        participants: (PlayerTask, Option<PlayerTask>),
        (sources, rules): (&[RuleSource], &[EventRule]),
        context: &RuleContext,
        can_execute: impl Fn(&funrounds_core::v2::RuleAction) -> bool + Copy,
        mut lock_health: impl FnMut(i32) -> bool,
        rng: &mut impl rand::Rng,
    ) -> Vec<RulesAction> {
        let (task, target) = participants;
        sources
            .iter()
            .copied()
            .zip(rules)
            .filter_map(|rule| {
                self.evaluate_one(task, rule, context, can_execute, &mut lock_health, rng)
                    .map(|decision| RulesAction {
                        task,
                        target,
                        context: *context,
                        fired: None,
                        damage: None,
                        fire: None,
                        death: None,
                        placement_phase: 0.0,
                        actions: decision.actions.to_vec(),
                    })
            })
            .collect()
    }

    fn evaluate_one<'a>(
        &mut self,
        task: PlayerTask,
        (source, rule): (RuleSource, &'a EventRule),
        context: &RuleContext,
        can_execute: impl Fn(&funrounds_core::v2::RuleAction) -> bool,
        lock_health: impl FnOnce(i32) -> bool,
        rng: &mut impl rand::Rng,
    ) -> Option<RuleDecision<'a>> {
        let entry = self.lives.entry(task.player.slot).or_insert_with(|| (task, RuleTracker::default()));
        if entry.0 != task {
            if entry.0.round == task.round && entry.0.player.same_connection(task.player) {
                entry.1.start_life();
                entry.0 = task;
            } else {
                *entry = (task, RuleTracker::default());
            }
        }
        let key = rule
            .slot
            .as_ref()
            .filter(|slot| !slot.is_empty())
            .cloned()
            .map_or(RuleUsageKey::Source(source), RuleUsageKey::Slot);
        if matches!(context.event, funrounds_core::v2::RuleEvent::Lethal { .. }) {
            entry.1.evaluate_lethal(key, rule, context, can_execute, lock_health, rng)
        } else {
            entry.1.evaluate(key, rule, context, can_execute, rng)
        }
    }

    pub(super) fn reconcile_interval_sources(
        &mut self,
        task: PlayerTask,
        previous: (&[RuleSource], &[EventRule]),
        next: (&[RuleSource], &[EventRule]),
    ) {
        if let Some(clocks) = self.interval_clocks.get_mut(&task.player.slot).filter(|clock| clock.task == task) {
            clocks.started.retain(|source, _| {
                let index_in = |sources: &[RuleSource]| sources.iter().position(|candidate| candidate == source);
                index_in(previous.0)
                    .zip(index_in(next.0))
                    .is_some_and(|(old, new)| previous.1[old] == next.1[new])
            });
        }
    }

    fn due_intervals(
        &mut self,
        task: PlayerTask,
        sources: &[RuleSource],
        rules: Vec<EventRule>,
        now: f64,
    ) -> Vec<(RuleSource, EventRule, TeamRelation, f32)> {
        let slot = task.player.slot;
        let mut previous = self
            .interval_clocks
            .remove(&slot)
            .filter(|clocks| clocks.task == task)
            .map_or_else(BTreeMap::new, |clocks| clocks.started);
        let mut clocks = BTreeMap::new();
        let mut due = Vec::new();
        for (&source, rule) in sources.iter().zip(rules) {
            let RuleTrigger::OnInterval {
                interval_seconds,
                team_relation,
            } = rule.when
            else {
                continue;
            };
            let mut started = previous.remove(&source).unwrap_or(now);
            let elapsed = now - started;
            if elapsed < 0.0 || elapsed >= f64::from(interval_seconds) {
                started = now;
            }
            if (f64::from(interval_seconds)..=f64::from(f32::MAX)).contains(&elapsed) {
                due.push((source, rule, team_relation, elapsed as f32));
            }
            clocks.insert(source, started);
        }
        if !clocks.is_empty() {
            self.interval_clocks.insert(slot, IntervalClocks { task, started: clocks });
        }
        due
    }
}

struct Admission<'a> {
    config: Option<&'a funrounds_core::v2::Config>,
    effects: &'a HashMap<i32, crate::effects::Effect>,
    rewind: &'a super::rewind::State,
    birth_layers: &'a HashMap<i32, (PlayerTask, super::player_overlay::LifeLayers, ResolvedPlayerState)>,
    leases: RuleLeases,
    chickens: &'a super::leave_chicken::State,
    properties: &'a super::public_properties::State,
    movement: TransferMovement<'a>,
    players: &'a funrounds_core::PlayerTracker,
    controllers: &'a HashMap<i32, i32>,
    placement_phase: f32,
    context: &'a RuleContext,
    actor: super::recipes::Participant,
    target: Option<PlayerTask>,
    receipts: RuleReceipts<'a>,
    now: f32,
}

struct TransferMovement<'a> {
    effects: &'a HashMap<i32, crate::effects::Effect>,
    chrono: &'a super::chrono::State,
    suicides: &'a crate::suicide::Suicides,
}

#[derive(Clone, Copy)]
enum RelocationMovement {
    Interruptible,
    Strict,
}

impl TransferMovement<'_> {
    fn allows(&self, task: PlayerTask, player: crate::game::LivePlayer, movement: RelocationMovement) -> bool {
        self.effects.get(&player.slot).is_some_and(|effect| {
            effect.identity == task.player
                && effect.round == task.round
                && !effect.has_pending_loadout()
                && !effect.blocks_move_input
                && effect.state.modifiers.speed != 0.0
                && !effect.ice_frozen()
                && match movement {
                    RelocationMovement::Interruptible => matches!(
                        effect.recipe_resource_owner(super::leases::Resource::Movement),
                        None | Some(Mechanism::Grapple | Mechanism::WallHang)
                    ),
                    RelocationMovement::Strict => {
                        effect.temporary_movement_owner().is_none() && effect.recipe_resource_free(super::leases::Resource::Movement)
                    }
                }
                && !self.chrono.stasis.owns_speed(player)
                && !self.chrono.stasis.targets(task, player)
                && !self.chrono.owns_freeze(task, player)
                && !self.suicides.active(player)
                && effect.can_hold_movement()
        })
    }
}

#[derive(Default)]
struct RuleLeases {
    conversion: bool,
    knife_strike: bool,
    actor_overlay_blocked: bool,
    target_overlay_blocked: bool,
}

fn rule_preset_pack<'a>(
    config: Option<&'a funrounds_core::v2::Config>,
    birth_layers: &HashMap<i32, (PlayerTask, super::player_overlay::LifeLayers, ResolvedPlayerState)>,
    task: PlayerTask,
    preset: &str,
) -> Option<&'a funrounds_core::v2::CapabilityPack> {
    let (owner, _, _) = birth_layers.get(&task.player.slot)?;
    if *owner != task {
        return None;
    }
    config?.presets.get(preset).map(|preset| &preset.pack)
}

fn can_execute_hold(effect: &crate::effects::Effect, hold: &funrounds_core::Hold, fire_owner: Mechanism) -> bool {
    (!hold.fire || effect.can_hold_fire(fire_owner)) && (!hold.movement || effect.can_grant_movement_hold())
}

impl Admission<'_> {
    fn allows(&self, action: &funrounds_core::v2::RuleAction) -> bool {
        use crate::game::LivePlayer;
        use funrounds_core::v2::{RuleAction, RuleEvent, SelfOrEnemyTarget, StealAmmoTarget, TargetControlEffect};
        if self.context.event == RuleEvent::Death {
            return matches!(action, RuleAction::Revive { .. }) && self.receipts.death.is_some_and(|death| death.task == self.actor.task);
        }
        let target = || {
            self.target
                .and_then(|task| LivePlayer::resolve(task.player.slot))
                .filter(|player| self.target.is_some_and(|task| player.pawn_handle as u32 == task.player.pawn_handle))
        };
        let effect = |task: PlayerTask| {
            self.effects
                .get(&task.player.slot)
                .filter(|effect| effect.identity == task.player && effect.round == task.round && !effect.has_pending_loadout())
        };
        let target_effect = || self.target.and_then(effect);
        let actor = self.actor.player;
        let actor_task = self.actor.task;
        let actor_alive = || LivePlayer::resolve(actor.slot) == Some(actor);
        let can_relocate = |player, movement| {
            let task = if player == actor { Some(actor_task) } else { self.target };
            task.is_some_and(|task| {
                super::Runtime::resolve_owned_live_player(task.player, self.players, self.controllers) == Some(player)
                    && self.movement.allows(task, player, movement)
            })
        };
        let state = || {
            self.birth_layers
                .get(&actor.slot)
                .filter(|(owner, _, _)| *owner == actor_task)
                .map(|(_, _, state)| state)
        };
        match action {
            RuleAction::TemporalRewind { seconds_ago, .. } => {
                can_relocate(actor, RelocationMovement::Interruptible)
                    && rewind_destination(self.rewind, self.actor, self.now, *seconds_ago).is_some()
            }
            RuleAction::TemporaryChicken { .. } => target_effect().is_some_and(|effect| effect.can_become_timed_chicken(false)),
            RuleAction::TargetControl(TargetControlEffect::Hold(hold)) => {
                target_effect().is_some_and(|effect| can_execute_hold(effect, hold, Mechanism::TargetAttackHold))
            }
            RuleAction::TemporaryTeamConversion { .. } => self.leases.conversion,
            RuleAction::TargetControl(TargetControlEffect::ArmKnifeStrike { .. }) => self.leases.knife_strike,
            RuleAction::DisarmOrSwitchWeapon { switch_weight, drop_weight } => {
                actor_alive()
                    && self
                        .receipts
                        .fired
                        .is_some_and(|fired| super::composed::weapon_action_choices(actor, fired, *switch_weight, *drop_weight).is_some())
            }
            RuleAction::SpatialTransfer { .. } => {
                spatial_plan(action, actor, target(), self.receipts.fire, self.placement_phase, can_relocate).is_some()
            }
            RuleAction::WorldChicken { settings, .. } => {
                actor_alive()
                    && if self.context.event == funrounds_core::v2::RuleEvent::Kill {
                        self.receipts.death.filter(|death| Some(death.task) == self.target).is_some_and(|death| {
                            self.chickens
                                .placement(actor_task, actor, Some(death.origin), *settings, self.placement_phase)
                                .is_some()
                        })
                    } else {
                        target().is_some_and(|anchor| {
                            self.chickens
                                .placement(actor_task, anchor, None, *settings, self.placement_phase)
                                .is_some()
                        })
                    }
            }
            RuleAction::StealAmmo { target: recipient, .. } => {
                let player = match recipient {
                    StealAmmoTarget::Actor => Some(self.actor.player),
                    StealAmmoTarget::Enemy => target(),
                };
                player.and_then(active_clip).is_some()
            }
            RuleAction::Knockback { impulse } => {
                target().is_some_and(|target| *impulse == 0.0 || knockback_velocity(actor, target, *impulse).is_some())
            }
            RuleAction::ApplyPreset { target, preset, .. } => {
                let (recipient, blocked) = match target {
                    SelfOrEnemyTarget::Actor => (Some(self.actor.task), self.leases.actor_overlay_blocked),
                    SelfOrEnemyTarget::Enemy => (self.target, self.leases.target_overlay_blocked),
                };
                !blocked && recipient.is_some_and(|task| rule_preset_pack(self.config, self.birth_layers, task, preset).is_some())
            }
            RuleAction::Revive { .. } => false,
            RuleAction::ChainDamage { fraction, radius } => {
                let Some(hit) = self.target else { return false };
                let origin = self
                    .receipts
                    .death
                    .filter(|death| death.task == hit)
                    .map(|death| death.origin)
                    .or_else(|| target().map(|player| crate::s2sdk::GetEntityAbsOrigin(player.pawn_handle)));
                chain_amount(self.receipts.damage, *fraction).is_some()
                    && origin.is_some_and(|origin| {
                        chain_targets(actor, hit, origin, *radius).any(|candidate| {
                            self.players
                                .identity(candidate.slot)
                                .is_some_and(|identity| super::Runtime::player_owns_life(candidate, identity, self.controllers))
                        })
                    })
            }
            RuleAction::BodyScale(_) => {
                actor_alive()
                    && effect(actor_task).is_some_and(crate::effects::Effect::mine_scale_settled)
                    && self.properties.rule_body_scale_baseline(actor.pawn_handle).is_some()
            }
            RuleAction::ViewTurn { target: recipient, .. } => match recipient {
                funrounds_core::ViewTurnTarget::Actor => actor_alive(),
                funrounds_core::ViewTurnTarget::Enemy => target().is_some(),
                funrounds_core::ViewTurnTarget::Both => actor_alive() && target().is_some(),
            },
            RuleAction::VisualInvisibility { .. } => actor_alive() && effect(actor_task).is_some(),
            RuleAction::Invulnerable {
                duration_seconds,
                real_client_only,
                ..
            } => actor_alive() && (self.now + *duration_seconds).is_finite() && (!real_client_only || self.context.real_client),
            RuleAction::GrantLoadout { mode, weapons } => {
                actor_alive()
                    && rule_weapons_plan(*mode, weapons.as_ref(), state()).is_some()
                    && (*mode != funrounds_core::v2::GrantLoadoutMode::UpgradeOne
                        || effect(actor_task).is_some_and(|effect| {
                            super::rule_upgrade_target(
                                effect,
                                actor,
                                self.receipts.fired,
                                self.context.event == funrounds_core::v2::RuleEvent::Kill,
                            )
                            .is_some()
                        }))
            }
            RuleAction::Heal { .. } => {
                let health = if matches!(self.context.event, funrounds_core::v2::RuleEvent::Lethal { .. }) {
                    1
                } else {
                    self.context.self_health
                };
                actor_alive() && state().is_some_and(|state| heal_target(action, actor, state, health, self.receipts.damage).is_some())
            }
        }
    }
}

impl super::Runtime {
    fn transfer_movement(&self) -> TransferMovement<'_> {
        TransferMovement {
            effects: &self.effects,
            chrono: &self.chrono,
            suicides: &self.suicides,
        }
    }

    fn interrupt_relocation(&mut self, task: PlayerTask, actor: crate::game::LivePlayer) -> Result<(), crate::fault::Fault> {
        self.interrupt_movement_for_impulse(actor)?;
        if self.owned_live_task_player(task) != Some(actor) || !self.transfer_movement().allows(task, actor, RelocationMovement::Strict) {
            return Err(crate::fault::Fault::cancelled("relocation movement no longer available"));
        }
        Ok(())
    }

    fn rule_placement_phase(&mut self, rules: &[EventRule]) -> f32 {
        use funrounds_core::{SpatialRoute, v2::RuleAction};
        if rules.iter().flat_map(EventRule::iter_actions).any(|action| {
            matches!(
                action,
                RuleAction::WorldChicken { .. }
                    | RuleAction::SpatialTransfer {
                        route: SpatialRoute::NearOrigin | SpatialRoute::NearPlayer,
                        ..
                    }
            )
        }) {
            self.rng.random_range(0.0..std::f32::consts::TAU)
        } else {
            0.0
        }
    }

    fn rule_leases(&self, actor: crate::game::LivePlayer, target: Option<crate::game::LivePlayer>, rules: &[EventRule], now: f32) -> RuleLeases {
        use funrounds_core::v2::{RuleAction, TargetControlEffect};
        let overlay_blocked = |player| self.combat_task(player).is_some_and(|task| self.rules.has_takeover_revocation(task));
        let mut leases = RuleLeases {
            actor_overlay_blocked: overlay_blocked(actor),
            target_overlay_blocked: target.is_some_and(overlay_blocked),
            ..RuleLeases::default()
        };
        let Some(target) = target else { return leases };
        for action in rules.iter().flat_map(EventRule::iter_actions) {
            match action {
                RuleAction::TemporaryTeamConversion { duration_seconds } if !leases.conversion => {
                    leases.conversion = self.rule_conversion_candidate(actor, target, *duration_seconds);
                }
                RuleAction::TargetControl(TargetControlEffect::ArmKnifeStrike { .. }) if !leases.knife_strike => {
                    leases.knife_strike = self.knife_strike_participants(actor, target, now).is_some();
                }
                _ => {}
            }
        }
        leases
    }

    pub(super) fn rule_life_state(&self, task: PlayerTask) -> Option<&ResolvedPlayerState> {
        let (owner, _, state) = self.birth_layers.get(&task.player.slot)?;
        (*owner == task && self.equipment_lifecycle.birth_committed(task)).then_some(state)
    }

    pub(super) fn queue_rule_event(
        &mut self,
        actor: crate::game::LivePlayer,
        target: Option<crate::game::LivePlayer>,
        event: funrounds_core::v2::RuleEvent,
        receipts: RuleReceipts<'_>,
    ) -> bool {
        use crate::{game::LivePlayer, s2sdk};
        use funrounds_core::v2::{RuleEvent, RuleTarget, RuleTeam};
        let phase = self.controller.phase();
        if !self.classic_round() || !(super::active_combat_phase(phase) || phase == funrounds_core::Phase::Preparing && event == RuleEvent::Spawn) {
            return false;
        }
        let fire_weapon = receipts
            .fire
            .filter(|fire| fire.actor.player == actor && s2sdk::IsValidEntHandle(fire.weapon))
            .map(|fire| super::FiredWeapon {
                handle: fire.weapon,
                classname: s2sdk::GetEntityClassname(fire.weapon).to_string(),
                item_definition: fire.item_definition,
            });
        let receipts = RuleReceipts {
            fired: receipts.fired.or(fire_weapon.as_ref()),
            ..receipts
        };
        let Some(task) = self.combat_task(actor) else { return false };
        let Some(state) = self.rule_life_state(task).cloned().filter(|state| !state.rules.is_empty()) else {
            return false;
        };
        if matches!(event, RuleEvent::Death) && receipts.death.is_none_or(|receipt| receipt.task != task) {
            return false;
        }
        let team = match s2sdk::GetClientTeam(actor.slot) {
            s2sdk::CSTeam::T => RuleTeam::Terrorists,
            s2sdk::CSTeam::CT => RuleTeam::CounterTerrorists,
            _ => return false,
        };
        let target_task = target.and_then(|player| {
            self.combat_task(player)
                .or_else(|| receipts.death.filter(|death| death.player == player).map(|death| death.task))
        });
        let target_context = target.zip(target_task).map(|(player, _)| RuleTarget {
            alive: receipts.death.is_none_or(|death| death.player != player) && LivePlayer::resolve(player.slot) == Some(player),
            enemy: super::knife_strike::enemies(actor, player),
        });
        let now = s2sdk::GetGameTime();
        let context = RuleContext {
            event,
            now: f64::from(now),
            self_health: receipts.self_health.unwrap_or_else(|| s2sdk::GetClientHealth(actor.slot)),
            self_team: team,
            real_client: !s2sdk::IsFakeClient(actor.slot),
            target: target_context,
            bullet_impact: receipts.fire.is_some_and(|fire| fire.impact.is_some()),
        };
        let placement_phase = self.rule_placement_phase(&state.rules);
        let admission = Admission {
            chickens: &self.leave_chicken,
            properties: &self.public_properties,
            movement: TransferMovement {
                effects: &self.effects,
                chrono: &self.chrono,
                suicides: &self.suicides,
            },
            players: &self.players,
            controllers: &self.controllers,
            placement_phase,
            context: &context,
            config: self.controller.config(),
            effects: &self.effects,
            rewind: &self.rewind,
            birth_layers: &self.birth_layers,
            leases: self.rule_leases(actor, target, &state.rules, now),
            actor: super::recipes::Participant { task, player: actor },
            target: target_task,
            receipts,
            now,
        };
        let mut actions = self.rules.evaluate_owned(
            (task, target_task),
            (&self.birth_layers[&actor.slot].1.rule_sources, &state.rules),
            &context,
            |action| admission.allows(action),
            |health| {
                s2sdk::SetClientHealth(actor.slot, health);
                s2sdk::GetClientHealth(actor.slot) == health
            },
            &mut self.rng,
        );
        for work in &mut actions {
            work.damage = receipts.damage;
            work.death = receipts.death;
            work.fire = receipts.fire;
            work.fired = receipts.fired.cloned();
            work.placement_phase = placement_phase;
        }
        let triggered = !actions.is_empty();
        self.engine_actions.extend(actions.into_iter().map(super::EngineAction::Rules));
        triggered
    }

    pub(crate) fn apply_rule_preset(
        &mut self,
        task: PlayerTask,
        preset_id: &str,
        duration_seconds: f32,
        now: f32,
    ) -> Result<(), crate::fault::Fault> {
        let until = now + duration_seconds;
        if !until.is_finite() {
            return Err(crate::fault::Fault::cancelled("rule preset expiry is not finite"));
        }
        let Some(pack) = rule_preset_pack(self.controller.config(), &self.birth_layers, task, preset_id).cloned() else {
            return Err(crate::fault::Fault::cancelled("rule preset or recipient is unavailable"));
        };
        let order = self.rules.next_buff_order;
        self.rules.next_buff_order = order
            .checked_add(1)
            .ok_or_else(|| crate::fault::Fault::cancelled("rule preset order exhausted"))?;
        self.set_player_pack(task, funrounds_core::v2::OverlayPriority::TimedBuff, order, Some(pack), now)?;
        self.rules.record_buff(task, order, until);
        Ok(())
    }

    pub(crate) fn apply_rule_invulnerability(
        &mut self,
        task: PlayerTask,
        duration_seconds: f32,
        clear_on_attack: bool,
        real_client_only: bool,
        now: f32,
    ) -> Result<(), crate::fault::Fault> {
        let until = now + duration_seconds;
        if !until.is_finite() {
            return Err(crate::fault::Fault::cancelled("invulnerability expiry is not finite"));
        }
        if self.players.identity(task.player.slot) != Some(task.player) || self.controller.generation() != task.round {
            return Err(crate::fault::Fault::cancelled("invulnerability participant changed"));
        }
        if real_client_only && crate::s2sdk::IsFakeClient(task.player.slot) {
            return Ok(());
        }
        self.rules.invulnerable.insert(
            task.player.slot,
            Invulnerability {
                task,
                until,
                clear_on_attack,
            },
        );
        Ok(())
    }

    pub(crate) fn rule_invulnerable(&self, player: crate::game::LivePlayer, now: f32) -> bool {
        self.rules.invulnerable.get(&player.slot).is_some_and(|entry| {
            entry.task.round == self.controller.generation()
                && self.players.identity(player.slot) == Some(entry.task.player)
                && entry.task.player.pawn_handle == player.pawn_handle as u32
                && now < entry.until
        })
    }

    pub(crate) fn clear_rule_invulnerability_on_attack(&mut self, task: PlayerTask) {
        if self
            .rules
            .invulnerable
            .get(&task.player.slot)
            .is_some_and(|entry| entry.task == task && entry.clear_on_attack)
        {
            self.rules.invulnerable.remove(&task.player.slot);
        }
    }

    pub(crate) fn expire_rule_buffs(&mut self, now: f32) {
        let generation = self.controller.generation();
        let players = &self.players;
        let expired = self
            .rules
            .buffs
            .iter_mut()
            .flat_map(|(slot, buffs)| {
                let identity = players.identity(*slot);
                let mut expired = Vec::new();
                buffs.retain(|buff| {
                    if now >= buff.until || buff.task.round != generation || identity != Some(buff.task.player) {
                        expired.push(*buff);
                        false
                    } else {
                        true
                    }
                });
                expired
            })
            .collect::<Vec<_>>();
        self.rules.buffs.retain(|_, buffs| !buffs.is_empty());
        self.rules
            .invulnerable
            .retain(|slot, entry| now < entry.until && entry.task.round == generation && self.players.identity(*slot) == Some(entry.task.player));
        for buff in expired {
            match self.remove_player_packs(buff.task, &[(funrounds_core::v2::OverlayPriority::TimedBuff, buff.order)], now) {
                Ok(true) => continue,
                Ok(false) => {}
                Err(fault) => self.record_fault(fault),
            }
            self.rules.buffs.entry(buff.task.player.slot).or_default().push(buff);
        }
    }

    /// Poll edge-triggered inspect input and per-rule intervals on the game thread.
    pub(crate) fn update_rule_observers(&mut self, now: f32) {
        use funrounds_core::InspectWeapon;
        use funrounds_core::v2::{RuleEvent, RuleTarget, RuleTeam};

        if !now.is_finite() || !self.classic_enabled() || !super::active_combat_phase(self.controller.phase()) {
            return;
        }
        let mut live = (0..crate::s2sdk::GetMaxClients())
            .filter_map(crate::game::LivePlayer::resolve)
            .filter_map(|player| self.combat_task(player).map(|task| (player, task)))
            .filter(|(player, _)| matches!(crate::s2sdk::GetClientTeam(player.slot) as i32, 2 | 3))
            .collect::<Vec<_>>();
        live.sort_by_key(|(player, _)| player.slot);

        for &(actor, task) in &live {
            let Some(state) = self.rule_life_state(task).cloned() else { continue };
            let team = match crate::s2sdk::GetClientTeam(actor.slot) {
                crate::s2sdk::CSTeam::T => RuleTeam::Terrorists,
                crate::s2sdk::CSTeam::CT => RuleTeam::CounterTerrorists,
                _ => continue,
            };

            let raw = if self.controller.capabilities().recipe_inspect {
                crate::imomoe_native_base::GetLookAtWeaponButtonState(actor.pawn_handle)
            } else {
                0
            };
            let inspect_edge = self.rules.inspect_edges.entry(actor.slot).or_insert((task, false));
            if inspect_edge.0 != task {
                *inspect_edge = (task, false);
            }
            let pressed = matches!(raw, 0 | 1) && raw == 1 && !inspect_edge.1;
            if matches!(raw, 0 | 1) {
                inspect_edge.1 = raw == 1;
            }
            if pressed {
                let active_weapon = crate::s2sdk::GetClientActiveWeapon(actor.slot);
                if crate::s2sdk::IsValidEntHandle(active_weapon) && crate::s2sdk::GetEntityOwner(active_weapon) == actor.pawn_handle {
                    let classname = crate::s2sdk::GetEntityClassname(active_weapon).to_string();
                    let weapon = if crate::effects::equipment::is_knife_classname(&classname) {
                        InspectWeapon::Knife
                    } else {
                        InspectWeapon::AnyWeapon
                    };
                    let looked_at = self
                        .controller
                        .capabilities()
                        .recipe_inspect_target
                        .then(|| super::spatial_transfer::inspected_player(actor))
                        .flatten()
                        .and_then(crate::game::LivePlayer::resolve_pawn_owner);
                    let target = looked_at.and_then(|player| self.combat_task(player).map(|_| player));
                    let context = RuleContext {
                        event: RuleEvent::Inspect { weapon },
                        now: f64::from(now),
                        self_health: crate::s2sdk::GetClientHealth(actor.slot),
                        self_team: team,
                        real_client: !crate::s2sdk::IsFakeClient(actor.slot),
                        target: target.map(|player| RuleTarget {
                            alive: crate::game::LivePlayer::resolve(player.slot) == Some(player),
                            enemy: super::knife_strike::enemies(actor, player),
                        }),
                        bullet_impact: false,
                    };
                    let target_task = target.and_then(|player| self.combat_task(player));
                    let placement_phase = self.rule_placement_phase(&state.rules);
                    let admission = Admission {
                        chickens: &self.leave_chicken,
                        properties: &self.public_properties,
                        movement: TransferMovement {
                            effects: &self.effects,
                            chrono: &self.chrono,
                            suicides: &self.suicides,
                        },
                        players: &self.players,
                        controllers: &self.controllers,
                        placement_phase,
                        context: &context,
                        config: self.controller.config(),
                        effects: &self.effects,
                        rewind: &self.rewind,
                        birth_layers: &self.birth_layers,
                        leases: self.rule_leases(actor, target, &state.rules, now),
                        actor: super::recipes::Participant { task, player: actor },
                        target: target_task,
                        receipts: RuleReceipts::default(),
                        now,
                    };
                    let mut actions = self.rules.evaluate_owned(
                        (task, target_task),
                        (&self.birth_layers[&actor.slot].1.rule_sources, &state.rules),
                        &context,
                        |action| admission.allows(action),
                        |_| false,
                        &mut self.rng,
                    );
                    for work in &mut actions {
                        work.placement_phase = placement_phase;
                    }
                    self.engine_actions.extend(actions.into_iter().map(super::EngineAction::Rules));
                }
            }

            let sources = &self.birth_layers[&actor.slot].1.rule_sources;
            for (source, rule, team_relation, elapsed_seconds) in self.rules.due_intervals(task, sources, state.rules, f64::from(now)) {
                let mut targets = live
                    .iter()
                    .copied()
                    .filter(|(candidate, target_task)| {
                        *target_task != task
                            && self.players.identity(candidate.slot) == Some(target_task.player)
                            && match team_relation {
                                TeamRelation::Any => true,
                                TeamRelation::Ally => !super::knife_strike::enemies(actor, *candidate),
                                TeamRelation::Enemy => super::knife_strike::enemies(actor, *candidate),
                            }
                    })
                    .collect::<Vec<_>>();
                targets.shuffle(&mut self.rng);
                let target = targets.first().copied();
                let context = RuleContext {
                    event: RuleEvent::Interval { elapsed_seconds },
                    now: f64::from(now),
                    self_health: crate::s2sdk::GetClientHealth(actor.slot),
                    self_team: team,
                    real_client: !crate::s2sdk::IsFakeClient(actor.slot),
                    target: target.map(|(player, _)| RuleTarget {
                        alive: crate::game::LivePlayer::resolve(player.slot) == Some(player),
                        enemy: super::knife_strike::enemies(actor, player),
                    }),
                    bullet_impact: false,
                };
                let target_task = target.map(|(_, target_task)| target_task);
                let placement_phase = self.rule_placement_phase(std::slice::from_ref(&rule));
                let admission = Admission {
                    chickens: &self.leave_chicken,
                    properties: &self.public_properties,
                    movement: TransferMovement {
                        effects: &self.effects,
                        chrono: &self.chrono,
                        suicides: &self.suicides,
                    },
                    players: &self.players,
                    controllers: &self.controllers,
                    placement_phase,
                    context: &context,
                    config: self.controller.config(),
                    effects: &self.effects,
                    rewind: &self.rewind,
                    birth_layers: &self.birth_layers,
                    leases: self.rule_leases(actor, target.map(|(player, _)| player), std::slice::from_ref(&rule), now),
                    actor: super::recipes::Participant { task, player: actor },
                    target: target_task,
                    receipts: RuleReceipts::default(),
                    now,
                };
                if let Some(decision) = self.rules.evaluate_one(
                    task,
                    (source, &rule),
                    &context,
                    |action| admission.allows(action),
                    |_| false,
                    &mut self.rng,
                ) {
                    self.engine_actions.push(super::EngineAction::Rules(RulesAction {
                        task,
                        target: target_task,
                        context,
                        fired: None,
                        fire: None,
                        damage: None,
                        death: None,
                        placement_phase,
                        actions: decision.actions.to_vec(),
                    }));
                }
            }
        }
        self.rules
            .inspect_edges
            .retain(|slot, (task, _)| self.players.identity(*slot) == Some(task.player));
    }
}

fn rule_runtime<T>(apply: impl FnOnce(&mut super::Runtime) -> Result<T, crate::fault::Fault>) -> Result<T, crate::fault::Fault> {
    super::recipes::runtime(apply).unwrap_or_else(|| Err(crate::fault::Fault::cancelled("rule runtime unavailable")))
}

fn with_rule_effect<T>(
    task: PlayerTask,
    apply: impl FnOnce(&mut crate::effects::Effect) -> Result<T, crate::fault::Fault>,
) -> Result<T, crate::fault::Fault> {
    rule_runtime(|runtime| {
        if runtime.owned_live_task_player(task).is_none() {
            return Err(crate::fault::Fault::cancelled("rule effect participant changed"));
        }
        let Some(effect) = runtime
            .effects
            .get_mut(&task.player.slot)
            .filter(|effect| effect.identity == task.player && effect.round == task.round && !effect.has_pending_loadout())
        else {
            return Err(crate::fault::Fault::cancelled("rule effect is not ready"));
        };
        apply(effect)
    })
}

fn rewind_destination(
    rewind: &super::rewind::State,
    participant: super::recipes::Participant,
    now: f32,
    seconds_ago: f64,
) -> Option<funrounds_core::TemporalFrame> {
    let frame = rewind.frame(participant, now, seconds_ago)?;
    super::spatial_transfer::historical_destination_clear(participant.player, plugify::Vec3::from(frame.origin))
        .unwrap_or(false)
        .then_some(frame)
}

fn execute_temporal_rewind(
    work: &RulesAction,
    actor: Option<crate::game::LivePlayer>,
    seconds_ago: f64,
    leave_chicken: bool,
    now: f32,
) -> Result<(), crate::fault::Fault> {
    let actor = actor.ok_or_else(|| crate::fault::Fault::cancelled("rewind actor changed"))?;
    let participant = crate::runtime::recipes::Participant {
        player: actor,
        task: work.task,
    };
    let frame = rule_runtime(|runtime| {
        if runtime.owned_live_task_player(work.task) != Some(actor)
            || !runtime.transfer_movement().allows(work.task, actor, RelocationMovement::Interruptible)
        {
            return Err(crate::fault::Fault::cancelled("rewind movement unavailable"));
        }
        let frame = rewind_destination(&runtime.rewind, participant, now, seconds_ago)
            .ok_or_else(|| crate::fault::Fault::cancelled("rewind history is unavailable"))?;
        runtime.interrupt_relocation(work.task, actor)?;
        Ok(frame)
    })?;
    let destination = plugify::Vec3::from(frame.origin);
    let velocity = plugify::Vec3::from(frame.velocity);
    let unchanged = plugify::Vec3::from([f32::NAN; 3]);
    let before_origin = crate::s2sdk::GetEntityAbsOrigin(actor.pawn_handle);
    crate::s2sdk::TeleportEntity(actor.pawn_handle, &destination, &unchanged, &velocity);
    if !work.current_player(actor) {
        return Err(crate::fault::Fault::cancelled("rewind actor changed during teleport"));
    }
    if let Some(health) = frame.heal_target(crate::s2sdk::GetClientHealth(actor.slot)) {
        crate::s2sdk::SetClientHealth(actor.slot, health);
    }
    if leave_chicken {
        super::leave_chicken::spawn(work.task, actor, before_origin);
    }
    Ok(())
}

enum SpatialPlan {
    Move(plugify::Vec3),
    Swap {
        target: crate::game::LivePlayer,
        actor_at: plugify::Vec3,
        target_at: plugify::Vec3,
    },
}

fn spatial_plan(
    action: &funrounds_core::v2::RuleAction,
    actor: crate::game::LivePlayer,
    target: Option<crate::game::LivePlayer>,
    fire: Option<super::shooting::FireReceipt>,
    phase: f32,
    can_move: impl Fn(crate::game::LivePlayer, RelocationMovement) -> bool,
) -> Option<SpatialPlan> {
    use super::spatial_transfer as spatial;
    use funrounds_core::{SpatialRoute, SpatialTarget, v2::RuleAction};
    let RuleAction::SpatialTransfer {
        target: kind,
        route,
        bullet_impact,
        near_origin,
        near_player,
    } = action
    else {
        return None;
    };
    let anchor = match kind {
        SpatialTarget::Actor => Some(actor),
        SpatialTarget::Enemy | SpatialTarget::Other => target,
    };
    let movement = if *route == SpatialRoute::Swap {
        RelocationMovement::Strict
    } else {
        RelocationMovement::Interruptible
    };
    if !can_move(actor, movement) || (*route != SpatialRoute::BehindTarget && spatial::defusing(actor)) {
        return None;
    }
    let at = match route {
        SpatialRoute::BehindTarget => spatial::behind_player(actor, anchor?)?,
        SpatialRoute::BulletImpact => {
            let fire = fire?;
            spatial::bullet_landing(actor, fire.actor.player, fire.origin, fire.eye, fire.impact?, (*bullet_impact)?).ok()?
        }
        SpatialRoute::NearOrigin => spatial::ring_landing(actor, actor, crate::s2sdk::GetEntityAbsOrigin(actor.pawn_handle), (*near_origin)?, phase)?,
        SpatialRoute::NearPlayer => {
            let anchor = anchor?;
            spatial::ring_landing(
                actor,
                anchor,
                crate::s2sdk::GetEntityAbsOrigin(anchor.pawn_handle),
                (*near_player)?,
                phase,
            )?
        }
        SpatialRoute::Swap => {
            let target = anchor.filter(|&player| can_move(player, movement) && !spatial::defusing(player))?;
            let (actor_at, target_at) = spatial::swap_landing(actor, target)?;
            return Some(SpatialPlan::Swap { target, actor_at, target_at });
        }
    };
    Some(SpatialPlan::Move(at))
}

fn execute_spatial_transfer(
    work: &RulesAction,
    action: &funrounds_core::v2::RuleAction,
    actor: Option<crate::game::LivePlayer>,
    target: Option<crate::game::LivePlayer>,
) -> Result<(), crate::fault::Fault> {
    let actor = actor.ok_or_else(|| crate::fault::Fault::cancelled("transfer actor changed"))?;
    let plan = rule_runtime(|runtime| {
        let unavailable = || crate::fault::Fault::cancelled("transfer participant, movement lease or destination unavailable");
        let target_task = work.target_for_action(action).ok_or_else(unavailable)?;
        let target = target
            .filter(|&player| runtime.owned_live_task_player(target_task) == Some(player))
            .ok_or_else(unavailable)?;
        if runtime.owned_live_task_player(work.task) != Some(actor) {
            return Err(unavailable());
        }
        let movement = runtime.transfer_movement();
        let plan = spatial_plan(action, actor, Some(target), work.fire, work.placement_phase, |player, policy| {
            movement.allows(if player == actor { work.task } else { target_task }, player, policy)
        })
        .ok_or_else(unavailable)?;
        if matches!(plan, SpatialPlan::Move(_)) {
            runtime.interrupt_relocation(work.task, actor)?;
        }
        Ok(plan)
    })?;
    let unchanged = plugify::Vec3::from([f32::NAN; 3]);
    let actor_at = match plan {
        SpatialPlan::Move(at) => at,
        SpatialPlan::Swap { target, actor_at, target_at } => {
            crate::s2sdk::TeleportEntity(target.pawn_handle, &target_at, &unchanged, &unchanged);
            if !work.current_player(actor) {
                return Err(crate::fault::Fault::cancelled("swap actor changed during teleport"));
            }
            actor_at
        }
    };
    crate::s2sdk::TeleportEntity(actor.pawn_handle, &actor_at, &unchanged, &unchanged);
    Ok(())
}

fn rule_weapons_plan<'a>(
    mode: funrounds_core::v2::GrantLoadoutMode,
    plan: Option<&'a funrounds_core::v2::WeaponsPlan>,
    state: Option<&'a ResolvedPlayerState>,
) -> Option<&'a funrounds_core::v2::WeaponsPlan> {
    plan.or_else(|| {
        (mode == funrounds_core::v2::GrantLoadoutMode::UpgradeOne)
            .then_some(state)
            .flatten()
            .map(|state| &state.loadout.weapons)
    })
    .filter(|plan| !plan.give.is_empty() || !plan.pick.is_empty())
}

/// Execute selected rule actions after the runtime lock has been released.
/// Each item revalidates both participants before touching engine state.
pub(crate) fn execute(work: RulesAction) {
    use funrounds_core::ViewTurnTarget;
    use funrounds_core::v2::{GrantLoadoutMode, RuleAction, SelfOrEnemyTarget, TargetControlEffect};

    let hold_fire_owner = if work.actions.iter().any(|action| matches!(action, RuleAction::TemporaryChicken { .. })) {
        Mechanism::ChickenPose
    } else {
        Mechanism::TargetAttackHold
    };
    let mut owns_shared_fire = false;
    for action in &work.actions {
        if !crate::callbacks_active() {
            return;
        }
        let Some(target_task) = work.target_for_action(action) else { continue };
        let Some((actor, target)) = super::recipes::runtime(|runtime| {
            let actor = if matches!(work.context.event, funrounds_core::v2::RuleEvent::Death) {
                work.current(runtime).then_some(None)?
            } else {
                Some(runtime.owned_live_task_player(work.task)?)
            };
            let target = if target_task == work.task {
                actor
            } else {
                runtime.owned_live_task_player(target_task)
            };
            Some((actor, target))
        })
        .flatten() else {
            return;
        };
        let chicken_corpse = match action {
            RuleAction::WorldChicken { .. } if work.context.event == funrounds_core::v2::RuleEvent::Kill => {
                work.death.filter(|death| death.task == target_task)
            }
            _ => None,
        };
        if target.is_none() && chicken_corpse.is_none() && !matches!(action, RuleAction::Revive { .. } | RuleAction::ChainDamage { .. }) {
            continue;
        }
        let now = crate::s2sdk::GetGameTime();

        let result = match action {
            RuleAction::ApplyPreset {
                target: preset_target,
                preset,
                duration_seconds,
            } => {
                let task = match preset_target {
                    SelfOrEnemyTarget::Actor => work.task,
                    SelfOrEnemyTarget::Enemy => target_task,
                };
                crate::runtime::recipes::runtime(|runtime| {
                    (work.current(runtime) && runtime.owned_live_task_player(task).is_some())
                        .then(|| runtime.apply_rule_preset(task, preset, *duration_seconds, now))
                })
                .flatten()
                .unwrap_or_else(|| Err(crate::fault::Fault::cancelled("rule preset participant changed")))
            }
            RuleAction::TargetControl(TargetControlEffect::ArmKnifeStrike { strike_window_seconds }) => {
                let armed = crate::runtime::recipes::runtime(|runtime| {
                    let (Some(actor), Some(target)) = (actor, target) else { return false };
                    work.current(runtime)
                        && runtime.combat_task(actor) == Some(work.task)
                        && runtime.owned_live_task_player(target_task) == Some(target)
                        && runtime.grant_knife_strike(actor, target, *strike_window_seconds)
                })
                .unwrap_or(false);
                if armed {
                    Ok(())
                } else {
                    Err(crate::fault::Fault::cancelled("rule knife strike could not be armed"))
                }
            }
            RuleAction::TargetControl(TargetControlEffect::Hold(hold)) => with_rule_effect(target_task, |effect| {
                if !can_execute_hold(effect, hold, hold_fire_owner)
                    || (hold.fire
                        && hold_fire_owner == Mechanism::ChickenPose
                        && !owns_shared_fire
                        && !effect.recipe_resource_free(super::leases::Resource::FireGate))
                {
                    return Err(crate::fault::Fault::cancelled("target hold resource is unavailable"));
                }
                let until = now + hold.duration_seconds;
                if hold.movement && !effect.grant_movement_hold(until)? {
                    return Err(crate::fault::Fault::cancelled("target cannot be movement-held"));
                }
                if hold.fire {
                    if !effect.grant_attack_hold(until, hold_fire_owner) {
                        return Err(crate::fault::Fault::cancelled("target fire gate is unavailable"));
                    }
                    owns_shared_fire = hold_fire_owner == Mechanism::ChickenPose;
                }
                Ok(())
            }),
            RuleAction::TemporaryChicken { duration_seconds } => with_rule_effect(target_task, |effect| {
                let until = now + duration_seconds;
                if !effect.can_become_timed_chicken(owns_shared_fire) || !effect.request_timed_chicken(until) {
                    return Err(crate::fault::Fault::cancelled("target cannot be changed to a timed chicken"));
                }
                effect.update_presentation(|| true)?;
                if !effect.is_chicken() {
                    return Err(crate::fault::Fault::cancelled("timed chicken presentation was not applied"));
                }
                if !effect.grant_attack_hold(until, Mechanism::ChickenPose) {
                    return Err(crate::fault::Fault::cancelled("timed chicken fire gate is unavailable"));
                }
                owns_shared_fire = true;
                Ok(())
            }),
            RuleAction::BodyScale(settings) => {
                let scaled = crate::runtime::recipes::runtime(|runtime| {
                    if !work.current(runtime)
                        || !runtime.effects.get(&work.task.player.slot).is_some_and(|effect| {
                            effect.identity == work.task.player
                                && effect.round == work.task.round
                                && !effect.has_pending_loadout()
                                && effect.mine_scale_settled()
                        })
                    {
                        return false;
                    }
                    let [low, high] = settings.scale;
                    let scale = if low == high { low } else { runtime.rng.random_range(low..=high) };
                    runtime.public_properties.scale_body(work.task, *settings, scale, now)
                })
                .unwrap_or(false);
                if scaled {
                    Ok(())
                } else {
                    Err(crate::fault::Fault::cancelled("rule body scale could not be applied"))
                }
            }
            RuleAction::Heal { .. } => execute_rule_heal(&work, target_task, action),
            RuleAction::Knockback { impulse } => match (actor, target) {
                (Some(source), Some(victim)) => execute_rule_knockback(&work, source, victim, target_task, *impulse),
                _ => Err(crate::fault::Fault::cancelled("rule knockback participants changed")),
            },
            RuleAction::Revive { at_death_spot, .. } => {
                let result = crate::runtime::recipes::runtime(|runtime| {
                    let death = work.death?;
                    (matches!(work.context.event, funrounds_core::v2::RuleEvent::Death) && work.current(runtime))
                        .then(|| runtime.queue_rule_revive(death, *at_death_spot))
                })
                .flatten()
                .unwrap_or(false);
                if result {
                    Ok(())
                } else {
                    Err(crate::fault::Fault::cancelled("rule revive could not be queued"))
                }
            }
            RuleAction::StealAmmo { clip_bullets, .. } => match (actor, target) {
                (Some(actor), Some(victim)) => execute_rule_steal_ammo(&work, actor, victim, target_task, *clip_bullets),
                _ => Err(crate::fault::Fault::cancelled("rule ammo participants changed")),
            },
            RuleAction::VisualInvisibility { duration_seconds } => with_rule_effect(target_task, |effect| {
                effect.grant_visual_hidden_until(now + duration_seconds);
                effect.update_translucent(now, target_task.round)
            }),
            RuleAction::Invulnerable {
                duration_seconds,
                clear_on_attack,
                real_client_only,
            } => crate::runtime::recipes::runtime(|runtime| {
                if !work.current(runtime) || runtime.owned_live_task_player(target_task).is_none() {
                    return Err(crate::fault::Fault::cancelled("invulnerability participant changed"));
                }
                runtime.apply_rule_invulnerability(target_task, *duration_seconds, *clear_on_attack, *real_client_only, now)
            })
            .unwrap_or_else(|| Err(crate::fault::Fault::cancelled("invulnerability runtime unavailable"))),
            RuleAction::TemporalRewind { seconds_ago, leave_chicken } => execute_temporal_rewind(&work, actor, *seconds_ago, *leave_chicken, now),
            RuleAction::SpatialTransfer { .. } => execute_spatial_transfer(&work, action, actor, target),
            RuleAction::WorldChicken { settings, .. } => (|| {
                let actor = actor.ok_or_else(|| crate::fault::Fault::cancelled("rule world-chicken owner changed"))?;
                let (anchor, origin) = if let Some(death) = chicken_corpse {
                    (actor, Some(death.origin))
                } else {
                    (
                        target.ok_or_else(|| crate::fault::Fault::cancelled("rule world-chicken anchor changed"))?,
                        None,
                    )
                };
                super::leave_chicken::spawn_near(work.task, anchor, origin, *settings, work.placement_phase, |runtime| {
                    runtime.owned_live_task_player(work.task) == Some(actor)
                        && chicken_corpse.map_or_else(
                            || runtime.owned_live_task_player(target_task) == Some(anchor),
                            |death| death.dead_task(runtime).is_some(),
                        )
                })
                .map(|_| ())
                .map_err(crate::fault::Fault::cancelled)
            })(),
            RuleAction::ViewTurn {
                target: turn_target,
                settings,
            } => {
                let mut players = Vec::with_capacity(2);
                if matches!(turn_target, ViewTurnTarget::Actor | ViewTurnTarget::Both)
                    && let Some(actor) = actor
                {
                    players.push((actor, work.task));
                }
                if matches!(turn_target, ViewTurnTarget::Enemy | ViewTurnTarget::Both)
                    && let Some(target) = target
                {
                    players.push((target, target_task));
                }
                let mut success = !players.is_empty();
                for (player, task) in players {
                    let delta = crate::runtime::recipes::runtime(|runtime| {
                        (work.current(runtime) && runtime.owned_live_task_player(task) == Some(player)).then(|| {
                            let [min, max] = settings.yaw_delta_degrees;
                            if min == max { min } else { runtime.rng.random_range(min..=max) }
                        })
                    })
                    .flatten();
                    let Some(delta) = delta else {
                        success = false;
                        continue;
                    };
                    let before = crate::s2sdk::GetClientEyeAngles(player.slot);
                    let yaw = (before.y + delta + 180.0).rem_euclid(360.0) - 180.0;
                    let requested = plugify::Vec3::from([before.x, yaw, before.z]);
                    if !crate::imomoe_native_base::SnapPlayerViewAngles(player.pawn_handle, &requested) {
                        success = false;
                        continue;
                    }
                }
                if success {
                    Ok(())
                } else {
                    Err(crate::fault::Fault::cancelled("rule view turn could not be applied"))
                }
            }
            RuleAction::TemporaryTeamConversion { duration_seconds } => {
                let switch = crate::runtime::recipes::runtime(|runtime| {
                    let (Some(actor), Some(target)) = (actor, target) else { return None };
                    (runtime.owned_live_task_player(work.task) == Some(actor) && runtime.owned_live_task_player(target_task) == Some(target))
                        .then(|| runtime.prepare_rule_conversion(actor, target, *duration_seconds))
                        .flatten()
                })
                .flatten();
                if let Some(switch) = switch {
                    crate::runtime::team_conversion::switch_team(switch);
                    crate::runtime::recipes::runtime(|runtime| runtime.finish_team_switch(switch));
                    Ok(())
                } else {
                    Err(crate::fault::Fault::cancelled("rule team conversion could not be prepared"))
                }
            }
            RuleAction::GrantLoadout { mode, weapons } => {
                let plan = crate::runtime::recipes::runtime(|runtime| {
                    let actor = actor?;
                    if !work.current(runtime) || runtime.combat_task(actor) != Some(work.task) {
                        return None;
                    }
                    rule_weapons_plan(*mode, weapons.as_ref(), runtime.life_state(actor.slot)).cloned()
                })
                .flatten();
                if let Some(plan) = plan {
                    crate::runtime::recipes::runtime(|runtime| match mode {
                        GrantLoadoutMode::UpgradeOne => runtime.queue_rule_weapon_upgrade(
                            work.task,
                            plan,
                            work.fired.as_ref(),
                            matches!(work.context.event, funrounds_core::v2::RuleEvent::Kill),
                        ),
                        GrantLoadoutMode::ApplyPlan => runtime.queue_rule_loadout_plan(work.task, plan),
                    });
                    Ok(())
                } else {
                    Err(crate::fault::Fault::cancelled("rule loadout plan is unavailable"))
                }
            }
            RuleAction::DisarmOrSwitchWeapon { switch_weight, drop_weight } => {
                if let Some(fired) = work.fired.clone() {
                    crate::runtime::recipes::runtime(|runtime| {
                        if actor.is_some_and(|actor| work.current(runtime) && runtime.combat_task(actor) == Some(work.task)) {
                            runtime.queue_rule_weapon_action(work.task, fired, *switch_weight, *drop_weight);
                        }
                    });
                    Ok(())
                } else {
                    Err(crate::fault::Fault::cancelled("rule fired-weapon receipt is unavailable"))
                }
            }
            RuleAction::ChainDamage { fraction, radius } => {
                let queued =
                    super::recipes::runtime(|runtime| {
                        let actor = actor.filter(|actor| work.current(runtime) && runtime.combat_task(*actor) == Some(work.task))?;
                        let amount = chain_amount(work.damage, *fraction)?;
                        let origin = if matches!(work.context.event, funrounds_core::v2::RuleEvent::Hit { lethal: true, .. }) {
                            let death = work.death.filter(|death| death.task == target_task)?;
                            death.dead_task(runtime)?;
                            death.origin
                        } else {
                            let center = target.filter(|&center| runtime.owned_live_task_player(target_task) == Some(center))?;
                            crate::s2sdk::GetEntityAbsOrigin(center.pawn_handle)
                        };
                        let targets = chain_targets(actor, target_task, origin, *radius)
                            .filter_map(|candidate| runtime.combat_task(candidate))
                            .collect::<Vec<_>>();
                        let found = !targets.is_empty();
                        runtime.engine_actions.extend(targets.into_iter().map(|candidate| {
                            super::EngineAction::ChainDamage(super::personal_combat::ChainHit::for_rule(work.task, candidate, amount))
                        }));
                        Some(found)
                    })
                    .flatten()
                    .unwrap_or(false);
                queued
                    .then_some(())
                    .ok_or_else(|| crate::fault::Fault::cancelled("rule chain damage has no eligible nearby targets"))
            }
        };

        if let Err(fault) = result {
            if fault.scope == crate::fault::Scope::Cancelled {
                crate::logging::emit!(
                    Debug,
                    "rules",
                    "rule action skipped slot={} action={}: {fault}",
                    work.task.player.slot,
                    action.kind_key()
                );
            } else {
                let remains_current = super::recipes::runtime(|runtime| {
                    runtime.handle_fault(fault);
                    work.current(runtime) && runtime.classic_round()
                })
                .unwrap_or(false);
                if !remains_current {
                    return;
                }
            }
        }
    }
}

fn chain_amount(damage: Option<RuleDamageReceipt>, fraction: f32) -> Option<f32> {
    let amount = damage?.health_loss as f32 * fraction;
    (amount.is_finite() && amount > 0.0).then_some(amount)
}

fn chain_targets(
    actor: crate::game::LivePlayer,
    hit: PlayerTask,
    origin: plugify::Vec3,
    radius: f32,
) -> impl Iterator<Item = crate::game::LivePlayer> {
    let origin: [f32; 3] = origin.into();
    let radius_squared = radius * radius;
    (0..crate::s2sdk::GetMaxClients())
        .filter(move |&slot| slot != actor.slot && slot != hit.player.slot)
        .filter_map(crate::game::LivePlayer::resolve)
        .filter(move |&candidate| {
            let position: [f32; 3] = crate::s2sdk::GetEntityAbsOrigin(candidate.pawn_handle).into();
            let squared = position.into_iter().zip(origin).map(|(pos, center)| (pos - center).powi(2)).sum::<f32>();
            squared <= radius_squared && super::knife_strike::enemies(actor, candidate)
        })
}

fn heal_target(
    action: &funrounds_core::v2::RuleAction,
    player: crate::game::LivePlayer,
    state: &ResolvedPlayerState,
    current: i32,
    damage: Option<RuleDamageReceipt>,
) -> Option<i32> {
    use funrounds_core::v2::{HealCap, HealMaxBasis, RuleAction};
    let &RuleAction::Heal {
        fixed,
        max_health_fraction,
        damage_fraction,
        max_health_basis,
        cap,
    } = action
    else {
        return None;
    };
    let base_max = i64::from(state.modifiers.health.max(1));
    let native = || {
        crate::s2sdk::GetEntSchema2(
            crate::s2sdk::EntHandleToEntPointer(player.pawn_handle),
            &plugify::Str::from_str("CBaseEntity"),
            &plugify::Str::from_str("m_iMaxHealth"),
            0,
        )
    };
    let native_max = (max_health_basis == HealMaxBasis::NativeMaxHealth || cap == HealCap::NativeMaxHealth).then(native);
    let basis = match max_health_basis {
        HealMaxBasis::BaseHealth => base_max,
        HealMaxBasis::NativeMaxHealth => native_max?,
    };
    let mut amount = i64::from(fixed.unwrap_or_default());
    if let Some(fraction) = max_health_fraction {
        amount = amount.saturating_add((basis as f32 * fraction).round() as i64);
    }
    if let Some(fraction) = damage_fraction {
        amount = amount.saturating_add((damage?.health_loss as f32 * fraction).round() as i64);
    }
    let cap = match cap {
        HealCap::None => i64::MAX,
        HealCap::BaseHealth => base_max,
        HealCap::NativeMaxHealth => native_max?,
        HealCap::HealingCap => (base_max as f32 * state.modifiers.healing_cap_base_multiple).round() as i64,
    };
    let healed = i64::from(current)
        .saturating_add(amount.max(0))
        .min(cap)
        .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    (healed > current).then_some(healed)
}

fn execute_rule_heal(work: &RulesAction, task: PlayerTask, action: &funrounds_core::v2::RuleAction) -> Result<(), crate::fault::Fault> {
    let (player, healed) = super::recipes::runtime(|runtime| {
        let player = crate::game::LivePlayer::resolve(task.player.slot)?;
        if !work.current(runtime) || runtime.combat_task(player) != Some(task) {
            return None;
        }
        let state = runtime.life_state(task.player.slot)?;
        let health = crate::s2sdk::GetClientHealth(player.slot);
        Some((player, heal_target(action, player, state, health, work.damage)?))
    })
    .flatten()
    .ok_or_else(|| crate::fault::Fault::cancelled("rule heal has no effective health gain or current participant"))?;
    crate::s2sdk::SetClientHealth(player.slot, healed);
    Ok(())
}

fn execute_rule_knockback(
    work: &RulesAction,
    source: crate::game::LivePlayer,
    victim: crate::game::LivePlayer,
    victim_task: PlayerTask,
    impulse: f32,
) -> Result<(), crate::fault::Fault> {
    let valid = crate::runtime::recipes::runtime(|runtime| {
        runtime.owned_live_task_player(work.task) == Some(source) && runtime.owned_live_task_player(victim_task) == Some(victim)
    })
    .unwrap_or(false);
    if !valid {
        return Err(crate::fault::Fault::cancelled("rule knockback participant changed"));
    }
    if impulse == 0.0 {
        return Ok(());
    }
    let velocity =
        knockback_velocity(source, victim, impulse).ok_or_else(|| crate::fault::Fault::cancelled("rule knockback direction unavailable"))?;
    crate::s2sdk::SetClientAbsVelocity(victim.slot, &velocity);
    Ok(())
}

fn knockback_velocity(source: crate::game::LivePlayer, victim: crate::game::LivePlayer, impulse: f32) -> Option<plugify::Vec3> {
    if !impulse.is_finite() || impulse <= 0.0 {
        return None;
    }
    let source_pos = crate::s2sdk::GetClientAbsOrigin(source.slot);
    let victim_pos = crate::s2sdk::GetClientAbsOrigin(victim.slot);
    let dx = victim_pos.x - source_pos.x;
    let dy = victim_pos.y - source_pos.y;
    let length = dx.hypot(dy);
    if !length.is_finite() || length <= 0.0 {
        return None;
    }
    let mut velocity = crate::s2sdk::GetClientAbsVelocity(victim.slot);
    velocity.x += impulse * (dx / length);
    velocity.y += impulse * (dy / length);
    [velocity.x, velocity.y, velocity.z].into_iter().all(f32::is_finite).then_some(velocity)
}

const CLIP_CLASS: &str = "CBasePlayerWeapon";
const CLIP_FIELD: &str = "m_iClip1";

fn active_clip(player: crate::game::LivePlayer) -> Option<(usize, i64)> {
    use crate::{game::LivePlayer, s2sdk};
    use plugify::Str;
    if LivePlayer::resolve(player.slot) != Some(player) {
        return None;
    }
    let weapon = s2sdk::GetClientActiveWeapon(player.slot);
    if !s2sdk::IsValidEntHandle(weapon) || s2sdk::GetEntityOwner(weapon) != player.pawn_handle {
        return None;
    }
    let pointer = crate::game::live_entity_pointer(weapon)?;
    let clip = s2sdk::GetEntSchema2(pointer, &Str::from_str(CLIP_CLASS), &Str::from_str(CLIP_FIELD), 0);
    (clip > 0).then_some((pointer, clip))
}

fn execute_rule_steal_ammo(
    work: &RulesAction,
    actor: crate::game::LivePlayer,
    victim: crate::game::LivePlayer,
    victim_task: PlayerTask,
    requested: u32,
) -> Result<(), crate::fault::Fault> {
    use plugify::Str;
    let valid = crate::runtime::recipes::runtime(|runtime| {
        runtime.owned_live_task_player(work.task) == Some(actor) && runtime.owned_live_task_player(victim_task) == Some(victim)
    })
    .unwrap_or(false);
    if !valid {
        return Err(crate::fault::Fault::cancelled("rule ammo participants changed"));
    }
    let (pointer, clip) = active_clip(victim).ok_or_else(|| crate::fault::Fault::cancelled("rule ammo target has no active clip"))?;
    let remaining = clip.saturating_sub(i64::from(requested)).max(0);
    let class = Str::from_str(CLIP_CLASS);
    let field = Str::from_str(CLIP_FIELD);
    crate::s2sdk::SetEntSchema2(pointer, &class, &field, remaining, true, 0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use funrounds_core::{
        PlayerTracker,
        v2::{
            Capabilities, CapabilityPack, EventRule, LimitScope, OverlayPriority, OverlayStack, RoundController, RuleAction, RuleActionPlan,
            RuleEvent, RuleTeam, RuleTrigger,
        },
    };
    use rand::{SeedableRng, rngs::StdRng};

    fn task(players: &mut PlayerTracker, round: funrounds_core::RoundGeneration, slot: i32, spawn_key: u64) -> PlayerTask {
        if players.connection_identity(slot).is_none() {
            players.connect(slot);
        }
        PlayerTask {
            round,
            player: players.spawn(slot, spawn_key, 0x1000 + spawn_key as u32).unwrap(),
        }
    }

    fn resolved() -> ResolvedPlayerState {
        let pack = CapabilityPack::default();
        let mut overlays = OverlayStack::default();
        overlays.push(OverlayPriority::DefaultsBase, &pack);
        overlays.resolve(&mut StdRng::seed_from_u64(7))
    }

    #[test]
    fn life_change_resets_rule_tracker_and_disconnect_cleanup_is_scoped() {
        let mut state = State::default();
        let mut players = PlayerTracker::default();
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let first = task(&mut players, round, 2, 1);
        let second = task(&mut players, round, 2, 2);
        let mut resolved = resolved();
        resolved.rules.push(EventRule {
            id: Some("installed".into()),
            slot: None,
            when: RuleTrigger::OnSpawn {},
            condition: None,
            chance: 1.0,
            cooldown_seconds: 0.0,
            uses_per_life: Some(1),
            limit_scope: LimitScope::Life,
            action_plan: RuleActionPlan::Steps(vec![RuleAction::VisualInvisibility { duration_seconds: 1.0 }]),
        });
        let context = RuleContext {
            event: RuleEvent::Spawn,
            now: 0.0,
            self_health: 100,
            self_team: RuleTeam::Terrorists,
            real_client: true,
            target: None,
            bullet_impact: false,
        };
        let mut rng = StdRng::seed_from_u64(3);
        let sources = [RuleSource {
            priority: funrounds_core::v2::OverlayPriority::ModeBase,
            layer_order: 0,
            rule_index: 0,
        }];
        state.evaluate_owned((first, None), (&sources, &resolved.rules), &context, |_| true, |_| false, &mut rng);
        assert_eq!(state.lives.get(&2).unwrap().0, first);
        state.evaluate_owned((second, None), (&sources, &resolved.rules), &context, |_| true, |_| false, &mut rng);
        assert_eq!(state.lives.get(&2).unwrap().0, second);
        state.forget(2);
        assert!(state.is_clean());
    }
}
