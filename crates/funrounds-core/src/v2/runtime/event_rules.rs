// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{roll_chance, weighted_index};
use crate::v2::rules::{EnemyOrOtherTarget, HitSource, HurtSourceV2, RuleTeam, SelfOrEnemyTarget, StealAmmoTarget};
use crate::v2::{EventRule, LimitScope, RuleAction, RuleActionPlan, RuleCondition, RuleTrigger};
use crate::{InspectWeapon, LethalSource, SpatialRoute, SpatialTarget, TeamRelation, ViewTurnTarget};
use rand::Rng;
use std::collections::BTreeMap;

/// An event receipt classified by the adapter for the rule owner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RuleEvent {
    Spawn,
    Kill,
    Death,
    Hurt {
        direct_firearm: bool,
    },
    Lethal {
        source: LethalSource,
    },
    Fire,
    Hit {
        direct_firearm: bool,
        lethal: bool,
        health_loss: bool,
    },
    Inspect {
        weapon: InspectWeapon,
    },
    /// Elapsed time since this interval was armed or last dispatched.
    Interval {
        elapsed_seconds: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuleTarget {
    pub alive: bool,
    /// Combat relationship, including free-for-all when applicable.
    pub enemy: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RuleContext {
    pub event: RuleEvent,
    /// Monotonic game time in seconds.
    pub now: f64,
    pub self_health: i32,
    pub self_team: RuleTeam,
    pub real_client: bool,
    pub target: Option<RuleTarget>,
    pub bullet_impact: bool,
}

impl RuleContext {
    fn target(self) -> Option<RuleTarget> {
        match self.event {
            RuleEvent::Spawn | RuleEvent::Death | RuleEvent::Fire => None,
            RuleEvent::Lethal {
                source: LethalSource::Fall | LethalSource::Burn,
            } => None,
            RuleEvent::Inspect { .. } => self.target.filter(|target| target.enemy && target.alive),
            _ => self.target,
        }
    }

    fn matches(self, trigger: &RuleTrigger) -> bool {
        let target = self.target();
        let enemy = target.is_some_and(|target| target.enemy);
        match (trigger, self.event) {
            (RuleTrigger::OnSpawn {}, RuleEvent::Spawn) | (RuleTrigger::OnDeath {}, RuleEvent::Death) | (RuleTrigger::OnFire {}, RuleEvent::Fire) => {
                true
            }
            (RuleTrigger::OnKill { enemy_only }, RuleEvent::Kill) => target.is_some() && (!enemy_only || enemy),
            (RuleTrigger::OnHurt { source }, RuleEvent::Hurt { direct_firearm }) => {
                self.self_health > 0 && enemy && (*source == HurtSourceV2::EnemyDamage || direct_firearm)
            }
            (RuleTrigger::OnLethal { sources }, RuleEvent::Lethal { source }) => sources.contains(&source),
            (
                RuleTrigger::OnHit {
                    source,
                    include_lethal,
                    require_health_loss,
                },
                RuleEvent::Hit {
                    direct_firearm,
                    lethal,
                    health_loss,
                },
            ) => {
                let source_matches = match source {
                    HitSource::DirectFirearm => enemy && direct_firearm,
                    HitSource::EnemyDamage => enemy,
                    HitSource::AnyPlayerDamage => target.is_some(),
                };
                source_matches && (*include_lethal || !lethal) && (!*require_health_loss || health_loss)
            }
            (RuleTrigger::OnInspect { with }, RuleEvent::Inspect { weapon }) => *with == InspectWeapon::AnyWeapon || *with == weapon,
            (RuleTrigger::OnInterval { interval_seconds, .. }, RuleEvent::Interval { elapsed_seconds }) => {
                self.self_health > 0 && elapsed_seconds >= *interval_seconds
            }
            _ => false,
        }
    }

    fn satisfies(self, condition: RuleCondition) -> bool {
        let target = self.target();
        condition.self_min_health.is_none_or(|min| self.self_health >= min)
            && condition.self_max_health.is_none_or(|max| self.self_health <= max)
            && condition.self_team.is_none_or(|team| self.self_team == team)
            && condition.target_present.is_none_or(|present| target.is_some() == present)
            && condition
                .target_alive
                .is_none_or(|alive| target.is_some_and(|target| target.alive) == alive)
    }

    fn admits(self, action: &RuleAction) -> bool {
        let target = self.target();
        let live_enemy = target.is_some_and(|target| target.alive && target.enemy);
        match action {
            RuleAction::SpatialTransfer {
                route: SpatialRoute::BulletImpact,
                ..
            } => self.bullet_impact && matches!(self.event, RuleEvent::Hurt { .. } | RuleEvent::Fire),
            RuleAction::SpatialTransfer {
                target: SpatialTarget::Enemy,
                ..
            }
            | RuleAction::TargetControl(_)
            | RuleAction::TemporaryChicken { .. }
            | RuleAction::TemporaryTeamConversion { .. }
            | RuleAction::ViewTurn {
                target: ViewTurnTarget::Enemy | ViewTurnTarget::Both,
                ..
            }
            | RuleAction::ApplyPreset {
                target: SelfOrEnemyTarget::Enemy,
                ..
            } => live_enemy,
            RuleAction::WorldChicken {
                target: EnemyOrOtherTarget::Enemy,
                ..
            } => target.is_some_and(|target| target.enemy && (target.alive || self.event == RuleEvent::Kill)),
            RuleAction::SpatialTransfer {
                target: SpatialTarget::Other,
                ..
            }
            | RuleAction::WorldChicken {
                target: EnemyOrOtherTarget::Other,
                ..
            } => matches!(self.event, RuleEvent::Interval { .. }) && target.is_some_and(|target| target.alive),
            // AnyPlayerDamage deliberately admits same-team victims. Chain damage can use a dead victim's location.
            RuleAction::Knockback { .. }
            | RuleAction::StealAmmo {
                target: StealAmmoTarget::Enemy,
                ..
            } => target.is_some_and(|target| target.alive),
            RuleAction::StealAmmo {
                target: StealAmmoTarget::Actor,
                ..
            } => self.self_health > 0,
            RuleAction::ChainDamage { .. } => target.is_some(),
            RuleAction::Invulnerable { real_client_only, .. } => !real_client_only || self.real_client,
            _ => true,
        }
    }
}

/// Select one feasible action sequence; the adapter can add receipts for live state such as a rewind history or a lease.
pub(in crate::v2) fn select_executable_actions<'a>(
    plan: &'a RuleActionPlan,
    context: &RuleContext,
    can_execute: impl Fn(&RuleAction) -> bool,
    rng: &mut impl Rng,
) -> Option<&'a [RuleAction]> {
    let feasible = |actions: &[RuleAction]| actions.iter().all(|action| context.admits(action) && can_execute(action));
    match plan {
        RuleActionPlan::Steps(actions) => feasible(actions).then_some(actions),
        RuleActionPlan::PickBranch(branches) => {
            let candidates: Vec<_> = branches.iter().filter(|branch| feasible(&branch.actions)).collect();
            weighted_index(&candidates, |branch| branch.weight, rng).map(|index| candidates[index].actions.as_slice())
        }
    }
}

