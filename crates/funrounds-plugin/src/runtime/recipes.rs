// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{
    EngineAction, Runtime,
    knife_strike::enemies,
    leases::{InputKey, Lease, Resource},
    leave_chicken, set_target_attack_callback,
    shooting::FireReceipt,
    spatial_transfer, team_conversion,
};
use crate::{
    RUNTIME, callbacks_active, damage,
    effects::Effect,
    fault::{Fault, Mechanism},
    game::LivePlayer,
    imomoe_native_base, s2sdk,
};
use funrounds_core::{
    AbilityStep, Hold, InspectEdge, InspectWeapon, Mode, Phase, PlayerTask, RecipeBranch, Relocation as Route, SpatialTarget, TeamRelation,
    TemporalFrame, ViewTurn, ViewTurnTarget,
};
use plugify::Vec3;
use rand::{RngExt, seq::SliceRandom};
use std::{
    collections::HashMap,
    panic::{AssertUnwindSafe, catch_unwind},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Participant {
    pub(super) player: LivePlayer,
    pub(super) task: PlayerTask,
}

impl Participant {
    pub(super) fn capture(runtime: &Runtime, player: LivePlayer) -> Option<Self> {
        let task = runtime.combat_task(player)?;
        player.pawn_controller()?;
        Some(Self { player, task })
    }

    pub(super) fn resolve(runtime: &Runtime, slot: i32) -> Option<Self> {
        Self::capture(runtime, LivePlayer::resolve(slot)?)
    }

    pub(super) fn current(self, runtime: &Runtime) -> bool {
        runtime.followup_life_current(self.task, self.player)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    Hurt,
    Lethal,
    Inspect,
    Fire,
    Hit,
    Interval,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TriggerContext {
    actor: Participant,
    enemy: Option<Participant>,
    entry: Entry,
    hit: Option<super::recipe_hurt::HitId>,
    fire: Option<FireReceipt>,
}

impl TriggerContext {
    fn damage(receipt: super::recipe_hurt::Receipt) -> impl Iterator<Item = Self> {
        let make = |actor, enemy, entry| Self {
            actor,
            enemy: Some(enemy),
            entry,
            hit: Some(receipt.id),
            fire: None,
        };
        [
            receipt
                .enemy
                .filter(|_| receipt.hurt)
                .map(|enemy| make(receipt.actor, enemy, Entry::Hurt)),
            receipt.enemy.filter(|_| receipt.hit).map(|enemy| make(enemy, receipt.actor, Entry::Hit)),
        ]
        .into_iter()
        .flatten()
    }

    pub(super) fn involves(self, slots: &[i32]) -> bool {
        slots.contains(&self.actor.player.slot)
    }

    pub(super) fn current(self, runtime: &Runtime) -> bool {
        runtime.recipe_mode().is_some() && self.actor.current(runtime)
    }

    fn lethal(receipt: super::recipe_hurt::Receipt, frame: u64) -> Self {
        Self {
            actor: receipt.actor,
            enemy: receipt.enemy,
            entry: Entry::Lethal,
            hit: Some(super::recipe_hurt::HitId::Frame(frame)),
            fire: None,
        }
    }

    fn enemy(self, runtime: &Runtime) -> Option<Participant> {
        self.enemy
            .filter(|_| self.entry != Entry::Interval)
            .filter(|enemy| enemy.current(runtime) && enemies(self.actor.player, enemy.player))
    }

    fn trigger(self, mode: &Mode) -> Option<Trigger<'_>> {
        Some(match self.entry {
            Entry::Hurt => {
                let v = mode.triggers.on_hurt.as_ref()?;
                Trigger {
                    recipe: &v.recipe,
                    cooldown: v.cooldown_seconds,
                    limit: v.uses_per_life.maximum(),
                    chance: Some(v.chance_percent),
                }
            }
            Entry::Lethal => {
                let v = mode.triggers.on_lethal.as_ref()?;
                Trigger {
                    recipe: &v.recipe,
                    cooldown: v.cooldown_seconds,
                    limit: Some(v.uses_per_life.get()),
                    chance: None,
                }
            }
            Entry::Hit => {
                let v = mode.triggers.on_hit.as_ref()?;
                Trigger {
                    recipe: &v.recipe,
                    cooldown: v.cooldown_seconds,
                    limit: v.uses_per_life.maximum(),
                    chance: Some(v.chance_percent),
                }
            }
            Entry::Inspect => {
                let v = mode.triggers.inspect.as_ref()?;
                Trigger {
                    recipe: &v.recipe,
                    cooldown: v.cooldown_seconds,
                    limit: v.uses_per_life.maximum(),
                    chance: None,
                }
            }
            Entry::Fire => {
                let v = mode.triggers.on_fire.as_ref()?;
                Trigger {
                    recipe: &v.recipe,
                    cooldown: v.cooldown_seconds,
                    limit: v.uses_per_life.maximum(),
                    chance: Some(v.chance_percent),
                }
            }
            Entry::Interval => {
                let v = mode.triggers.interval.as_ref()?;
                Trigger {
                    recipe: &v.recipe,
                    cooldown: v.cooldown_seconds,
                    limit: v.uses_per_life.maximum(),
                    chance: None,
                }
            }
        })
    }
}

struct Trigger<'a> {
    recipe: &'a str,
    cooldown: f32,
    limit: Option<u32>,
    chance: Option<u8>,
}

#[derive(Default)]
struct Quota {
    used: u32,
    ready_at: Option<f32>,
}

impl Quota {
    fn allows(&self, now: f32, limit: Option<u32>) -> bool {
        limit.is_none_or(|limit| self.used < limit) && self.ready_at.is_none_or(|until| now >= until)
    }

    fn spend(&mut self, now: f32, cooldown: f32) {
        self.used = self.used.saturating_add(1);
        self.ready_at = Some(now + cooldown);
    }
}

#[derive(Default)]
struct Life {
    inspect_edge: InspectEdge,
    inspect: Quota,
    hurt: Quota,
    lethal: Quota,
    fire: Quota,
    hit: Quota,
    interval: Quota,
}

impl Life {
    fn quota(&mut self, entry: Entry) -> &mut Quota {
        match entry {
            Entry::Hurt => &mut self.hurt,
            Entry::Lethal => &mut self.lethal,
            Entry::Inspect => &mut self.inspect,
            Entry::Fire => &mut self.fire,
            Entry::Hit => &mut self.hit,
            Entry::Interval => &mut self.interval,
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    lives: HashMap<i32, (Participant, Life)>,
    active: Option<TriggerContext>,
    interval_due: Option<f32>,
}

impl State {
    fn life(&mut self, player: Participant) -> &mut Life {
        let entry = self.lives.entry(player.player.slot).or_insert_with(|| (player, Life::default()));
        if entry.0 != player {
            *entry = (player, Life::default());
        }
        &mut entry.1
    }

    pub(super) fn forget(&mut self, slot: i32) {
        self.lives.remove(&slot);
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(super) fn is_clean(&self) -> bool {
        self.lives.is_empty() && self.active.is_none() && self.interval_due.is_none()
    }
}

pub(super) fn inspect_capability(reasons: &mut Vec<String>) -> bool {
    let mut probe = super::chrono::stasis::inspect_probe();
    probe.include(crate::game::bot_takeover_probe());
    crate::capability::imports!(probe; __s2sdk_GetClientActiveWeapon, __s2sdk_GetEntityOwner, __s2sdk_GetEntityClassname);
    probe.record("recipe_inspect", reasons)
}

pub(super) fn transfer_capability(reasons: &mut Vec<String>) -> bool {
    let mut probe = spatial_transfer::behind_probe();
    probe.include(crate::game::bot_takeover_probe());
    crate::capability::imports!(probe; __s2sdk_GetClientAbsVelocity, __s2sdk_GetEntityMoveType);
    probe.record("spatial_transfer", reasons)
}

pub(super) fn movement_hold_capability(reasons: &mut Vec<String>) -> bool {
    let mut probe = crate::game::bot_takeover_probe();
    crate::capability::imports!(probe; __s2sdk_GetEntityMoveType, __s2sdk_SetEntityMoveType, __s2sdk_GetEntSchema2);
    probe.schema("CBaseEntity", "m_fFlags");
    probe.record("target_movement_hold", reasons)
}

pub(super) fn view_turn_capability(reasons: &mut Vec<String>) -> bool {
    let mut probe = crate::capability::Probe::default();
    crate::capability::imports!(probe; __s2sdk_GetClientEyeAngles);
    probe.require(
        unsafe { std::ptr::addr_of!(imomoe_native_base::__imomoe_native_base_SnapPlayerViewAngles).read() }.is_some(),
        "native:SnapPlayerViewAngles",
    );
    probe.record("view_turn", reasons)
}

fn matches_inspect(with: InspectWeapon, classname: &str, zeus_switch: bool, c4_suicide: bool) -> bool {
    match classname {
        "weapon_taser" if zeus_switch => false,
        "weapon_c4" if c4_suicide => false,
        _ => with == InspectWeapon::AnyWeapon || crate::effects::equipment::is_knife_classname(classname),
    }
}

impl Runtime {
    pub(super) fn hud_recipes(&self, actor: Participant, now: f32, hud: &mut super::hud::HudSnapshot) {
        let Some((owner, life)) = self.recipes.lives.get(&actor.player.slot).filter(|(owner, _)| *owner == actor) else {
            return;
        };
        let Some(mode) = self.recipe_mode() else { return };
        for (entry, quota, key) in [
            (Entry::Inspect, &life.inspect, "hud.cooldown.inspect"),
            (Entry::Hurt, &life.hurt, "hud.cooldown.hurt"),
            (Entry::Lethal, &life.lethal, "hud.cooldown.lethal"),
            (Entry::Fire, &life.fire, "hud.cooldown.fire"),
            (Entry::Hit, &life.hit, "hud.cooldown.hit"),
            (Entry::Interval, &life.interval, "hud.cooldown.interval"),
        ] {
            let context = TriggerContext {
                actor: *owner,
                enemy: None,
                entry,
                hit: None,
                fire: None,
            };
            if context.trigger(mode).is_some_and(|v| v.limit.is_none_or(|limit| quota.used < limit)) {
                hud.until(key, quota.ready_at, now);
            }
        }
    }

    pub(crate) fn recipe_mode(&self) -> Option<&Mode> {
        (self.classic_enabled() && self.controller.phase() == Phase::Running)
            .then(|| self.controller.current_mode())
            .flatten()
    }

    pub(super) fn refresh_recipe_capabilities(&mut self) {
        let Some(config) = self.controller.pending_config().or(self.controller.config()) else {
            return;
        };
        let modes = || config.modes.iter().filter(|mode| mode.enabled);
        let caps = self.faults.capabilities();
        let inspect = !caps.recipe_inspect && modes().any(|mode| mode.triggers.inspect.is_some()) && inspect_capability(&mut Vec::new());
        let aim = !caps.recipe_inspect_target
            && modes().any(Mode::recipe_inspect_needs_enemy)
            && spatial_transfer::probe().record("recipe_inspect_target", &mut Vec::new());
        let behind = !caps.spatial_transfer
            && modes().any(|mode| mode.recipe_abilities().any(|step| matches!(step, AbilityStep::Transfer(_))))
            && transfer_capability(&mut Vec::new());
        let attack = self.faults.awaiting_target_attack_support()
            && modes().any(|mode| mode.uses_target_attack_hold() || mode.uses_target_chicken() || mode.uses_launcher_ice())
            && super::target_attack_probe().record("target_attack_hold", &mut Vec::new());
        if inspect || aim || behind || attack {
            self.faults.enable_recipe_capabilities(inspect, aim, behind);
            if attack {
                self.faults.enable_target_attack_hold();
            }
            self.capability_reasons.retain(|reason| {
                !(inspect && reason.starts_with("recipe_inspect:")
                    || aim && reason.starts_with("recipe_inspect_target:")
                    || behind && reason.starts_with("spatial_transfer:")
                    || attack && reason.starts_with("target_attack_hold:"))
            });
            self.publish_capabilities();
        }
    }

    pub(super) fn update_recipes(&mut self, now: f32, tick: i32, actions: &mut Vec<EngineAction>) {
        self.record_rewind_history(now, tick);
        let caps = self.controller.capabilities();
        // Settle the shot's own recipe before hit reactions can move either player.
        let fires = self.take_fire_recipes(tick);
        if caps.recipe_on_fire {
            actions.extend(fires.into_iter().filter(|fire| fire.actor.current(self)).map(|fire| {
                EngineAction::Recipe(TriggerContext {
                    actor: fire.actor,
                    enemy: None,
                    entry: Entry::Fire,
                    hit: None,
                    fire: Some(fire),
                })
            }));
        }
        let hurt = self.recipe_hurt.ready(tick);
        if caps.recipe_on_hurt {
            actions.extend(
                hurt.into_iter()
                    .flat_map(TriggerContext::damage)
                    .filter(|context| context.actor.current(self))
                    .map(EngineAction::Recipe),
            );
        }
        if let Some(context) = self.update_interval(now) {
            actions.push(EngineAction::Recipe(context));
        }
        let Some(mode) = self.recipe_mode() else { return };
        let Some(trigger) = mode.triggers.inspect.as_ref().filter(|_| caps.recipe_inspect) else {
            return;
        };
        let (with, switches, suicide) = (trigger.with, mode.weapon_mode_switch, mode.suicide);
        let needs_enemy = mode.recipe_inspect_needs_enemy() && caps.recipe_inspect_target;
        for slot in 0..s2sdk::GetMaxClients() {
            let Some(actor) = Participant::resolve(self, slot) else { continue };
            let raw = imomoe_native_base::GetLookAtWeaponButtonState(actor.player.pawn_handle);
            if !matches!(raw, 0 | 1) || !self.recipes.life(actor).inspect_edge.update(raw == 1) {
                continue;
            }
            let weapon = s2sdk::GetClientActiveWeapon(slot);
            if !s2sdk::IsValidEntHandle(weapon)
                || s2sdk::GetEntityOwner(weapon) != actor.player.pawn_handle
                || !matches_inspect(with, s2sdk::GetEntityClassname(weapon).as_str(), switches, suicide)
            {
                continue;
            }
            let enemy = needs_enemy
                .then(|| spatial_transfer::inspected_player(actor.player))
                .flatten()
                .and_then(LivePlayer::resolve_pawn_owner)
                .and_then(|player| Participant::capture(self, player));
            actions.push(EngineAction::Recipe(TriggerContext {
                actor,
                enemy,
                entry: Entry::Inspect,
                hit: None,
                fire: None,
            }));
        }
    }

    fn update_interval(&mut self, now: f32) -> Option<TriggerContext> {
        let Some(interval) = self.recipe_mode().and_then(|mode| mode.triggers.interval.as_ref()) else {
            self.recipes.interval_due = None;
            return None;
        };
        let (interval_seconds, relation, limit) = (interval.interval_seconds, interval.team_relation, interval.uses_per_life.maximum());
        let due = self.recipes.interval_due.get_or_insert(now + interval_seconds);
        if now < *due {
            return None;
        }
        *due = now + interval_seconds;
        let mut players: Vec<_> = (0..s2sdk::GetMaxClients())
            .filter_map(|slot| Participant::resolve(self, slot))
            .filter(|player| matches!(s2sdk::GetClientTeam(player.player.slot) as i32, 2 | 3) && can_move(self, *player) && !defusing(player.player))
            .collect();
        players.shuffle(&mut self.rng);
        for &actor in &players {
            if !self.recipes.life(actor).quota(Entry::Interval).allows(now, limit) {
                continue;
            }
            let matches_relation = |target: Participant| match relation {
                TeamRelation::Any => true,
                TeamRelation::Ally => !enemies(actor.player, target.player),
                TeamRelation::Enemy => enemies(actor.player, target.player),
            };
            if let Some(enemy) = players.iter().copied().find(|&target| target != actor && matches_relation(target)) {
                return Some(TriggerContext {
                    actor,
                    enemy: Some(enemy),
                    entry: Entry::Interval,
                    hit: None,
                    fire: None,
                });
            }
        }
        None
    }

    fn recipe_effect(&self, player: Participant) -> Option<&Effect> {
        self.effects
            .get(&player.player.slot)
            .filter(|effect| effect.identity == player.task.player && effect.round == player.task.round && !effect.has_pending_loadout())
    }
}

#[derive(Clone, Copy)]
enum Step {
    Rewind {
        frame: TemporalFrame,
        leave_chicken: bool,
    },
    Transfer {
        at: Vec3,
        anchor: Option<Participant>,
        grounded: bool,
    },
    Swap(Participant),
    Hold(Participant, Hold),
    ArmKnifeStrike(Participant, f32),
    Chicken(Participant, f32),
    WorldChicken {
        anchor: Participant,
        at: Vec3,
        config: funrounds_core::WorldChicken,
    },
    TeamConversion(Participant, f32),
    Invisibility(f32),
    BodyScale(funrounds_core::BodyScale),
    ViewTurn([Option<Participant>; 2], ViewTurn),
}

struct PreparedBranch {
    id: String,
    weight: u8,
    steps: Vec<Step>,
    leases: Vec<Lease>,
}

pub(crate) struct PreparedLethal {
    context: TriggerContext,
    branch: PreparedBranch,
}

impl PreparedLethal {
    pub(super) fn current(&self, runtime: &Runtime) -> bool {
        self.context.current(runtime)
    }
}

fn interruptible_handoff(lease: Lease, incumbent: Option<Mechanism>) -> bool {
    lease.resource == Resource::Movement
        && matches!(lease.owner, Mechanism::TemporalRewind | Mechanism::SpatialTransfer)
        && matches!(incumbent, Some(Mechanism::WallHang | Mechanism::Grapple))
}

fn prepare_branch(runtime: &Runtime, context: TriggerContext, mode: &Mode, branch: &RecipeBranch, now: f32, angle: f32) -> Option<PreparedBranch> {
    let actor = context.actor;
    let enemy = context.enemy(runtime);
    let caps = runtime.controller.capabilities();
    let mut steps = Vec::new();
    let mut leases = Vec::new();
    let uses_chicken = branch
        .steps
        .iter()
        .any(|step| matches!(step, funrounds_core::RecipeStep::TemporaryChicken { .. }));
    let mut reserve = |p: Participant, resource, owner| -> Option<()> {
        let lease = Lease {
            task: p.task,
            resource,
            owner,
        };
        let incumbent = runtime.recipe_effect(p)?.recipe_resource_owner(resource);
        if incumbent.is_some() && !interruptible_handoff(lease, incumbent) {
            return None;
        }
        if !leases.contains(&lease) {
            leases.push(lease);
        }
        Some(())
    };
    if context.entry == Entry::Inspect {
        reserve(actor, Resource::InputKey(InputKey::Inspect), Mechanism::RecipeInspect)?;
    }
    for &step in &branch.steps {
        steps.push(match step.resolve(mode)? {
            AbilityStep::Rewind(config) => {
                if !caps.temporal_rewind || (config.leave_chicken && !caps.leave_chicken) || !can_move(runtime, actor) {
                    return None;
                }
                let frame = runtime.rewind.frame(actor, now, config)?;
                if !spatial_transfer::historical_destination_clear(actor.player, Vec3::from(frame.origin)).ok()? {
                    return None;
                }
                reserve(actor, Resource::Movement, Mechanism::TemporalRewind)?;
                Step::Rewind {
                    frame,
                    leave_chicken: config.leave_chicken,
                }
            }
            AbilityStep::Transfer(Route::Swap) => {
                let enemy = enemy?;
                if !caps.spatial_transfer {
                    return None;
                }
                for p in [actor, enemy] {
                    if !can_move(runtime, p) || !runtime.recipe_effect(p)?.recipe_resource_free(Resource::Movement) {
                        return None;
                    }
                    reserve(p, Resource::Movement, Mechanism::SpatialTransfer)?;
                }
                Step::Swap(enemy)
            }
            AbilityStep::Transfer(route) => {
                if !caps.spatial_transfer || !can_move(runtime, actor) {
                    return None;
                }
                if !matches!(route, Route::BehindTarget) && defusing(actor.player) {
                    return None;
                }
                let (at, anchor, grounded) = match route {
                    Route::BehindTarget => {
                        let anchor = enemy?;
                        (spatial_transfer::behind_player(actor.player, anchor.player)?, Some(anchor), false)
                    }
                    Route::BulletImpact(config) => {
                        let fire = context.fire?;
                        let at = spatial_transfer::bullet_landing(actor.player, fire.origin, fire.eye, fire.impact?, config)
                            .inspect_err(|reason| {
                                if runtime.diagnostics() {
                                    crate::logging::emit!(Debug, "recipe", "recipe impact fire={} rejected={reason}", fire.serial);
                                }
                            })
                            .ok()?;
                        (at, None, true)
                    }
                    Route::NearOrigin(config) => {
                        let origin = context
                            .fire
                            .map_or_else(|| s2sdk::GetEntityAbsOrigin(actor.player.pawn_handle), |fire| fire.origin);
                        (
                            spatial_transfer::ring_landing(actor.player, actor.player, origin, config, angle)?,
                            None,
                            true,
                        )
                    }
                    Route::NearPlayer(config, target) => {
                        let anchor = match target {
                            SpatialTarget::Enemy => enemy?,
                            SpatialTarget::Other => context.enemy.filter(|p| context.entry == Entry::Interval && p.current(runtime))?,
                            SpatialTarget::Actor => return None,
                        };
                        let origin = s2sdk::GetEntityAbsOrigin(anchor.player.pawn_handle);
                        (
                            spatial_transfer::ring_landing(actor.player, anchor.player, origin, config, angle)?,
                            Some(anchor),
                            true,
                        )
                    }
                    Route::Swap => unreachable!("swap is prepared separately"),
                };
                if grounded && near(at, s2sdk::GetEntityAbsOrigin(actor.player.pawn_handle)) {
                    return None;
                }
                reserve(actor, Resource::Movement, Mechanism::SpatialTransfer)?;
                Step::Transfer { at, anchor, grounded }
            }
            AbilityStep::Hold(hold) => {
                let enemy = enemy?;
                if hold.movement {
                    if !caps.target_movement_hold || !can_move(runtime, enemy) {
                        return None;
                    }
                    reserve(
                        enemy,
                        Resource::Movement,
                        if uses_chicken {
                            Mechanism::ChickenPose
                        } else {
                            Mechanism::TargetMovementHold
                        },
                    )?;
                }
                if hold.fire {
                    if !caps.target_attack_hold || !can_gate_fire(runtime, enemy) {
                        return None;
                    }
                    reserve(
                        enemy,
                        Resource::FireGate,
                        if uses_chicken {
                            Mechanism::ChickenPose
                        } else {
                            Mechanism::TargetAttackHold
                        },
                    )?;
                }
                Step::Hold(enemy, hold)
            }
            AbilityStep::ArmKnifeStrike(seconds) => {
                if !runtime.can_arm_knife_strike(actor.player) {
                    return None;
                }
                Step::ArmKnifeStrike(enemy?, seconds)
            }
            AbilityStep::Chicken(seconds) => {
                let enemy = enemy?;
                if !caps.chicken_pose
                    || !caps.target_attack_hold
                    || !can_move(runtime, enemy)
                    || !can_gate_fire(runtime, enemy)
                    || !runtime.recipe_effect(enemy)?.can_become_timed_chicken(mode)
                {
                    return None;
                }
                for resource in [Resource::Camera, Resource::Movement, Resource::RenderTransmit, Resource::FireGate] {
                    reserve(enemy, resource, Mechanism::ChickenPose)?;
                }
                Step::Chicken(enemy, seconds)
            }
            AbilityStep::WorldChicken(config) => {
                let anchor = enemy?;
                if !caps.leave_chicken {
                    return None;
                }
                let at = leave_chicken::nearby(&runtime.leave_chicken, anchor.player, config, angle)?;
                Step::WorldChicken { anchor, at, config }
            }
            AbilityStep::BodyScale(config) => {
                if !caps.model_scale || !runtime.public_properties.can_scale_body(actor.player.pawn_handle) {
                    return None;
                }
                Step::BodyScale(config)
            }
            AbilityStep::ViewTurn(config, target) => {
                if !caps.view_turn {
                    return None;
                }
                let targets = match target {
                    ViewTurnTarget::Actor => [Some(actor), None],
                    ViewTurnTarget::Enemy => [Some(enemy?), None],
                    ViewTurnTarget::Both => [Some(actor), Some(enemy?)],
                };
                for p in targets.into_iter().flatten() {
                    reserve(p, Resource::Camera, Mechanism::ViewTurn)?;
                }
                Step::ViewTurn(targets, config)
            }
            AbilityStep::TeamConversion(seconds) => {
                let enemy = enemy?;
                if !runtime.can_convert_for_recipe(actor.player, enemy.player, seconds) {
                    return None;
                }
                Step::TeamConversion(enemy, seconds)
            }
            AbilityStep::Invisibility(seconds) => {
                if !caps.translucent {
                    return None;
                }
                reserve(actor, Resource::RenderTransmit, Mechanism::VisualInvisibility)?;
                Step::Invisibility(seconds)
            }
        });
    }
    Some(PreparedBranch {
        id: branch.id.clone(),
        weight: branch.weight,
        steps,
        leases,
    })
}

fn can_move(runtime: &Runtime, player: Participant) -> bool {
    runtime.recipe_effect(player).is_some_and(Effect::can_hold_movement)
        && !runtime.stasis_targets(player.task, player.player)
        && !runtime.chrono.owns_freeze(player.task, player.player)
        && !runtime.suicides.active(player.player)
}

fn defusing(player: LivePlayer) -> bool {
    let pawn = s2sdk::EntHandleToEntPointer(player.pawn_handle);
    pawn != 0
        && s2sdk::GetEntSchema2(
            pawn,
            &plugify::Str::from_str("CCSPlayerPawn"),
            &plugify::Str::from_str("m_bIsDefusing"),
            0,
        ) != 0
}

fn can_gate_fire(runtime: &Runtime, player: Participant) -> bool {
    !runtime.chrono.owns_fire_gate(player.task)
}

struct BranchChoice<'a> {
    id: &'a str,
    weight: u8,
}

// The selector receives only legal choices; it does not reserve or write player state.
fn choose(candidates: Vec<PreparedBranch>, select: impl FnOnce(&[BranchChoice<'_>]) -> Option<usize>) -> Option<PreparedBranch> {
    if candidates.is_empty() {
        return None;
    }
    let options = candidates
        .iter()
        .map(|branch| BranchChoice {
            id: &branch.id,
            weight: branch.weight,
        })
        .collect::<Vec<_>>();
    let index = select(&options)?;
    candidates.into_iter().nth(index)
}

fn weighted(choices: &[BranchChoice<'_>], draw: impl FnOnce(u64) -> u64) -> Option<usize> {
    let total = choices.iter().map(|choice| u64::from(choice.weight)).sum();
    let mut bucket = draw(total);
    choices.iter().position(|choice| {
        let weight = u64::from(choice.weight);
        let selected = bucket < weight;
        bucket = bucket.saturating_sub(weight);
        selected
    })
}

fn runtime<T>(f: impl FnOnce(&mut Runtime) -> T) -> Option<T> {
    RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut().map(f)
}

fn active(runtime: &Runtime, context: TriggerContext) -> bool {
    callbacks_active() && runtime.on_game_thread() && runtime.recipes.active == Some(context) && context.current(runtime)
}

impl Runtime {
    fn reserve_recipe(&mut self, branch: &PreparedBranch) -> bool {
        for (index, &lease) in branch.leases.iter().enumerate() {
            if !self.effects.get_mut(&lease.task.player.slot).is_some_and(|effect| {
                // The execution slot holds the request while the incumbent
                // remains intact until the final destination check.
                interruptible_handoff(lease, effect.recipe_resource_owner(lease.resource)) || effect.claim_recipe_resource(lease)
            }) {
                for lease in &branch.leases[..index] {
                    self.release_recipe_lease(*lease);
                }
                return false;
            }
        }
        true
    }

    fn release_recipe_lease(&mut self, lease: Lease) {
        if let Some(effect) = self
            .effects
            .get_mut(&lease.task.player.slot)
            .filter(|e| e.identity == lease.task.player && e.round == lease.task.round)
        {
            effect.release_recipe_resource(lease);
        }
    }

    fn prepare_recipe(&mut self, context: TriggerContext) -> Option<(PreparedBranch, f32)> {
        if self.recipes.active.is_some() {
            return None;
        }
        let now = s2sdk::GetGameTime();
        let Trigger { limit, .. } = context.trigger(self.recipe_mode()?)?;
        if !self.recipes.life(context.actor).quota(context.entry).allows(now, limit) {
            return None;
        }
        let mode = self.recipe_mode()?;
        let angle = if mode.world_chicken.is_some() || matches!(mode.spatial_transfer, Some(funrounds_core::SpatialTransfer::Routes { .. })) {
            self.rng.random_range(0.0..std::f32::consts::TAU)
        } else {
            0.0
        };
        let mode = self.recipe_mode()?;
        let trigger = context.trigger(mode)?;
        let candidates = mode.recipes[trigger.recipe]
            .iter()
            .filter_map(|branch| prepare_branch(self, context, mode, branch, now, angle))
            .collect::<Vec<_>>();
        let (chance, cooldown) = (trigger.chance, trigger.cooldown);
        if candidates.is_empty() {
            if context.entry == Entry::Inspect {
                self.say(context.actor.player.slot, "recipe.unavailable", &[]);
            }
            if let Some(fire) = context.fire.filter(|_| self.diagnostics()) {
                crate::logging::emit!(
                    Debug,
                    "recipe",
                    "recipe unavailable entry=Fire slot={} fire={} impact={:?}",
                    fire.actor.player.slot,
                    fire.serial,
                    fire.impact
                );
            }
            return None;
        }
        if let Some(chance) = chance {
            let roll = self.rng.random_range(1..=100);
            if self.diagnostics() {
                if let Some(fire) = context.fire {
                    crate::logging::emit!(
                        Debug,
                        "recipe",
                        "recipe fire slot={} fire={} weapon={} roll={roll} threshold={chance}",
                        fire.actor.player.slot,
                        fire.serial,
                        fire.weapon
                    );
                } else if context.entry == Entry::Hurt {
                    crate::logging::emit!(
                        Debug,
                        "recipe",
                        "recipe hurt slot={} hit={:?} roll={roll} threshold={chance}",
                        context.actor.player.slot,
                        context.hit
                    );
                } else {
                    crate::logging::emit!(
                        Debug,
                        "recipe",
                        "recipe hit slot={} hit={:?} roll={roll} threshold={chance}",
                        context.actor.player.slot,
                        context.hit
                    );
                }
            }
            if roll > chance {
                return None;
            }
        }
        let branch = choose(candidates, |choices| {
            let index = weighted(choices, |total| self.rng.random_range(0..total))?;
            if self.diagnostics() {
                crate::logging::emit!(
                    Debug,
                    "recipe",
                    "recipe selected entry={:?} slot={} branch={}",
                    context.entry,
                    context.actor.player.slot,
                    choices[index].id
                );
            }
            Some(index)
        })?;
        self.reserve_recipe(&branch).then_some((branch, cooldown))
    }

    pub(super) fn rescue_with_recipe(&mut self, receipt: super::recipe_hurt::Receipt, frame: u64) {
        let actor = receipt.actor;
        let context = TriggerContext::lethal(receipt, frame);
        let Some((branch, cooldown)) = self.prepare_recipe(context) else {
            return;
        };
        // Health is already committed; the engine has not committed death yet.
        // Only the HP write belongs on this stack. Recipe effects can fire events.
        s2sdk::SetClientHealth(actor.player.slot, 1);
        if s2sdk::GetClientHealth(actor.player.slot) != 1 {
            for &lease in &branch.leases {
                self.release_recipe_lease(lease);
            }
            crate::logging::emit!(
                Warn,
                "recipe",
                "recipe lethal rescue write failed slot={} pawn={} frame={frame}",
                actor.player.slot,
                actor.player.pawn_handle
            );
            return;
        }
        self.recipes.life(actor).quota(Entry::Lethal).spend(s2sdk::GetGameTime(), cooldown);
        if self.diagnostics() {
            crate::logging::emit!(
                Debug,
                "recipe",
                "recipe lethal rescued slot={} pawn={} frame={frame} hp=1",
                actor.player.slot,
                actor.player.pawn_handle
            );
        }
        self.engine_actions.push(EngineAction::LethalRecipe(PreparedLethal { context, branch }));
    }
}

fn with_effect<T>(
    participant: Participant,
    context: TriggerContext,
    rollback: bool,
    f: impl FnOnce(&mut Effect, &Mode, &dyn Fn() -> bool) -> Result<T, Fault>,
) -> Result<T, Fault> {
    let action = EngineAction::Presentation(participant.task, participant.player);
    let ready = |r: &Runtime| participant.current(r) && (rollback || active(r, context));
    let prepared = runtime(|r| if ready(r) { r.take_equipment_effect(&action) } else { Ok(None) })
        .transpose()
        .map_err(|error| error.into_fault(participant.task.player))?
        .flatten()
        .ok_or_else(|| Fault::cancelled("recipe participant unavailable"))?;
    let super::PreparedEquipmentEffect {
        map_epoch, mut effect, mode, ..
    } = prepared;
    let result = catch_unwind(AssertUnwindSafe(|| f(&mut effect, &mode, &|| runtime(|r| ready(r)).unwrap_or(false))))
        .unwrap_or_else(|_| Err(Fault::cancelled("recipe player effect failed")));
    let _ = runtime(|r| r.finish_equipment_effect(map_epoch, &action, effect, Ok(Ok(()))));
    result
}

#[derive(Clone, Copy)]
struct Motion {
    origin: Vec3,
    velocity: Vec3,
}

impl Motion {
    fn read(player: LivePlayer) -> Self {
        Self {
            origin: s2sdk::GetClientAbsOrigin(player.slot),
            velocity: s2sdk::GetClientAbsVelocity(player.slot),
        }
    }
}

struct Relocation {
    before: Motion,
    written: Motion,
    health: Option<(i32, i32)>,
    leave_chicken: bool,
}

fn near(a: Vec3, b: Vec3) -> bool {
    // Engine readback tolerance in world units, not a balance parameter.
    let a: [f32; 3] = a.into();
    let b: [f32; 3] = b.into();
    a.into_iter().zip(b).all(|(a, b)| (a - b).abs() <= 1.0)
}

fn move_player(
    context: TriggerContext,
    destination: Vec3,
    rewind: Option<TemporalFrame>,
    leave_chicken: bool,
    grounded: bool,
    receipt: &mut Option<Relocation>,
) -> Result<(), Fault> {
    let player = context.actor.player;
    let clear = if rewind.is_some() {
        spatial_transfer::historical_destination_clear(player, destination).unwrap_or(false)
    } else if grounded {
        !defusing(player) && spatial_transfer::still_grounded(player, destination)
    } else {
        context
            .enemy
            .is_some_and(|enemy| spatial_transfer::behind_player(player, enemy.player).is_some_and(|at| near(at, destination)))
    };
    let current = || runtime(|r| active(r, context)).unwrap_or(false);
    if !clear || !current() {
        return Err(Fault::cancelled("recipe destination no longer available"));
    }
    let lease = Lease {
        task: context.actor.task,
        resource: Resource::Movement,
        owner: if rewind.is_some() {
            Mechanism::TemporalRewind
        } else {
            Mechanism::SpatialTransfer
        },
    };
    runtime(|r| -> Result<(), Fault> {
        let incumbent = r.recipe_effect(context.actor).and_then(|e| e.recipe_resource_owner(Resource::Movement));
        if interruptible_handoff(lease, incumbent) {
            r.interrupt_movement_for_impulse(player)?;
            if !r.effects.get_mut(&player.slot).is_some_and(|effect| effect.claim_recipe_resource(lease)) {
                return Err(Fault::cancelled("unable to claim released movement resource"));
            }
        } else if incumbent != Some(lease.owner) {
            return Err(Fault::cancelled("recipe movement lease changed"));
        }
        Ok(())
    })
    .ok_or_else(|| Fault::cancelled("runtime unavailable before teleport"))??;
    let before = Motion::read(player);
    let unchanged = Vec3::from([f32::NAN; 3]);
    let velocity = rewind.map_or(unchanged, |frame| Vec3::from(frame.velocity));
    s2sdk::TeleportEntity(player.pawn_handle, &destination, &unchanged, &velocity);
    if !current() {
        return Err(Fault::cancelled("recipe life changed during teleport"));
    }
    let written = Motion::read(player);
    let moved = near(written.origin, destination) && rewind.is_none_or(|_| near(written.velocity, velocity));
    let mut relocation = Relocation {
        before,
        written,
        health: None,
        leave_chicken,
    };
    let outcome = (|| {
        if (moved || !near(written.origin, before.origin) || !near(written.velocity, before.velocity))
            && let Some(Err(error)) = runtime(|r| r.interrupt_movement_for_impulse(player))
        {
            return Err(error);
        }
        if moved && current() {
            let hp_before_heal = s2sdk::GetClientHealth(player.slot);
            if let Some(hp) = rewind.and_then(|frame| frame.heal_target(hp_before_heal)) {
                s2sdk::SetClientHealth(player.slot, hp);
                if !current() || s2sdk::GetClientHealth(player.slot) != hp {
                    return Err(Fault::cancelled("rewind health readback failed"));
                }
                relocation.health = Some((hp_before_heal, hp));
            }
        }
        Ok(())
    })();
    *receipt = Some(relocation);
    outcome?;
    if !moved {
        return Err(Fault::cancelled("recipe movement readback failed"));
    }
    Ok(())
}

fn rollback_move(actor: Participant, receipt: Relocation) {
    let current = || runtime(|r| actor.current(r)).unwrap_or(false);
    if !current() {
        return;
    }
    let now = Motion::read(actor.player);
    if near(now.origin, receipt.written.origin)
        && near(now.velocity, receipt.written.velocity)
        && (!near(now.origin, receipt.before.origin) || !near(now.velocity, receipt.before.velocity))
        && spatial_transfer::historical_destination_clear(actor.player, receipt.before.origin).unwrap_or(false)
    {
        s2sdk::TeleportEntity(
            actor.player.pawn_handle,
            &receipt.before.origin,
            &Vec3::from([f32::NAN; 3]),
            &receipt.before.velocity,
        );
    }
    if let Some((before, written)) = receipt.health
        && current()
        && s2sdk::GetClientHealth(actor.player.slot) == written
    {
        s2sdk::SetClientHealth(actor.player.slot, before);
    }
}

fn switch_team(work: team_conversion::Switch) {
    team_conversion::switch_team(work);
    runtime(|r| r.finish_team_switch(work));
}

fn apply_step(context: TriggerContext, step: Step, moved: &mut Option<Relocation>, chicken: &mut Option<i32>) -> Result<(), Fault> {
    let actor = context.actor;
    let stale = || Fault::cancelled("recipe participant changed");
    let now = s2sdk::GetGameTime();
    let valid = runtime(|r| {
        active(r, context)
            && match step {
                Step::Hold(p, _)
                | Step::ArmKnifeStrike(p, _)
                | Step::Chicken(p, _)
                | Step::TeamConversion(p, _)
                | Step::Swap(p)
                | Step::Transfer { anchor: Some(p), .. }
                | Step::WorldChicken { anchor: p, .. } => p.current(r),
                Step::ViewTurn(targets, _) => targets.into_iter().flatten().all(|p| p.current(r)),
                _ => true,
            }
    })
    .unwrap_or(false);
    if !valid {
        return Err(stale());
    }
    match step {
        Step::Rewind { frame, leave_chicken } => move_player(context, Vec3::from(frame.origin), Some(frame), leave_chicken, false, moved),
        Step::Transfer { at, grounded, .. } => move_player(context, at, None, false, grounded, moved),
        Step::Swap(enemy) => {
            let first = actor.player.pawn_handle;
            let second = enemy.player.pawn_handle;
            let first_origin = s2sdk::GetEntityAbsOrigin(first);
            let second_origin = s2sdk::GetEntityAbsOrigin(second);
            let unchanged = Vec3::from([f32::NAN; 3]);
            s2sdk::TeleportEntity(second, &first_origin, &unchanged, &unchanged);
            s2sdk::TeleportEntity(first, &second_origin, &unchanged, &unchanged);
            Ok(())
        }
        Step::Hold(enemy, hold) => with_effect(enemy, context, false, |effect, mode, _| {
            let until = now + hold.duration_seconds;
            if hold.movement && !effect.grant_movement_hold(until)? {
                return Err(stale());
            }
            if hold.fire {
                effect.grant_attack_hold(until, mode.no_scope);
            }
            Ok(())
        }),
        Step::Chicken(enemy, duration) => with_effect(enemy, context, false, |effect, mode, current| {
            let until = now + duration;
            if !effect.request_timed_chicken(until) {
                return Err(stale());
            }
            effect.update_presentation(mode, current)?;
            if !effect.is_chicken() {
                return Err(Fault::cancelled("chicken presentation was not applied"));
            }
            effect.grant_attack_hold(until, mode.no_scope);
            Ok(())
        }),
        Step::WorldChicken { anchor, at, config } => {
            *chicken =
                Some(leave_chicken::spawn_near(anchor.player, at, config, |rt| active(rt, context) && anchor.current(rt)).map_err(Fault::cancelled)?);
            Ok(())
        }
        Step::ArmKnifeStrike(enemy, seconds) => runtime(|r| r.grant_knife_strike(actor.player, enemy.player, seconds))
            .filter(|armed| *armed)
            .map(|_| ())
            .ok_or_else(stale),
        Step::TeamConversion(enemy, seconds) => {
            let work = runtime(|r| r.prepare_recipe_conversion(actor.player, enemy.player, seconds))
                .flatten()
                .ok_or_else(stale)?;
            switch_team(work);
            runtime(|r| r.recipe_conversion_active(enemy.task))
                .filter(|enabled| *enabled)
                .map(|_| ())
                .ok_or_else(stale)
        }
        Step::BodyScale(config) => runtime(|r| {
            let [low, high] = config.scale;
            let installed = if low == high { low } else { r.rng.random_range(low..=high) };
            r.public_properties.scale_body(actor.task, config, installed, now)
        })
        .filter(|scaled| *scaled)
        .map(|_| ())
        .ok_or_else(|| {
            Fault::cancelled(format!(
                "body scale not applied: slot={} pawn={}",
                actor.player.slot, actor.player.pawn_handle
            ))
        }),
        Step::ViewTurn(targets, config) => {
            let [min, max] = config.yaw_delta_degrees;
            for p in targets.into_iter().flatten() {
                let (delta, diagnostics) = runtime(|r| {
                    let delta = if min == max { min } else { r.rng.random_range(min..=max) };
                    (delta, r.diagnostics())
                })
                .ok_or_else(stale)?;
                let before = s2sdk::GetClientEyeAngles(p.player.slot);
                let yaw = (before.y + delta + 180.0).rem_euclid(360.0) - 180.0;
                let requested = Vec3::from([before.x, yaw, before.z]);
                if !imomoe_native_base::SnapPlayerViewAngles(p.player.pawn_handle, &requested) {
                    return Err(Fault::cancelled(format!(
                        "view turn not issued: slot={} pawn={}",
                        p.player.slot, p.player.pawn_handle
                    )));
                }
                if diagnostics {
                    let after = s2sdk::GetClientEyeAngles(p.player.slot);
                    crate::logging::emit!(
                        Debug,
                        "recipe",
                        "recipe view_turn tick={} slot={} pawn={} delta={delta} before_yaw={} requested_yaw={yaw} immediate_yaw={}",
                        s2sdk::GetGameTickCount(),
                        p.player.slot,
                        p.player.pawn_handle,
                        before.y,
                        after.y
                    );
                }
            }
            Ok(())
        }
        Step::Invisibility(seconds) => with_effect(actor, context, false, |effect, mode, _| {
            effect.grant_visual_hidden_until(now + seconds);
            effect.update_translucent(mode, now, actor.task.round)
        }),
    }
}

fn rollback_step(context: TriggerContext, step: Step, moved: &mut Option<Relocation>, chicken: &mut Option<i32>) -> Result<(), Fault> {
    let actor = context.actor;
    match step {
        Step::WorldChicken { .. } => {
            if let Some(handle) = chicken.take() {
                runtime(|rt| rt.leave_chicken.cancel_timed(handle));
            }
        }
        Step::Rewind { .. } | Step::Transfer { .. } => {
            if let Some(receipt) = moved.take() {
                rollback_move(actor, receipt);
            }
        }
        Step::Swap(_) => {}      // The final step uses two consecutive native teleports, not a rollback protocol.
        Step::ViewTurn(..) => {} // Do not overwrite subsequent client input with old angles.
        Step::Hold(enemy, hold) => with_effect(enemy, context, true, |effect, _, _| {
            let movement = if hold.movement { effect.release_movement_hold() } else { Ok(()) };
            if hold.fire {
                effect.release_recipe_attack();
            }
            movement
        })?,
        Step::Chicken(enemy, _) => with_effect(enemy, context, true, |effect, mode, current| {
            effect.cancel_timed_chicken();
            let presentation = effect.update_presentation(mode, current);
            effect.release_recipe_attack();
            presentation
        })?,
        Step::BodyScale(_) => {
            runtime(|r| r.public_properties.release_body_scale(actor.task.player));
        }
        Step::Invisibility(_) => with_effect(actor, context, true, |effect, mode, _| {
            effect.clear_recipe_invisibility();
            effect.update_translucent(mode, s2sdk::GetGameTime(), actor.task.round)
        })?,
        Step::ArmKnifeStrike(_, _) => {
            runtime(|r| {
                r.knife_strikes.remove(&actor.player.slot);
            });
        }
        Step::TeamConversion(enemy, _) => {
            if let Some(work) = runtime(|r| r.rollback_recipe_conversion(enemy.task)).flatten() {
                switch_team(work);
            }
        }
    }
    Ok(())
}

pub(crate) fn execute(context: TriggerContext) {
    if !callbacks_active() || damage::current_damage_frame_token().is_some_and(|frame| frame != 0) {
        return;
    }
    let Some((branch, cooldown)) = runtime(|r| {
        if !context.current(r) {
            return None;
        }
        let prepared = r.prepare_recipe(context)?;
        r.recipes.active = Some(context);
        Some(prepared)
    })
    .flatten() else {
        return;
    };
    execute_prepared(context, branch, Some(cooldown));
}

pub(crate) fn execute_lethal(PreparedLethal { context, branch }: PreparedLethal) {
    let ready = runtime(|r| {
        if callbacks_active() && r.recipes.active.is_none() && context.current(r) {
            r.recipes.active = Some(context);
            true
        } else {
            for &lease in &branch.leases {
                r.release_recipe_lease(lease);
            }
            false
        }
    });
    if ready == Some(true) {
        execute_prepared(context, branch, None);
    }
}

fn execute_prepared(context: TriggerContext, branch: PreparedBranch, cooldown: Option<f32>) {
    let actor = context.actor;
    let mut moved = None;
    let mut chicken = None;
    let mut applied = Vec::new();
    let mut failure = None;
    if branch.leases.iter().any(|lease| lease.resource == Resource::FireGate) {
        runtime(|r| {
            r.target_attack_callback_attempted = true;
        });
        if !set_target_attack_callback(true) {
            failure = Some(Fault::cancelled("could not register the recipe fire gate"));
        }
    }
    if failure.is_none() {
        for lease in branch.leases.iter().filter(|lease| lease.resource == Resource::FireGate) {
            if let Some(Err(error)) = runtime(|r| r.weapon_charge.release_life(lease.task.player)) {
                failure = Some(error);
                break;
            }
        }
    }
    if failure.is_none() {
        for step in branch.steps.iter().copied() {
            let result = apply_step(context, step, &mut moved, &mut chicken);
            if result.is_ok() || !matches!(step, Step::ArmKnifeStrike(..)) {
                applied.push(step);
            }
            if let Err(error) = result {
                failure = Some(error);
                break;
            }
        }
    }
    let committed = failure.is_none() && runtime(|r| active(r, context)).unwrap_or(false);
    if !committed {
        for step in applied.into_iter().rev() {
            if let Err(error) = rollback_step(context, step, &mut moved, &mut chicken) {
                crate::logging::emit!(Warn, "recipe", "recipe rollback slot={} branch={}: {error}", actor.player.slot, branch.id);
            }
        }
    }
    runtime(|r| {
        if r.recipes.active == Some(context) {
            r.recipes.active = None;
        }
        for &lease in &branch.leases {
            if let Some(effect) = r
                .effects
                .get_mut(&lease.task.player.slot)
                .filter(|e| e.identity == lease.task.player && e.round == lease.task.round)
            {
                effect.finish_recipe_resource(lease);
            }
        }
        if committed && actor.current(r) {
            if let Some(cooldown) = cooldown {
                r.recipes.life(actor).quota(context.entry).spend(s2sdk::GetGameTime(), cooldown);
            }
            if r.diagnostics() {
                crate::logging::emit!(
                    Debug,
                    "recipe",
                    "recipe committed entry={:?} slot={} branch={} hit={:?} fire={:?}",
                    context.entry,
                    actor.player.slot,
                    branch.id,
                    context.hit,
                    context.fire.map(|fire| (fire.serial, fire.weapon))
                );
            }
            r.say(actor.player.slot, "recipe.activated", &[]);
        } else if let Some(error) = failure {
            crate::logging::emit!(Warn, "recipe", "recipe failed slot={} branch={}: {error}", actor.player.slot, branch.id);
        }
    });
    if committed && let Some(receipt) = moved.filter(|m| m.leave_chicken && !near(m.before.origin, m.written.origin)) {
        super::leave_chicken::spawn(actor.task, actor.player, receipt.before.origin);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selector_only_sees_available_branches_and_uses_relative_weights() {
        let branches = || {
            [("a", 3), ("d", 1)]
                .map(|(id, weight)| PreparedBranch {
                    id: id.into(),
                    weight,
                    steps: Vec::new(),
                    leases: Vec::new(),
                })
                .into()
        };
        assert_eq!(
            choose(branches(), |choices| {
                assert_eq!(choices.iter().map(|b| b.id).collect::<Vec<_>>(), ["a", "d"]);
                weighted(choices, |total| {
                    assert_eq!(total, 4);
                    3
                })
            })
            .unwrap()
            .id,
            "d"
        );
        assert!(choose(branches(), |_| None).is_none());
    }

    #[test]
    fn inspect_and_hurt_quotas_are_independent_and_cooldown_is_exclusive() {
        let mut life = Life::default();
        let limit = Some(2);
        life.quota(Entry::Inspect).spend(1.0, 3.0);
        assert!(life.quota(Entry::Hurt).allows(1.0, limit));
        assert!(!life.quota(Entry::Inspect).allows(3.9, limit));
        assert!(life.quota(Entry::Inspect).allows(4.0, limit));
        life.quota(Entry::Inspect).spend(4.0, 0.0);
        assert!(!life.quota(Entry::Inspect).allows(4.0, limit));
    }

    #[test]
    fn a_shared_damage_receipt_produces_both_attempts_and_spends_only_successful_quota() {
        let mut players = funrounds_core::PlayerTracker::default();
        let round = funrounds_core::RoundController::new(None, Default::default()).unwrap().generation();
        let mut participant = |slot, pawn| {
            players.connect(slot);
            let player = players.spawn(slot, 1, pawn).unwrap();
            Participant {
                task: PlayerTask { player, round },
                player: LivePlayer {
                    slot,
                    pawn_handle: pawn as i32,
                    controller_handle: slot + 300,
                },
            }
        };
        let victim = participant(0, 100);
        let attacker = participant(1, 200);
        let receipt = super::super::recipe_hurt::Receipt {
            actor: victim,
            enemy: Some(attacker),
            id: super::super::recipe_hurt::HitId::Shot(42),
            hit: true,
            hurt: true,
            lethal: false,
        };
        let contexts = TriggerContext::damage(receipt).collect::<Vec<_>>();
        assert_eq!((contexts[0].entry, contexts[0].actor), (Entry::Hurt, victim));
        assert_eq!((contexts[1].entry, contexts[1].actor), (Entry::Hit, attacker));
        let mut state = State::default();
        state.life(attacker).quota(Entry::Hit).spend(2.0, 0.0);
        assert!(!state.life(attacker).quota(Entry::Hit).allows(2.0, Some(1)));
        assert!(state.life(attacker).quota(Entry::Hurt).allows(2.0, Some(1)));
        assert!(state.life(victim).quota(Entry::Hurt).allows(2.0, Some(1)));
        assert_eq!(
            TriggerContext::damage(super::super::recipe_hurt::Receipt { hit: false, ..receipt }).count(),
            1
        );
    }

    #[test]
    fn only_relocation_can_handoff_interruptible_movement() {
        let (mut players, round) = (
            funrounds_core::PlayerTracker::default(),
            funrounds_core::RoundController::new(None, Default::default()).unwrap().generation(),
        );
        players.connect(0);
        let lease = Lease {
            task: PlayerTask {
                round,
                player: players.spawn(0, 1, 0x1001).unwrap(),
            },
            resource: Resource::Movement,
            owner: Mechanism::SpatialTransfer,
        };
        for owner in [Mechanism::Grapple, Mechanism::WallHang] {
            assert!(interruptible_handoff(lease, Some(owner)));
            assert!(!interruptible_handoff(
                Lease {
                    owner: Mechanism::TargetMovementHold,
                    ..lease
                },
                Some(owner)
            ));
        }
        for owner in [
            Mechanism::Chrono,
            Mechanism::TemporalStasis,
            Mechanism::TargetMovementHold,
            Mechanism::ChickenPose,
        ] {
            assert!(!interruptible_handoff(lease, Some(owner)));
        }
    }

    #[test]
    fn recipe_inspect_respects_existing_weapon_owners_and_held_buttons() {
        let mut edge = InspectEdge::default();
        assert!(!edge.update(true));
        assert!(!edge.update(false));
        assert!(edge.update(true));
        assert!(!edge.update(true));
        assert!(matches_inspect(InspectWeapon::Knife, "weapon_knife", true, true));
        assert!(!matches_inspect(InspectWeapon::AnyWeapon, "weapon_taser", true, false));
        assert!(!matches_inspect(InspectWeapon::AnyWeapon, "weapon_c4", false, true));
        assert!(matches_inspect(InspectWeapon::AnyWeapon, "weapon_taser", false, false));
    }
}
