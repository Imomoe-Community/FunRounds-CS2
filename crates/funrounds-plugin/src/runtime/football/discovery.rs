// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{BALL_MODEL, GROUND_MASK, s2sdk, trace};
use crate::runtime::map_geometry::{Bounds, enabled_spawns, handles, trigger_bounds};
use funrounds_core::{FootballGoals, FootballSite, football_goal_from_spawns};
use plugify::{Str, Vec3};

const MAP_BALL_NAME: &str = "funrounds_football";
const PHYSICS_CLASSES: [&str; 3] = ["prop_physics", "prop_physics_multiplayer", "prop_physics_override"];
const BALL_CLEARANCE: f32 = 12.0;
pub(super) const BALL_CENTER_HEIGHT: f32 = BALL_CLEARANCE + 2.0;

#[derive(Clone, Copy)]
pub(super) struct Site {
    pub(super) kickoff: [f32; 3],
    pub(super) trigger: i32,
}

#[derive(Clone, Copy)]
pub(super) struct Pitch {
    pub(super) goals: FootballGoals,
    pub(super) site: Option<Site>,
}

type Pitches = [Option<Result<Pitch, &'static str>>; 3];

#[derive(Clone, Copy, Default)]
pub(super) enum BallSource {
    #[default]
    Owned,
    Map(Option<i32>),
}

impl BallSource {
    pub(super) fn handle(self) -> Option<i32> {
        match self {
            Self::Map(handle) => handle,
            Self::Owned => None,
        }
    }
}

#[derive(Default)]
enum MapBall {
    #[default]
    Absent,
    Ambiguous,
    Confirmed(Option<i32>),
}

impl MapBall {
    fn observe(&mut self, result: Result<Option<i32>, &'static str>) {
        *self = match result {
            Ok(Some(handle)) => Self::Confirmed(Some(handle)),
            // A confirmed map ball may disappear while its map is recreating it.
            _ if matches!(self, Self::Confirmed(_)) => Self::Confirmed(None),
            Ok(None) => Self::Absent,
            Err(_) => Self::Ambiguous,
        };
    }

    fn source(&self) -> BallSource {
        match *self {
            Self::Absent => BallSource::Owned,
            Self::Ambiguous => BallSource::Map(None),
            Self::Confirmed(handle) => BallSource::Map(handle),
        }
    }
}

impl Pitch {
    fn discover(confirmed: [bool; 3], map_ball_state: &mut MapBall, owned: impl Fn(i32) -> bool) -> Result<Pitches, String> {
        let mut probe = crate::capability::Probe::default();
        crate::capability::imports!(probe;
            __s2sdk_FindEntityByClassname, __s2sdk_FindEntityByName, __s2sdk_GetEntityModel,
            __s2sdk_GetEntityMoveType, __s2sdk_GetEntSchemaVector3D2, __s2sdk_GetGameTickCount, __s2sdk_TraceHull,
        );
        probe.schema("SpawnPoint", "m_bEnabled");
        probe.schema("CBombTarget", "m_bIsBombSiteB");
        probe.schema("CBaseTrigger", "m_bDisabled");
        probe.schema("CBaseEntity", "m_pCollision");
        probe.schema("CBaseEntity", "m_CBodyComponent");
        probe.schema("CBodyComponent", "m_pSceneNode");
        probe.schema("CCollisionProperty", "m_vecMins");
        probe.schema("CCollisionProperty", "m_vecMaxs");
        let mut reasons = Vec::new();
        if !probe.record("football_auto", &mut reasons) {
            return Err(reasons.join(";"));
        }

        let goals = FootballGoals {
            ct: football_goal_from_spawns(enabled_spawns("info_player_counterterrorist").map(|(_, point)| point).collect())
                .map_err(|error| format!("CT: {error}"))?,
            t: football_goal_from_spawns(enabled_spawns("info_player_terrorist").map(|(_, point)| point).collect())
                .map_err(|error| format!("T: {error}"))?,
        };
        goals.validate()?;
        let observation = map_ball(owned);
        map_ball_state.observe(observation);
        let ball = observation?;
        let targets = if ball.is_none() && (!confirmed[0] || !confirmed[1]) {
            handles("func_bomb_target")
        } else {
            Vec::new()
        };
        Ok([FootballSite::A, FootballSite::B, FootballSite::RandomT].map(|strategy| {
            if confirmed[strategy.index()] {
                return None;
            }
            if ball.is_some() || strategy == FootballSite::RandomT {
                return Some(Ok(Self { goals, site: None }));
            }
            Some(
                targets
                    .iter()
                    .find_map(|&trigger| {
                        site_kickoff(trigger, strategy == FootballSite::B, goals).map(|kickoff| Self {
                            goals,
                            site: Some(Site { kickoff, trigger }),
                        })
                    })
                    .ok_or("no clear kickoff for the selected bombsite"),
            )
        }))
    }
}

#[derive(Default)]
pub(super) struct Layouts {
    pitches: Pitches,
    map_ball: MapBall,
    scan_error: Option<String>,
}

impl Layouts {
    pub(super) fn needs_scan(&self, required: [bool; 3], retry_missing: bool) -> bool {
        let probed = self.scan_error.is_some() || self.pitches.iter().any(Option::is_some);
        (retry_missing || !probed) && required.into_iter().zip(self.ready()).any(|(required, ready)| required && !ready)
    }

    pub(super) fn scan(&mut self, owned: impl Fn(i32) -> bool) {
        let result = Pitch::discover(self.ready(), &mut self.map_ball, owned);
        match result {
            Ok(observed) => {
                self.scan_error = None;
                for (known, pitch) in self.pitches.iter_mut().zip(observed) {
                    // A new observation only fills gaps. An in-use pitch must not change.
                    if pitch.is_some() {
                        *known = pitch;
                    }
                }
            }
            Err(error) => self.scan_error = Some(error),
        }
    }

    pub(super) fn ready(&self) -> [bool; 3] {
        self.pitches.map(|pitch| matches!(pitch, Some(Ok(_))))
    }

    pub(super) fn pitch(&self, strategy: FootballSite) -> Option<Pitch> {
        self.pitches[strategy.index()].and_then(Result::ok)
    }

    pub(super) fn observe_ball(&mut self, result: Result<Option<i32>, &'static str>) {
        self.map_ball.observe(result);
    }

    pub(super) fn ball_source(&self) -> BallSource {
        self.map_ball.source()
    }

    pub(super) fn status(&self) -> String {
        if self.pitches.iter().all(Option::is_none) {
            return self.scan_error.clone().unwrap_or_else(|| "not queried".into());
        }
        let status = self.pitches.map(|pitch| match pitch {
            Some(Ok(_)) => "ready",
            Some(Err(error)) => error,
            None => "not queried",
        });
        let map_ball = self.ball_source().handle().is_some();
        let mut line = format!("A:{}; B:{}; map_ball={map_ball}; random_t={}", status[0], status[1], status[2]);
        if let Some(error) = &self.scan_error {
            line.push_str("; recheck=");
            line.push_str(error);
        }
        line
    }
}

pub(super) fn map_ball(owned: impl Fn(i32) -> bool) -> Result<Option<i32>, &'static str> {
    let marker = Str::from_str(MAP_BALL_NAME);
    let marked = s2sdk::FindEntityByName(-1, &marker);
    if marked != -1 {
        if s2sdk::FindEntityByName(marked, &marker) != -1 || owned(marked) || !movable_physics_ball(marked) {
            return Err("expected one movable physics entity named funrounds_football");
        }
        return Ok(Some(marked));
    }
    let mut matches = PHYSICS_CLASSES
        .into_iter()
        .flat_map(handles)
        .filter(|&handle| !owned(handle) && has_model_node(handle))
        .filter(|&handle| s2sdk::GetEntityModel(handle).as_str().eq_ignore_ascii_case(BALL_MODEL));
    let Some(ball) = matches.next() else { return Ok(None) };
    if matches.next().is_some() || !movable_physics_ball(ball) {
        return Err("map ball is ambiguous; name the intended movable ball funrounds_football");
    }
    Ok(Some(ball))
}