/// An accepted trigger. For lethal events, the synchronous health lock has already succeeded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RuleDecision<'a> {
    pub actions: &'a [RuleAction],
}

#[derive(Clone, Copy, Default)]
struct Usage {
    uses: u32,
    ready_at: Option<f64>,
}

impl Usage {
    fn cooling_down(self, now: f64) -> bool {
        self.ready_at.is_some_and(|ready_at| now < ready_at)
    }
}

#[derive(Default)]
struct RuleUsage {
    total: Usage,
    this_life: Usage,
}

impl RuleUsage {
    fn consume_use(&mut self) {
        self.total.uses += 1;
        self.this_life.uses += 1;
    }

    fn start_cooldown(&mut self, rule: &EventRule, now: f64) {
        if rule.cooldown_seconds > 0.0 {
            let ready_at = Some(now + f64::from(rule.cooldown_seconds));
            self.total.ready_at = ready_at;
            self.this_life.ready_at = ready_at;
        }
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum QuotaKey<K> {
    Slot(String),
    Rule(K),
}

/// Tracks one player's quotas for a round and connection. Use a stable key for unslotted
/// rules (independent of the order of the currently active rules).
pub struct RuleTracker<K = usize> {
    life: BTreeMap<QuotaKey<K>, RuleUsage>,
    round_connection: BTreeMap<QuotaKey<K>, RuleUsage>,
}

impl<K> Default for RuleTracker<K> {
    fn default() -> Self {
        Self {
            life: BTreeMap::new(),
            round_connection: BTreeMap::new(),
        }
    }
}

impl<K: Ord> RuleTracker<K> {
    pub fn start_life(&mut self) {
        self.life.clear();
        for usage in self.round_connection.values_mut() {
            usage.this_life = Usage::default();
        }
    }

    pub fn reset(&mut self) {
        self.life.clear();
        self.round_connection.clear();
    }

    /// Admit an ordinary trigger and reserve its cooldown and uses at dispatch.
    /// Lethal events must go through `evaluate_lethal` to confirm the health write first.
    pub fn evaluate<'a>(
        &mut self,
        key: K,
        rule: &'a EventRule,
        context: &RuleContext,
        can_execute: impl Fn(&RuleAction) -> bool,
        rng: &mut impl Rng,
    ) -> Option<RuleDecision<'a>> {
        if matches!(context.event, RuleEvent::Lethal { .. }) {
            return None;
        }
        let (key, actions) = self.prepare(key, rule, context, can_execute, rng)?;
        let consume_before_chance = rule.uses_per_life.is_some()
            && actions.iter().any(|action| {
                matches!(
                    action,
                    RuleAction::Revive {
                        consume_uses_before_chance: true,
                        ..
                    }
                )
            });
        let state = if consume_before_chance {
            let state = self.usage_mut(rule.limit_scope, key);
            state.consume_use();
            if !roll_chance(rule.chance, rng) {
                return None;
            }
            state
        } else {
            if !roll_chance(rule.chance, rng) {
                return None;
            }
            let state = self.usage_mut(rule.limit_scope, key);
            if rule.uses_per_life.is_some() {
                state.consume_use();
            }
            state
        };
        state.start_cooldown(rule, context.now);
        Some(RuleDecision { actions })
    }

