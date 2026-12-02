// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

mod carry;
mod discovery;

use super::map_geometry::{GROUND_MASK, trace};
use crate::{game::LivePlayer, s2sdk};
use discovery::BallSource;
use funrounds_core::{FootballGoals, FootballSettings, FootballSite, Mode, PlayerTracker, RoundGeneration};
use plugify::{Any, Arr, Str, Vec3};
use rand::seq::SliceRandom;

const BALL_CLASS: &str = "prop_physics_multiplayer";
pub(crate) const BALL_MODEL: &str = "models/props/de_dust/hr_dust/dust_soccerball/dust_soccer_ball001.vmdl";
const MIN_GROUND_TRACE_DISTANCE: f32 = 512.0;
const KICKOFF_RETRY_TICKS: i32 = 32;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Kickoff {
    position: [f32; 3],
    ignore: Option<i32>,
    anchor: Option<LivePlayer>,
}

impl Kickoff {
    fn fixed(position: [f32; 3], ignore: Option<i32>) -> Self {
        Self {
            position,
            ignore,
            anchor: None,
        }
    }

    fn clear(self) -> bool {
        if let Some(anchor) = self.anchor {
            if LivePlayer::resolve(anchor.slot) != Some(anchor) || s2sdk::GetClientTeam(anchor.slot) != s2sdk::CSTeam::T {
                return false;
            }
            let at = s2sdk::GetEntityAbsOrigin(anchor.pawn_handle);
            if (at.x - self.position[0]).hypot(at.y - self.position[1]) > 64.0 || (at.z - self.position[2]).abs() > 64.0 {
                return false;
            }
        }
        !self
            .ignore
            .is_some_and(|handle| !s2sdk::IsValidEntHandle(handle) || !discovery::has_ball_room(Vec3::from(self.position), handle))
            && players_clear(self.position)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Action {
    Spawn {
        round: RoundGeneration,
        map_epoch: u64,
        kickoff: Kickoff,
    },
    Reset {
        round: RoundGeneration,
        handle: i32,
        kickoff: Kickoff,
    },
    MoveMapBall {
        round: RoundGeneration,
        handle: i32,
        kickoff: Kickoff,
    },
    Carry {
        round: RoundGeneration,
        handle: i32,
        motion: carry::Motion,
    },
    Remove {
        handle: i32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Spawned(i32),
    Abandoned(i32),
    Reset,
    Carried,
    Removed,
    Missing,
    Occupied,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Event {
    Action(Action),
    Goal(i32),
}

#[derive(Clone, Copy)]
struct Retired {
    handle: i32,
    requested: bool,
}

#[derive(Clone, Copy)]
struct BallSample {
    position: [f32; 3],
    velocity: [f32; 3],
    time: f64,
}

impl BallSample {
    fn valid(self) -> bool {
        self.time.is_finite() && self.position.iter().chain(self.velocity.iter()).all(|v| v.is_finite())
    }

    fn follows(self, previous: Self) -> bool {
        let dt = self.time - previous.time;
        if dt <= 0.0 || dt > 0.1 {
            return false;
        }
        [previous.velocity, self.velocity].into_iter().any(|velocity| {
            let delta: [f32; 3] = std::array::from_fn(|axis| self.position[axis] - previous.position[axis]);
            let displacement: [f32; 3] = std::array::from_fn(|axis| velocity[axis] * dt as f32);
            let dot: f32 = delta.into_iter().zip(displacement).map(|(a, b)| a * b).sum();
            dot > 0.0 && (0..3).all(|axis| (delta[axis] - displacement[axis]).abs() <= 4.0)
        })
    }
}

#[derive(Default)]
pub(crate) struct State {
    map_epoch: u64,
    round: Option<RoundGeneration>,
    ball: Option<i32>,
    previous: Option<BallSample>,
    goals_open_at: Option<f64>,
    random_origin: Option<[f32; 3]>,
    carry: carry::State,
    drop_floor: Option<f32>,
    next_kickoff_tick: i32,
    peak: Option<f32>,
    recovering: bool,
    goal_claimed: bool,
    pending: Option<Action>,
    retired: Vec<Retired>,
    layouts: discovery::Layouts,
    round_ball: BallSource,
    next_borrow_lookup: i32,
}

pub(crate) fn capability(reasons: &mut Vec<String>) -> bool {
    let mut probe = crate::capability::Probe::default();
    crate::capability::imports!(probe;
        __s2sdk_GetCurrentMap, __s2sdk_CreateEntityByName, __s2sdk_DispatchSpawn2,
        __s2sdk_IsValidEntHandle, __s2sdk_GetEntityClassname, __s2sdk_RemoveEntity,
        __s2sdk_GetEntityAbsOrigin, __s2sdk_GetEntityAbsVelocity, __s2sdk_TeleportEntity,
        __s2sdk_TraceLine, __s2sdk_GetMaxClients, __s2sdk_IsClientInGame,
        __s2sdk_IsClientAlive, __s2sdk_GetClientAbsOrigin, __s2sdk_TerminateRound,
        __s2sdk_GetFirstActiveEntity, __s2sdk_GetNextActiveEntity, __s2sdk_EntHandleToEntPointer,
        __s2sdk_GetSchemaOffset, __s2sdk_GetEntSchema2, __s2sdk_SetEntSchema2
    );
    probe.include(crate::game::team_score_probe());
    probe.include(crate::suicide::resource_probe());
    probe.schema("CEntityInstance", "m_pEntity");
    probe.schema("CEntityIdentity", "m_flags");
    probe.record("football", reasons)
}

pub(crate) fn precache() {
    s2sdk::Precache(&Str::from_str(BALL_MODEL));
}

#[derive(Clone, Copy)]
pub(super) enum LayoutQuery<'a> {
    Preview,
    Named(&'a str),
    Round,
}

impl State {
    pub(super) fn query_layouts(&mut self, map: &str, modes: &[Mode], query: LayoutQuery<'_>) -> [bool; 3] {
        let mut required = [false; 3];
        for mode in modes {
            if mode.enabled
                && !matches!(query, LayoutQuery::Named(id) if mode.id != id)
                && let Some(settings) = &mode.football
                && settings.field_for_map(map).is_none()
                && let Some(strategy) = settings.auto
            {
                required[strategy.index()] = true;
            }
        }
        if self.layouts.needs_scan(required, !matches!(query, LayoutQuery::Preview)) {
            let ball = self.ball;
            let retired = &self.retired;
            self.layouts.scan(|handle| owns_ball(ball, retired, handle));
        }
        self.layouts.ready()
    }

    pub(crate) fn discovery_status(&self) -> String {
        self.layouts.status()
    }

    /// Observe on the game thread; entity mutation is returned as an action for execution outside the Runtime lock.
    pub(crate) fn update(
        &mut self,
        round: RoundGeneration,
        settings: &FootballSettings,
        map: &str,
        now: f64,
        players: &PlayerTracker,
        rng: &mut impl rand::Rng,
    ) -> Result<Option<Event>, String> {
        let (goals, fixed, source, random) = if let Some(field) = settings.field_for_map(map) {
            (field.goals(), Some(Kickoff::fixed(field.kickoff, None)), BallSource::Owned, false)
        } else if let Some(strategy) = settings.auto
            && let Some(pitch) = self.layouts.pitch(strategy)
        {
            let fixed = pitch.site.map(|site| Kickoff::fixed(site.kickoff, Some(site.trigger)));
            (pitch.goals, fixed, self.layouts.ball_source(), strategy == FootballSite::RandomT)
        } else {
            return Err(format!("no football layout for map {map}"));
        };
        if self.round != Some(round) {
            self.clear_round();
            self.round = Some(round);
            self.round_ball = source;
            self.recovering = true;
        }
        if let Some(action) = self.cleanup_action() {
            return Ok(Some(Event::Action(action)));
        }
        if self.pending.is_some() || !self.retired.is_empty() || self.goal_claimed {
            return Ok(None);
        }
        if matches!(self.round_ball, BallSource::Map(_)) {
            let Some(handle) = self.current_borrowed_ball() else {
                self.carry.ball_lost(now);
                return Ok(None);
            };
            if random && self.recovering {
                let Some(kickoff) = self.random_kickoff(rng) else { return Ok(None) };
                let action = Action::MoveMapBall { round, handle, kickoff };
                self.pending = Some(action);
                return Ok(Some(Event::Action(action)));
            }
            let sample = read_ball(handle, now);
            if !sample.valid() {
                self.carry.ball_lost(now);
            }
            if !self.carry.holding() {
                if self.drop_floor.is_some_and(|floor| sample.position[2] >= floor)
                    && sample.velocity[0].hypot(sample.velocity[1]) <= 1.0
                    && sample.velocity[2] <= 1.0
                {
                    self.previous = Some(sample);
                } else {
                    self.drop_floor = None;
                    if let Some(winner) = self.observe(goals, sample, settings.goal_grace_seconds, true) {
                        return Ok(Some(Event::Goal(winner)));
                    }
                }
            }
            if sample.valid()
                && carry::available()
                && let Some(motion) = self.carry.plan(sample, handle, round, players)
            {
                let action = Action::Carry { round, handle, motion };
                self.pending = Some(action);
                return Ok(Some(Event::Action(action)));
            }
            return Ok(None);
        }
        if let Some(handle) = self.ball {
            if !s2sdk::IsValidEntHandle(handle) {
                self.ball = None;
                self.carry.ball_lost(now);
                self.previous = None;
                self.drop_floor = None;
                self.peak = None;
                self.recovering = true;
            } else if s2sdk::GetEntityClassname(handle).as_str() != BALL_CLASS {
                return Err("owned ball handle no longer identifies a physics ball".into());
            }
        }
        if self.recovering {
            let kickoff = if random { self.random_kickoff(rng) } else { fixed };
            let Some(kickoff) = kickoff.filter(|spot| spot.clear()) else {
                return Ok(None);
            };
            let action = self.ball.map_or(
                Action::Spawn {
                    round,
                    map_epoch: self.map_epoch,
                    kickoff,
                },
                |handle| Action::Reset { round, handle, kickoff },
            );
            self.pending = Some(action);
            return Ok(Some(Event::Action(action)));
        }
        let Some(handle) = self.ball else {
            self.recovering = true;
            return Ok(None);
        };
        let sample = read_ball(handle, now);
        if !sample.valid() {
            self.carry.ball_lost(now);
        }
        if !self.carry.holding()
            && let Some(winner) = self.sample(goals, sample, settings.goal_grace_seconds, settings.reset_drop_height, || {
                ground_below(handle, sample.position, settings.reset_drop_height)
            })?
        {
            return Ok(Some(Event::Goal(winner)));
        }
        if !self.recovering
            && sample.valid()
            && carry::available()
            && let Some(motion) = self.carry.plan(sample, handle, round, players)
        {
            let action = Action::Carry { round, handle, motion };
            self.pending = Some(action);
            return Ok(Some(Event::Action(action)));
        }
        Ok(None)
    }

    fn current_borrowed_ball(&mut self) -> Option<i32> {
        if self.round_ball.handle().is_none_or(|handle| !s2sdk::IsValidEntHandle(handle)) {
            self.previous = None;
            let tick = s2sdk::GetGameTickCount();
            if tick < self.next_borrow_lookup {
                return None;
            }
            self.next_borrow_lookup = tick.saturating_add(32);
            // A map may remove and recreate its named ball in separate callbacks.
            // Wait for a unique replacement without trying to spawn our own.
            let observation = discovery::map_ball(|handle| owns_ball(self.ball, &self.retired, handle));
            self.layouts.observe_ball(observation);
            self.round_ball = BallSource::Map(observation.ok().flatten());
        }
        self.round_ball.handle().filter(|&handle| s2sdk::IsValidEntHandle(handle))
    }

    fn random_kickoff(&mut self, rng: &mut impl rand::Rng) -> Option<Kickoff> {
        let tick = s2sdk::GetGameTickCount();
        if tick < self.next_kickoff_tick {
            return None;
        }
        self.next_kickoff_tick = tick.saturating_add(KICKOFF_RETRY_TICKS);
        if let Some(position) = self.random_origin {
            // Recovery uses the round's actual kickoff, not a new player draw.
            let ignore = self
                .ball
                .or_else(|| (0..s2sdk::GetMaxClients()).find_map(LivePlayer::resolve).map(|player| player.pawn_handle))?;
            return Some(Kickoff::fixed(position, Some(ignore)));
        }
        let mut anchors = (0..s2sdk::GetMaxClients())
            .filter_map(LivePlayer::resolve)
            .filter(|player| s2sdk::GetClientTeam(player.slot) == s2sdk::CSTeam::T)
            .collect::<Vec<_>>();
        anchors.shuffle(rng);
        anchors.into_iter().find_map(kickoff_near)
    }

    fn observe(&mut self, goals: FootballGoals, sample: BallSample, grace: f64, borrowed: bool) -> Option<i32> {
        if self.goal_claimed {
            return None;
        }
        if !sample.valid() {
            self.previous = None;
            return None;
        }
        let open = *self.goals_open_at.get_or_insert(sample.time + grace);
        let previous = self.previous.replace(sample)?;
        // Discard crossings during grace, including a sample interval that straddles the deadline.
        if previous.time < open || sample.time <= previous.time || (borrowed && !sample.follows(previous)) {
            return None;
        }
        let winner = goals.winner(previous.position, sample.position)?;
        self.goal_claimed = true;
        Some(winner)
    }

    fn sample(
        &mut self,
        goals: FootballGoals,
        sample: BallSample,
        grace: f64,
        reset_drop_height: f32,
        ground_below: impl FnOnce() -> Result<bool, String>,
    ) -> Result<Option<i32>, String> {
        if self.goal_claimed || self.recovering {
            return Ok(None);
        }
        if !sample.valid() {
            self.previous = None;
            self.recovering = true;
            return Ok(None);
        }
        if self.drop_floor.is_some_and(|floor| sample.position[2] >= floor)
            && sample.velocity[0].hypot(sample.velocity[1]) <= 1.0
            && sample.velocity[2] <= 1.0
        {
            // Ignore only settling onto the floor directly below the release.
            self.previous = Some(sample);
        } else {
            self.drop_floor = None;
            if let Some(winner) = self.observe(goals, sample, grace, false) {
                return Ok(Some(winner));
            }
        }
        let BallSample { position, velocity, .. } = sample;
        let peak = self.peak.get_or_insert(position[2]);
        // A settled ball starts a new descent; checking only adjacent frame deltas would miss slow falls.
        if velocity[2].abs() < 1.0 {
            *peak = position[2];
        } else {
            *peak = peak.max(position[2]);
        }
        if *peak - position[2] > reset_drop_height && !ground_below()? {
            self.recovering = true;
        }
        Ok(None)
    }

    pub(crate) fn clear_round(&mut self) {
        if let Some(handle) = self.ball.take() {
            self.retire(handle);
        }
        if matches!(
            self.pending,
            Some(Action::Spawn { .. } | Action::Reset { .. } | Action::MoveMapBall { .. } | Action::Carry { .. })
        ) {
            self.pending = None;
        }
        self.round = None;
        self.round_ball = BallSource::Owned;
        self.previous = None;
        self.goals_open_at = None;
        self.random_origin = None;
        self.carry = carry::State::default();
        self.drop_floor = None;
        self.next_kickoff_tick = 0;
        self.peak = None;
        self.recovering = false;
        self.goal_claimed = false;
    }

    /// Map teardown destroys owned entities; old full handles must not be used in the next map.
    pub(crate) fn discard_map(&mut self) {
        let map_epoch = self.map_epoch.checked_add(1).expect("football map epoch exhausted");
        *self = Self {
            map_epoch,
            ..Self::default()
        };
    }

    pub(crate) fn goal_claimed(&self, round: RoundGeneration) -> bool {
        self.round == Some(round) && self.goal_claimed
    }

    pub(crate) fn cleanup_action(&mut self) -> Option<Action> {
        self.retired.retain(|entry| s2sdk::IsValidEntHandle(entry.handle));
        if self.pending.is_some() {
            return None;
        }
        let handle = self.retired.iter().find(|entry| !entry.requested)?.handle;
        let action = Action::Remove { handle };
        self.pending = Some(action);
        Some(action)
    }

    pub(crate) fn cleanup_complete(&self) -> bool {
        self.ball.is_none() && self.pending.is_none() && self.retired.iter().all(|entry| entry.requested)
    }

    pub(crate) fn action_current(&self, action: Action, round: RoundGeneration, running: bool) -> bool {
        self.pending == Some(action)
            && match action {
                Action::Remove { .. } => true,
                Action::Spawn { round: owner, .. } => running && self.round == Some(owner) && owner == round,
                Action::Reset { round: owner, handle, .. } => running && self.round == Some(owner) && owner == round && self.ball == Some(handle),
                Action::Carry { round: owner, handle, .. } => {
                    running
                        && self.round == Some(owner)
                        && owner == round
                        && ((self.ball == Some(handle) && !self.recovering) || self.round_ball.handle() == Some(handle))
                }
                Action::MoveMapBall { round: owner, handle, .. } => {
                    running && self.round == Some(owner) && owner == round && self.recovering && self.round_ball.handle() == Some(handle)
                }
            }
    }

    pub(crate) fn cancel(&mut self, action: Action) {
        if self.pending == Some(action) {
            self.pending = None;
        }
    }

    pub(crate) fn finish(&mut self, action: Action, result: Result<Outcome, String>) -> Result<(), String> {
        if self.pending != Some(action) {
            // A late spawn belongs to us only while its original map still exists.
            if let (Action::Spawn { map_epoch, .. }, Ok(Outcome::Spawned(handle) | Outcome::Abandoned(handle))) = (action, result)
                && map_epoch == self.map_epoch
            {
                self.retire(handle);
            }
            return Ok(());
        }
        self.pending = None;
        match (action, result?) {
            (Action::Spawn { round, kickoff, .. }, Outcome::Spawned(handle)) if self.round == Some(round) => {
                self.ball = Some(handle);
                if kickoff.anchor.is_some() {
                    self.random_origin = Some(kickoff.position);
                }
                self.previous = None;
                self.peak = Some(kickoff.position[2]);
                self.recovering = false;
            }
            (Action::Spawn { .. }, Outcome::Spawned(handle)) => self.retire(handle),
            (Action::Spawn { map_epoch, .. }, Outcome::Abandoned(handle)) if map_epoch == self.map_epoch => self.retire(handle),
            (Action::Spawn { .. }, Outcome::Abandoned(_)) => {}
            (Action::Spawn { .. } | Action::Reset { .. } | Action::MoveMapBall { .. }, Outcome::Occupied | Outcome::Cancelled) => {}
            (Action::Reset { round, handle, kickoff, .. }, Outcome::Reset) if self.round == Some(round) && self.ball == Some(handle) => {
                self.previous = None;
                self.drop_floor = None;
                self.peak = Some(kickoff.position[2]);
                self.recovering = false;
            }
            (Action::MoveMapBall { round, handle, .. }, Outcome::Reset) if self.round == Some(round) && self.round_ball.handle() == Some(handle) => {
                self.previous = None;
                self.recovering = false;
            }
            (Action::MoveMapBall { handle, .. }, Outcome::Missing) if self.round_ball.handle() == Some(handle) => {
                self.round_ball = BallSource::Map(None);
                if self.layouts.ball_source().handle() == Some(handle) {
                    self.layouts.observe_ball(Ok(None));
                }
            }
            (Action::Carry { motion, .. }, Outcome::Carried) => {
                self.carry.finish(motion);
                // Neither the pickup/follow nor the drop teleport is a scoring segment.
                self.previous = match motion {
                    carry::Motion::Hold { .. } => None,
                    carry::Motion::Drop { position, at } => Some(BallSample {
                        position,
                        time: at,
                        velocity: [0.0; 3],
                    }),
                };
                self.drop_floor = self.previous.map(|sample| sample.position[2] - discovery::BALL_CENTER_HEIGHT);
                self.peak = None;
            }
            (
                Action::Carry {
                    handle,
                    motion: motion @ carry::Motion::Drop { .. },
                    ..
                },
                Outcome::Occupied,
            ) => {
                // The last safe drop became occupied: release and use ordinary safe recovery for owned balls.
                self.carry.finish(motion);
                self.previous = None;
                self.drop_floor = None;
                if self.ball == Some(handle) {
                    self.recovering = true;
                }
            }
            (Action::Carry { .. }, Outcome::Cancelled | Outcome::Occupied | Outcome::Missing) => {}
            (Action::Reset { handle, .. }, Outcome::Missing) if self.ball == Some(handle) => {
                self.ball = None;
                self.recovering = true;
            }
            (Action::Remove { handle }, Outcome::Removed | Outcome::Missing) => {
                if let Some(entry) = self.retired.iter_mut().find(|entry| entry.handle == handle) {
                    entry.requested = true;
                }
            }
            (Action::Reset { .. }, Outcome::Reset | Outcome::Missing) => {}
            _ => return Err("football action returned an unexpected outcome".into()),
        }
        Ok(())
    }

    fn retire(&mut self, handle: i32) {
        if !self.retired.iter().any(|entry| entry.handle == handle) {
            self.retired.push(Retired { handle, requested: false });
        }
    }
}

fn owns_ball(ball: Option<i32>, retired: &[Retired], handle: i32) -> bool {
    ball == Some(handle) || retired.iter().any(|entry| entry.handle == handle)
}

fn read_ball(handle: i32, time: f64) -> BallSample {
    BallSample {
        position: s2sdk::GetEntityAbsOrigin(handle).into(),
        velocity: s2sdk::GetEntityAbsVelocity(handle).into(),
        time,
    }
}

fn kickoff_near(anchor: LivePlayer) -> Option<Kickoff> {
    let at = s2sdk::GetEntityAbsOrigin(anchor.pawn_handle);
    [(48.0, 0.0), (-48.0, 0.0), (0.0, 48.0), (0.0, -48.0)].into_iter().find_map(|(x, y)| {
        let top = Vec3::from([at.x + x, at.y + y, at.z + 24.0]);
        let bottom = Vec3 { z: at.z - 32.0, ..top };
        let center = discovery::ball_center_on_ground(top, bottom, anchor.pawn_handle)?;
        let approach = Vec3 {
            x: at.x,
            y: at.y,
            z: at.z + discovery::BALL_CENTER_HEIGHT,
        };
        let position = center.into();
        (players_clear(position) && discovery::ball_path_clear(approach, center, anchor.pawn_handle)).then_some(Kickoff {
            position,
            ignore: Some(anchor.pawn_handle),
            anchor: Some(anchor),
        })
    })
}

fn players_clear(kickoff: [f32; 3]) -> bool {
    (0..s2sdk::GetMaxClients()).all(|slot| {
        if !s2sdk::IsClientInGame(slot) || !s2sdk::IsClientAlive(slot) {
            return true;
        }
        let position: [f32; 3] = s2sdk::GetClientAbsOrigin(slot).into();
        !pawn_blocks_kickoff(position, kickoff)
    })
}

fn pawn_blocks_kickoff(position: [f32; 3], kickoff: [f32; 3]) -> bool {
    !position.iter().all(|value| value.is_finite())
        || ((position[0] - kickoff[0]).abs() <= 32.0
            && (position[1] - kickoff[1]).abs() <= 32.0
            && position[2] + 72.0 >= kickoff[2] - 8.0
            && position[2] <= kickoff[2] + 8.0)
}

fn ground_trace_distance(reset_drop_height: f32) -> f32 {
    (2.0 * reset_drop_height).max(MIN_GROUND_TRACE_DISTANCE)
}

fn ground_below(handle: i32, position: [f32; 3], reset_drop_height: f32) -> Result<bool, String> {
    let start = Vec3::from(position);
    let end = Vec3 {
        z: start.z - ground_trace_distance(reset_drop_height),
        ..start
    };
    let (hit, start_solid) = trace(start, end, GROUND_MASK, handle)?;
    Ok(hit.is_some() && !start_solid)
}

pub(crate) fn execute(action: Action, current: impl Fn() -> bool) -> Result<Outcome, String> {
    match action {
        Action::Spawn { kickoff, .. } => {
            if !kickoff.clear() {
                return Ok(Outcome::Occupied);
            }
            let handle = s2sdk::CreateEntityByName(&Str::from_str(BALL_CLASS));
            if !s2sdk::IsValidEntHandle(handle) {
                return Err("football physics entity could not be created".into());
            }
            if !current() {
                return Ok(Outcome::Abandoned(handle));
            }
            let keys = Arr::from(vec!["model".to_owned(), "origin".to_owned()]);
            let values = Arr::from(vec![Any::from(BALL_MODEL), Any::from(Vec3::from(kickoff.position))]);
            s2sdk::DispatchSpawn2(handle, &keys, &values);
            if !current() {
                return Ok(Outcome::Abandoned(handle));
            }
            if !s2sdk::IsValidEntHandle(handle) || s2sdk::GetEntityClassname(handle).as_str() != BALL_CLASS {
                if s2sdk::IsValidEntHandle(handle) {
                    s2sdk::RemoveEntity(handle);
                }
                return Err("football physics entity could not be spawned".into());
            }
            let zero = Vec3::default();
            s2sdk::TeleportEntity(handle, &Vec3::from(kickoff.position), &zero, &zero);
            Ok(Outcome::Spawned(handle))
        }
        Action::Reset { handle, kickoff, .. } => {
            if !s2sdk::IsValidEntHandle(handle) {
                return Ok(Outcome::Missing);
            }
            if !kickoff.clear() {
                return Ok(Outcome::Occupied);
            }
            if !current() {
                return Ok(Outcome::Cancelled);
            }
            if s2sdk::GetEntityClassname(handle).as_str() != BALL_CLASS {
                return Err("owned ball handle no longer identifies a physics ball".into());
            }
            let zero = Vec3::default();
            s2sdk::TeleportEntity(handle, &Vec3::from(kickoff.position), &zero, &zero);
            Ok(Outcome::Reset)
        }
        Action::MoveMapBall { handle, kickoff, .. } => {
            if !s2sdk::IsValidEntHandle(handle) {
                return Ok(Outcome::Missing);
            }
            if !discovery::movable_physics_ball(handle) {
                return Err("map ball is no longer a movable physics entity".into());
            }
            if !kickoff.clear() {
                return Ok(Outcome::Occupied);
            }
            if !current() {
                return Ok(Outcome::Cancelled);
            }
            let unchanged = Vec3::from([f32::NAN; 3]);
            s2sdk::TeleportEntity(handle, &Vec3::from(kickoff.position), &unchanged, &Vec3::default());
            if !s2sdk::IsValidEntHandle(handle) {
                return Err("map ball disappeared during kickoff".into());
            }
            let actual: [f32; 3] = s2sdk::GetEntityAbsOrigin(handle).into();
            if !(0..3).all(|axis| (actual[axis] - kickoff.position[axis]).abs() <= 1.0) {
                return Err("map ball kickoff move was not acknowledged".into());
            }
            Ok(Outcome::Reset)
        }
        Action::Carry { handle, motion, .. } => {
            if !s2sdk::IsValidEntHandle(handle) {
                return Ok(Outcome::Missing);
            }
            if !discovery::movable_physics_ball(handle) {
                return Err("owned carry ball no longer identifies a movable physics ball".into());
            }
            if !motion.safe(handle) {
                return Ok(Outcome::Occupied);
            }
            if !current() {
                return Ok(Outcome::Cancelled);
            }
            // Use the original physics entity without changing its parent, move type or collision.
            let position = motion.destination();
            let unchanged = Vec3::from([f32::NAN; 3]);
            s2sdk::TeleportEntity(handle, &Vec3::from(position), &unchanged, &Vec3::default());
            if !s2sdk::IsValidEntHandle(handle) {
                return Ok(Outcome::Missing);
            }
            let actual: [f32; 3] = s2sdk::GetEntityAbsOrigin(handle).into();
            if !(0..3).all(|axis| (actual[axis] - position[axis]).abs() <= 1.0) {
                return Err("football carry move was not acknowledged".into());
            }
            Ok(Outcome::Carried)
        }
        Action::Remove { handle } => {
            if !s2sdk::IsValidEntHandle(handle) {
                return Ok(Outcome::Missing);
            }
            if s2sdk::GetEntityClassname(handle).as_str() != BALL_CLASS {
                return Err("retired ball handle no longer identifies a physics ball".into());
            }
            s2sdk::RemoveEntity(handle);
            if crate::game::engine_removal_acknowledged(handle) {
                Ok(Outcome::Removed)
            } else {
                Err("football entity removal was not acknowledged".into())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use funrounds_core::{Capabilities, FootballGoal, RoundController};

    fn goals() -> FootballGoals {
        FootballGoals {
            ct: FootballGoal {
                min: [100.0, -20.0, 0.0],
                max: [120.0, 20.0, 200.0],
            },
            t: FootballGoal {
                min: [-120.0, -20.0, 0.0],
                max: [-100.0, 20.0, 200.0],
            },
        }
    }

    #[test]
    fn borrowed_ball_counts_physical_crossings_but_not_scripted_resets() {
        let score = |start, end| {
            let mut state = State::default();
            assert_eq!(state.observe(goals(), start, 0.0, true), None);
            state.observe(goals(), end, 0.0, true)
        };
        let start = BallSample {
            position: [96.0, 0.0, 100.0],
            velocity: [450.0, 0.0, 0.0],
            time: 1.0,
        };
        let rolling = BallSample {
            position: [103.0, 0.0, 100.0],
            time: 1.015625,
            ..start
        };
        assert_eq!(score(start, rolling), Some(2));
        let teleported = BallSample {
            position: [150.0, 0.0, 100.0],
            velocity: [0.0; 3],
            ..rolling
        };
        assert_eq!(score(start, teleported), None);
        let stopped = BallSample {
            position: [99.0, 0.0, 100.0],
            velocity: [0.0; 3],
            ..start
        };
        let close_reset = BallSample {
            position: [101.0, 0.0, 100.0],
            velocity: [0.0; 3],
            ..rolling
        };
        assert_eq!(score(stopped, close_reset), None);
        assert_eq!(score(teleported, BallSample { time: 1.03125, ..teleported }), None);
    }

    #[test]
    fn only_a_fresh_entry_after_grace_can_claim_the_round() {
        let mut state = State::default();
        let mut score = |time, x| {
            state.observe(
                goals(),
                BallSample {
                    position: [x, 0.0, 100.0],
                    velocity: [0.0; 3],
                    time,
                },
                20.0,
                false,
            )
        };
        assert_eq!(score(100.0, 0.0), None); // First playable ball sample starts the timer.
        assert_eq!(score(101.0, -110.0), None); // Own goal during kickoff.
        assert_eq!(score(120.0, -110.0), None);
        assert_eq!(score(121.0, -109.0), None); // Still inside.
        assert_eq!(score(122.0, 0.0), None); // Exit is not an entry.
        assert_eq!(score(123.0, -150.0), Some(3)); // Re-enter, including a complete sweep.
        assert_eq!(score(124.0, 150.0), None);

        let mut state = State::default();
        for (time, x) in [(0.0, 0.0), (19.99, 0.0), (20.01, 150.0)] {
            assert_eq!(
                state.observe(
                    goals(),
                    BallSample {
                        position: [x, 0.0, 100.0],
                        velocity: [0.0; 3],
                        time
                    },
                    20.0,
                    false
                ),
                None
            );
        }
    }

    #[test]
    fn carry_drop_never_scores_but_a_fresh_physical_entry_does() {
        let controller = RoundController::new(None, Capabilities::default()).unwrap();
        let round = controller.generation();
        let action = Action::Carry {
            round,
            handle: 42,
            motion: carry::Motion::Drop {
                position: [110.0, 0.0, 201.0],
                at: 31.0,
            },
        };
        let mut state = State {
            round: Some(round),
            round_ball: BallSource::Map(Some(42)),
            pending: Some(action),
            goals_open_at: Some(21.0),
            previous: Some(BallSample {
                position: [90.0, 0.0, 190.0],
                velocity: [0.0; 3],
                time: 30.0,
            }),
            ..State::default()
        };
        let unknown = match action {
            Action::Carry { motion, .. } => Action::Carry { round, handle: 99, motion },
            _ => unreachable!(),
        };
        assert!(!state.action_current(unknown, round, true));
        assert!(state.action_current(action, round, true));
        state.round_ball = BallSource::Owned;
        state.ball = Some(42);
        assert!(state.action_current(action, round, true));
        state.finish(action, Ok(Outcome::Carried)).unwrap();
        assert_eq!(state.goals_open_at, Some(21.0));

        let mut sample = |time, position, velocity| {
            state
                .sample(goals(), BallSample { position, time, velocity }, 20.0, 1024.0, || Ok(true))
                .unwrap()
        };
        // Releasing immediately above the goal and falling into it does not score.
        assert_eq!(sample(31.02, [110.0, 0.0, 199.0], [0.0, 0.0, -18.0]), None);
        assert_eq!(sample(31.04, [97.0, 0.0, 199.0], [-600.0, 0.0, 0.0]), None);
        assert_eq!(sample(31.06, [107.0, 0.0, 199.0], [500.0, 0.0, 0.0]), Some(2));
    }

    #[test]
    fn cumulative_fall_resets_only_when_no_lower_ground_can_catch_the_ball() {
        assert_eq!(ground_trace_distance(128.0), 512.0);
        assert_eq!(ground_trace_distance(1024.0), 2048.0);
        let mut state = State {
            peak: Some(1_000.0),
            ..State::default()
        };
        fn sample(state: &mut State, height: f32, ground: impl FnOnce() -> Result<bool, String>) {
            state
                .sample(
                    goals(),
                    BallSample {
                        position: [0.0, 0.0, height],
                        velocity: [0.0, 0.0, -20.0],
                        time: 1000.0 - f64::from(height),
                    },
                    20.0,
                    100.0,
                    ground,
                )
                .unwrap();
        }
        sample(&mut state, 950.0, || panic!("ground trace before the cumulative threshold"));
        sample(&mut state, 899.0, || Ok(true));
        assert!(!state.recovering);
        sample(&mut state, 880.0, || Ok(false));
        assert!(state.recovering);

        state.recovering = false;
        state
            .sample(
                goals(),
                BallSample {
                    position: [0.0, 0.0, 500.0],
                    velocity: [0.0; 3],
                    time: 500.0,
                },
                20.0,
                100.0,
                || Ok(true),
            )
            .unwrap();
        assert_eq!(state.peak, Some(500.0));
    }

    #[test]
    fn round_cleanup_retires_exact_ball_and_a_late_spawn() {
        let mut controller = RoundController::new(None, Capabilities::default()).unwrap();
        let round = controller.generation();
        let kickoff = Kickoff::fixed([1.0, 2.0, 3.0], None);
        let action = Action::Spawn {
            round,
            map_epoch: 0,
            kickoff,
        };
        let mut state = State {
            round: Some(round),
            pending: Some(action),
            ..State::default()
        };
        assert!(state.action_current(action, round, true));
        state.finish(action, Ok(Outcome::Spawned(101))).unwrap();
        assert_eq!(state.ball, Some(101));
        state.clear_round();
        assert_eq!(state.retired.len(), 1);
        assert_eq!(state.retired[0].handle, 101);
        assert!(!state.cleanup_complete());

        controller.reset();
        let next = controller.generation();
        let late = Action::Spawn {
            round: next,
            map_epoch: 0,
            kickoff,
        };
        state.round = Some(next);
        state.pending = Some(late);
        state.clear_round();
        assert!(!state.action_current(late, next, true));
        state.finish(late, Ok(Outcome::Spawned(102))).unwrap();
        assert_eq!(state.retired.iter().map(|entry| entry.handle).collect::<Vec<_>>(), [101, 102]);
        assert!(state.ball.is_none());
    }

    #[test]
    fn map_change_discards_old_handles_and_ignores_late_spawn_receipts() {
        let controller = RoundController::new(None, Capabilities::default()).unwrap();
        let round = controller.generation();
        let action = Action::Spawn {
            round,
            map_epoch: 0,
            kickoff: Kickoff::fixed([0.0; 3], None),
        };
        let mut state = State {
            round: Some(round),
            ball: Some(101),
            pending: Some(action),
            ..State::default()
        };
        state.discard_map();
        state.finish(action, Ok(Outcome::Spawned(102))).unwrap();
        assert!(state.ball.is_none());
        assert!(state.retired.is_empty());
        assert_eq!(state.map_epoch, 1);
    }

    #[test]
    fn a_deleted_ball_is_recreated_and_a_cancelled_reset_does_not_touch_it() {
        let controller = RoundController::new(None, Capabilities::default()).unwrap();
        let round = controller.generation();
        let action = Action::Reset {
            round,
            handle: 42,
            kickoff: Kickoff::fixed([0.0; 3], None),
        };
        let mut state = State {
            round: Some(round),
            ball: Some(42),
            pending: Some(action),
            ..State::default()
        };
        state.finish(action, Ok(Outcome::Missing)).unwrap();
        assert_eq!(state.ball, None);
        assert!(state.recovering);
        state.pending = Some(action);
        state.cancel(action);
        assert!(!state.action_current(action, round, true));
    }

    #[test]
    fn random_kickoff_moves_the_map_ball_once_without_taking_ownership() {
        let controller = RoundController::new(None, Capabilities::default()).unwrap();
        let round = controller.generation();
        let action = Action::MoveMapBall {
            round,
            handle: 42,
            kickoff: Kickoff::fixed([-105.0, 0.0, 100.0], None),
        };
        let mut state = State {
            round: Some(round),
            recovering: true,
            round_ball: BallSource::Map(Some(42)),
            pending: Some(action),
            ..State::default()
        };
        assert!(state.action_current(action, round, true));
        state.finish(action, Ok(Outcome::Occupied)).unwrap();
        assert!(state.recovering);
        state.pending = Some(action);
        state.finish(action, Ok(Outcome::Reset)).unwrap();
        assert!(!state.recovering);
        state.pending = Some(action);
        assert!(!state.action_current(action, round, true));
        state.clear_round();
        assert!(matches!(state.round_ball, BallSource::Owned));
        assert!(state.cleanup_complete());
    }

    #[test]
    fn kickoff_waits_for_a_nearby_player_even_if_they_enter_after_scheduling() {
        let kickoff = [0.0, 0.0, 8.0];
        assert!(pawn_blocks_kickoff([10.0, 0.0, 0.0], kickoff));
        assert!(!pawn_blocks_kickoff([33.0, 0.0, 0.0], kickoff));
        assert!(!pawn_blocks_kickoff([0.0, 0.0, 100.0], kickoff));

        let controller = RoundController::new(None, Capabilities::default()).unwrap();
        let round = controller.generation();
        let action = Action::Spawn {
            round,
            map_epoch: 0,
            kickoff: Kickoff::fixed(kickoff, None),
        };
        let mut state = State {
            round: Some(round),
            recovering: true,
            pending: Some(action),
            ..State::default()
        };
        state.finish(action, Ok(Outcome::Occupied)).unwrap();
        assert!(state.recovering);
        assert!(state.ball.is_none());
        assert!(state.pending.is_none());
    }
}