fn has_model_node(handle: i32) -> bool {
    let entity = s2sdk::EntHandleToEntPointer(handle);
    if entity == 0 {
        return false;
    }
    let body = s2sdk::GetEntSchema2(entity, &Str::from_str("CBaseEntity"), &Str::from_str("m_CBodyComponent"), 0) as usize;
    body != 0 && s2sdk::GetEntSchema2(body, &Str::from_str("CBodyComponent"), &Str::from_str("m_pSceneNode"), 0) != 0
}

pub(super) fn movable_physics_ball(handle: i32) -> bool {
    s2sdk::IsValidEntHandle(handle)
        && PHYSICS_CLASSES.contains(&s2sdk::GetEntityClassname(handle).as_str())
        && s2sdk::GetEntityMoveType(handle) == s2sdk::MoveType::Vphysics
}

fn site_kickoff(handle: i32, site_b: bool, goals: FootballGoals) -> Option<[f32; 3]> {
    let Bounds { min, max } = trigger_bounds(handle)?;
    let entity = s2sdk::EntHandleToEntPointer(handle);
    if (s2sdk::GetEntSchema2(entity, &Str::from_str("CBombTarget"), &Str::from_str("m_bIsBombSiteB"), 0) != 0) != site_b {
        return None;
    }
    // Search down through the real trigger extent, not from its brush midpoint.
    for (x, y) in [
        (0.5, 0.5),
        (0.25, 0.5),
        (0.75, 0.5),
        (0.5, 0.25),
        (0.5, 0.75),
        (0.25, 0.25),
        (0.75, 0.25),
        (0.25, 0.75),
        (0.75, 0.75),
    ] {
        let x = min[0] + x * (max[0] - min[0]);
        let y = min[1] + y * (max[1] - min[1]);
        let top = Vec3::from([x, y, max[2]]);
        let bottom = Vec3::from([x, y, min[2] - 48.0]);
        if let Some(point) = ball_center_on_ground(top, bottom, handle).map(Into::into)
            && !goals.contains(point)
        {
            return Some(point);
        }
    }
    None
}