    /// Admit a lethal rule only after the synchronous write of 1 HP succeeds.
    pub fn evaluate_lethal<'a>(
        &mut self,
        key: K,
        rule: &'a EventRule,
        context: &RuleContext,
        can_execute: impl Fn(&RuleAction) -> bool,
        lock_health: impl FnOnce(i32) -> bool,
        rng: &mut impl Rng,
    ) -> Option<RuleDecision<'a>> {
        if !matches!(context.event, RuleEvent::Lethal { .. }) {
            return None;
        }
        let (key, actions) = self.prepare(key, rule, context, can_execute, rng)?;
        if !roll_chance(rule.chance, rng) || !lock_health(1) {
            return None;
        }
        let state = self.usage_mut(rule.limit_scope, key);
        if rule.uses_per_life.is_some() {
            state.consume_use();
        }
        state.start_cooldown(rule, context.now);
        Some(RuleDecision { actions })
    }

    fn prepare<'a>(
        &self,
        key: K,
        rule: &'a EventRule,
        context: &RuleContext,
        can_execute: impl Fn(&RuleAction) -> bool,
        rng: &mut impl Rng,
    ) -> Option<(QuotaKey<K>, &'a [RuleAction])> {
        if !context.matches(&rule.when) || !rule.condition.is_none_or(|condition| context.satisfies(condition)) {
            return None;
        }
        let key = rule.slot.as_ref().map_or(QuotaKey::Rule(key), |slot| QuotaKey::Slot(slot.clone()));
        let life = self.life.get(&key);
        let round = self.round_connection.get(&key);
        let shared_slot = matches!(key, QuotaKey::Slot(_));
        // A slot carries its current-life budget across replacements. Only round-scoped
        // charges (and their cooldowns) persist when a new life starts.
        let (primary, other_scope) = match rule.limit_scope {
            LimitScope::Life => (life.map(|usage| usage.total), round.filter(|_| shared_slot).map(|usage| usage.this_life)),
            LimitScope::RoundConnection => (round.map(|usage| usage.total), life.filter(|_| shared_slot).map(|usage| usage.total)),
        };
        let primary = primary.unwrap_or_default();
        let other_scope = other_scope.unwrap_or_default();
        if primary.cooling_down(context.now)
            || other_scope.cooling_down(context.now)
            || rule.uses_per_life.is_some_and(|max| primary.uses.saturating_add(other_scope.uses) >= max)
        {
            return None;
        }
        let can_execute = |action: &RuleAction| {
            if let RuleTrigger::OnInterval { team_relation, .. } = &rule.when
                && matches!(
                    action,
                    RuleAction::SpatialTransfer {
                        target: SpatialTarget::Other,
                        ..
                    } | RuleAction::WorldChicken {
                        target: EnemyOrOtherTarget::Other,
                        ..
                    }
                )
                && !context.target().is_some_and(|target| match team_relation {
                    TeamRelation::Any => true,
                    TeamRelation::Ally => !target.enemy,
                    TeamRelation::Enemy => target.enemy,
                })
            {
                return false;
            }
            can_execute(action)
        };
        let actions = select_executable_actions(&rule.action_plan, context, can_execute, rng)?;
        Some((key, actions))
    }

    fn usage_mut(&mut self, scope: LimitScope, key: QuotaKey<K>) -> &mut RuleUsage {
        let usage = match scope {
            LimitScope::Life => &mut self.life,
            LimitScope::RoundConnection => &mut self.round_connection,
        };
        usage.entry(key).or_default()
    }
}