pub(super) fn ball_center_on_ground(top: Vec3, bottom: Vec3, ignore: i32) -> Option<Vec3> {
    let (ground, solid) = trace(top, bottom, GROUND_MASK, ignore).ok()?;
    let ground = ground.filter(|_| !solid)?;
    let center = Vec3 {
        z: ground.z + BALL_CENTER_HEIGHT,
        ..ground
    };
    has_ball_room(center, ignore).then_some(center)
}

pub(super) fn has_ball_room(center: Vec3, ignore: i32) -> bool {
    ball_path_clear(center, center, ignore)
}

pub(super) fn ball_path_clear(start: Vec3, end: Vec3, ignore: i32) -> bool {
    ball_hull_clear(start, end, GROUND_MASK, ignore)
}

pub(super) fn ball_hull_clear(start: Vec3, end: Vec3, mask: i32, ignore: i32) -> bool {
    let mut position = Vec3::default();
    let mut fraction = f64::NAN;
    let mut hit = false;
    let mut entity = -1;
    let mut start_solid = false;
    let _ = s2sdk::TraceHull(
        &start,
        &end,
        &Vec3::from([-BALL_CLEARANCE; 3]),
        &Vec3::from([BALL_CLEARANCE; 3]),
        mask,
        ignore,
        &mut position,
        &mut fraction,
        &mut hit,
        &mut entity,
        &mut start_solid,
    );
    !hit && !start_solid && fraction == 1.0
}
