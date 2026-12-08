// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use crate::{
    commands::Command,
    runtime::{EngineAction, football},
    s2sdk,
};
use plugify::{Str, Vec3};
use std::sync::{Mutex, atomic::Ordering::Relaxed};

#[derive(Default)]
struct World {
    spawns: bool,
    map_ball: bool,
    replacement: bool,
    ambiguous: bool,
    other_map: bool,
    scans: usize,
    ball_lookups: usize,
    sampled_ball: Option<i32>,
    ball_x: f32,
}

static WORLD: Mutex<World> = Mutex::new(World {
    spawns: false,
    map_ball: false,
    replacement: false,
    ambiguous: false,
    other_map: false,
    scans: 0,
    ball_lookups: 0,
    sampled_ball: None,
    ball_x: 0.0,
});

fn world<T>(f: impl FnOnce(&mut World) -> T) -> T {
    f(&mut WORLD.lock().unwrap())
}

unsafe extern "C" fn map() -> Str {
    Str::from_str(if world(|w| w.other_map) { "de_other" } else { "de_pitch" })
}
unsafe extern "C" fn by_class(prev: i32, name: &Str) -> i32 {
    if prev != -1 {
        return -1;
    }
    match name.as_str() {
        "info_player_counterterrorist" => {
            world(|w| w.scans += 1);
            810
        }
        "info_player_terrorist" => 811,
        _ => -1,
    }
}
unsafe extern "C" fn named(prev: i32, name: &Str) -> i32 {
    if name.as_str() != "funrounds_football" {
        return -1;
    }
    world(|w| {
        if prev == -1 {
            w.ball_lookups += 1;
        }
        match prev {
            -1 if w.map_ball && w.replacement && !w.ambiguous => 814,
            -1 if w.map_ball => 812,
            812 if w.map_ball && w.ambiguous => 814,
            _ => -1,
        }
    })
}
unsafe extern "C" fn class(handle: i32) -> Str {
    if matches!(handle, 812..=814) {
        Str::from_str("prop_physics_multiplayer")
    } else {
        unsafe { takeover_class(handle) }
    }
}
unsafe extern "C" fn valid(handle: i32) -> bool {
    match handle {
        812 => world(|w| w.map_ball && (!w.replacement || w.ambiguous)),
        814 => world(|w| w.map_ball && (w.replacement || w.ambiguous)),
        810 | 811 | 813 => true,
        _ => unsafe { takeover_valid(handle) },
    }
}
unsafe extern "C" fn field(entity: usize, class: &Str, key: &Str, index: i32) -> i64 {
    if (class.as_str(), key.as_str()) == ("SpawnPoint", "m_bEnabled") {
        i64::from(world(|w| w.spawns))
    } else {
        unsafe { takeover_get_schema(entity, class, key, index) }
    }
}
unsafe extern "C" fn origin(handle: i32) -> Vec3 {
    match handle {
        810 => Vec3::from([0., 0., 5.]),
        811 => Vec3::from([1200., 0., 5.]),
        813 => Vec3::from([world(|w| w.ball_x), 0., 14.]),
        812 | 814 => {
            world(|w| w.sampled_ball = Some(handle));
            Vec3::from([500., 0., 14.])
        }
        _ => Vec3::from([500., 0., 0.]),
    }
}
unsafe extern "C" fn client_origin(_: i32) -> Vec3 {
    Vec3::from([500., 0., 0.])
}
unsafe extern "C" fn in_game(slot: i32) -> bool {
    slot == 2
}
unsafe extern "C" fn team(_: i32) -> s2sdk::CSTeam {
    s2sdk::CSTeam::T
}
unsafe extern "C" fn model(_: i32) -> Str {
    Str::from_str("")
}
unsafe extern "C" fn mov(_: i32) -> s2sdk::MoveType {
    s2sdk::MoveType::Vphysics
}
unsafe extern "C" fn vec(_: usize, _: &Str, _: &Str, _: i32) -> Vec3 {
    Vec3::default()
}
unsafe extern "C" fn hull(
    _: &Vec3,
    end: &Vec3,
    _: &Vec3,
    _: &Vec3,
    _: i32,
    _: i32,
    pos: &mut Vec3,
    frac: &mut f64,
    hit: &mut bool,
    _: &mut i32,
    solid: &mut bool,
) -> bool {
    *pos = *end;
    *frac = 1.;
    *hit = false;
    *solid = false;
    false
}
unsafe extern "C" fn line(
    _: &Vec3,
    end: &Vec3,
    _: i32,
    _: i32,
    pos: &mut Vec3,
    frac: &mut f64,
    hit: &mut bool,
    _: &mut i32,
    solid: &mut bool,
) -> bool {
    *pos = Vec3 { z: 0., ..*end };
    *frac = 0.5;
    *hit = true;
    *solid = false;
    true
}

fn install() -> impl Drop {
    unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetCurrentMap = map;
            s2sdk::__s2sdk_GetEntityClassname = class;
            s2sdk::__s2sdk_FindEntityByClassname = by_class;
            s2sdk::__s2sdk_FindEntityByName = named;
            s2sdk::__s2sdk_IsValidEntHandle = valid;
            s2sdk::__s2sdk_GetEntSchema2 = field;
            s2sdk::__s2sdk_GetEntityAbsOrigin = origin;
            s2sdk::__s2sdk_GetEntityAbsVelocity = takeover_entity_velocity;
            s2sdk::__s2sdk_GetClientAbsOrigin = client_origin;
            s2sdk::__s2sdk_IsClientInGame = in_game;
            s2sdk::__s2sdk_GetClientTeam = team;
            s2sdk::__s2sdk_GetEntityMoveType = mov;
            s2sdk::__s2sdk_GetEntityModel = model;
            s2sdk::__s2sdk_GetEntSchemaVector3D2 = vec;
            s2sdk::__s2sdk_TraceHull = hull;
            s2sdk::__s2sdk_TraceLine = line;
        }
    }
}

fn fixture(modes: &str) -> (Runtime, ComposedImports) {
    let (mut rt, base) = composed_runtime(r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C"}]}"#);
    rt.controller = funrounds_core::v2::RoundController::new(
        Some(super::parse_test_config(modes).unwrap()),
        funrounds_core::Capabilities {
            football: true,
            ..rt.controller.capabilities()
        },
    )
    .unwrap();
    rt.faults = crate::fault::Faults::new(rt.controller.capabilities());
    (rt, base)
}

fn command(rt: &mut Runtime, args: &[&str]) -> Result<String, String> {
    let cmd = Command::parse(args).unwrap();
    rt.command(cmd, -1)
}

fn select(rt: &mut Runtime, seq: u64, warmup: bool) -> String {
    let key = rt.controller.round_key(seq);
    rt.round = Some(key);
    assert!(rt.select_round(key, warmup, true));
    rt.controller.current_mode().map_or("ordinary", |mode| mode.id.as_str()).into()
}

fn config(modes: &[(&str, Option<&str>)]) -> String {
    let modes = modes
        .iter()
        .map(|(id, strategy)| {
            let football = strategy.map_or_else(String::new, |strategy| {
                format!(r#","world":{{"football":{{"auto":"{strategy}","goal_grace_seconds":0}}}}"#)
            });
            format!(r#"{{"id":"{id}","enabled":true,"name":"{id}","description":"D"{football}}}"#)
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(r#"{{"schema_version":2,"modes":[{modes}]}}"#)
}

fn warm(rt: &mut Runtime) {
    assert_eq!(select(rt, 1, true), "ordinary");
    assert_eq!(world(|w| w.scans), 0);
}

#[test]
fn early_preview_does_not_freeze_absent_spawns_or_a_partial_pitch() {
    let _sdk = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for (strategy, early) in [("random_t", false), ("random_t", true), ("a", false), ("a", true)] {
        world(|w| {
            *w = World {
                spawns: strategy == "a" || !early,
                map_ball: strategy == "a" && !early,
                ..World::default()
            }
        });
        let (mut rt, _base) = fixture(&config(&[("pitch", Some(strategy))]));
        let _imports = install();
        warm(&mut rt);
        for _ in 0..2 {
            let preview = command(&mut rt, &["fr_list", "next"]).unwrap();
            assert_eq!(preview.contains("football_layout"), early);
            assert_eq!(world(|w| w.scans), 1);
        }
        let status = command(&mut rt, &["fr_status"]).unwrap();
        if early && strategy == "a" {
            assert!(status.contains("random_t=ready") && status.contains("A:no clear kickoff"));
        }
        world(|w| {
            w.spawns = true;
            w.map_ball = strategy == "a";
        });
        assert_eq!(select(&mut rt, 2, false), "pitch", "{strategy}, early={early}");
        assert_eq!(select(&mut rt, 3, false), "pitch");
        assert!(command(&mut rt, &["fr_list", "next"]).unwrap().contains("eligibility=eligible"));
        let status = command(&mut rt, &["fr_status"]).unwrap();
        assert!(status.contains("current=pitch") && status.contains("excluded=\n"));
        command(&mut rt, &["fr_next", "id", "pitch"]).unwrap();
        assert_eq!(select(&mut rt, 4, false), "pitch");
        assert_eq!(world(|w| w.scans), 1 + usize::from(early));
    }
}

#[test]
fn named_pick_can_recover_an_empty_pool_but_round_rechecks_keep_rotation_progress() {
    let _sdk = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    world(|w| *w = World::default());
    let (mut rt, _base) = fixture(&config(&[("pitch", Some("random_t"))]));
    let _imports = install();
    warm(&mut rt);
    assert_eq!(select(&mut rt, 2, false), "ordinary");
    assert_eq!(select(&mut rt, 3, false), "ordinary");
    assert_eq!(world(|w| w.scans), 2);
    assert!(command(&mut rt, &["fr_status"]).unwrap().contains("excluded=pitch:[football_layout]"));
    assert!(command(&mut rt, &["fr_next", "pitch"]).unwrap_err().contains("football_layout"));
    assert_eq!(world(|w| w.scans), 3);
    world(|w| w.spawns = true);
    command(&mut rt, &["fr_next", "pitch"]).unwrap();
    assert!(command(&mut rt, &["fr_list", "next"]).unwrap().contains("eligibility=eligible"));
    assert_eq!(select(&mut rt, 4, false), "pitch");
    assert_eq!(world(|w| w.scans), 4);
    drop(_imports);
    drop(_base);

    world(|w| *w = World::default());
    let (mut rt, _base) = fixture(&config(&[("alpha", None), ("beta", None), ("pitch", Some("random_t"))]));
    let _imports = install();
    warm(&mut rt);
    command(&mut rt, &["fr_next", "alpha"]).unwrap();
    assert_eq!(world(|w| w.scans), 0, "forcing another mode does not probe football");
    assert_eq!(select(&mut rt, 2, false), "alpha");
    command(&mut rt, &["fr_next", "random"]).unwrap();
    assert_eq!(world(|w| w.scans), 1);
    assert_eq!(select(&mut rt, 3, false), "beta");
    world(|w| w.spawns = true);
    assert_eq!(select(&mut rt, 4, false), "pitch", "alpha and beta were already taken from this cycle");
    assert_eq!(world(|w| w.scans), 3);
}

#[test]
fn rechecking_another_strategy_does_not_reset_an_active_ball_or_its_goal_sample() {
    let _sdk = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    world(|w| {
        *w = World {
            spawns: true,
            ball_x: -52.0,
            ..World::default()
        }
    });
    let (mut rt, _base) = fixture(&config(&[("random", Some("random_t")), ("site_a", Some("a"))]));
    let _imports = install();
    warm(&mut rt);
    command(&mut rt, &["fr_next", "id", "random"]).unwrap();
    assert_eq!(select(&mut rt, 2, false), "random");
    assert_eq!(world(|w| w.scans), 2, "the enabled A strategy is still missing at formal selection");
    let round = rt.controller.generation();
    assert!(rt.controller.freeze_end(rt.round.unwrap()));
    let Some(EngineAction::Football(action @ football::Action::Spawn { .. })) = rt.update_football(1.) else {
        panic!("expected owned ball kickoff")
    };
    rt.football.finish(action, Ok(football::Outcome::Spawned(813))).unwrap();
    assert!(rt.update_football(2.).is_none());

    // A later A layout borrows the map's ball, but the already confirmed RandomT pitch owns its ball.
    world(|w| w.map_ball = true);
    command(&mut rt, &["fr_next", "id", "site_a"]).unwrap();
    assert_eq!(world(|w| w.scans), 3);
    assert_eq!(rt.controller.generation(), round);
    world(|w| w.ball_x = -46.);
    assert!(matches!(rt.update_football(2.015625), Some(EngineAction::FootballGoal(r, s2sdk::CSRoundEndReason::TerroristWin)) if r == round));
    assert!(rt.update_football(2.03125).is_none(), "the existing goal claim survives the requery");

    // A tick reset on the same map discards confirmed layouts and old owned handles.
    rt.preferences = Some(crate::preferences::Preferences::test_empty());
    rt.last_tick = Some(100);
    let old_tick = TAKEOVER_TICK.swap(1, Relaxed);
    let _tick = RestoreImports(|| TAKEOVER_TICK.store(old_tick, Relaxed));
    world(|w| w.spawns = false);
    rt.observe_tick(Some("round_prestart"), None);
    assert!(rt.football.cleanup_action().is_none(), "must not delete an old handle on a reload");
    assert!(!rt.football.goal_claimed(round));
    assert_eq!(select(&mut rt, 3, false), "ordinary");
    assert_eq!(world(|w| w.scans), 4);
    world(|w| {
        w.spawns = true;
        w.other_map = true;
    });
    assert_eq!(select(&mut rt, 4, false), "site_a");
    assert_eq!(world(|w| w.scans), 5);
}

#[test]
fn queued_and_failed_reload_keep_the_expected_football_demand_and_manual_override() {
    let _sdk = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    world(|w| {
        *w = World {
            spawns: true,
            ..World::default()
        }
    });
    let (mut rt, _base) = fixture(&config(&[("live", None)]));
    let _imports = install();
    warm(&mut rt);
    assert_eq!(select(&mut rt, 2, false), "live");
    assert_eq!(world(|w| w.scans), 0);
    let tmp = std::env::temp_dir().join(format!("funrounds-football-reload-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let _cleanup = RestoreImports(|| {
        let _ = std::fs::remove_file(tmp.join("funrounds.jsonc"));
        let _ = std::fs::remove_dir(&tmp);
    });
    rt.config_path = tmp.join("funrounds.jsonc");
    rt.i18n_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../configs/i18n");
    let candidate =
        config(&[("site_a", Some("a"))]).replacen('{', r#"{"logging":{"file_level":"debug","console_level":"error","retention_days":7},"#, 1);
    std::fs::write(&rt.config_path, &candidate).unwrap();
    command(&mut rt, &["fr_reload"]).unwrap();
    assert!(rt.diagnostics(), "one DEBUG sink starts live sampling immediately");
    assert_eq!(crate::logging::settings().retention_days, 7);
    let preview = command(&mut rt, &["fr_list", "next"]).unwrap();
    assert!(preview.contains("site_a") && preview.contains("football_layout"));
    assert_eq!(world(|w| w.scans), 1);
    assert!(command(&mut rt, &["fr_list"]).unwrap().contains("live"));
    let status = command(&mut rt, &["fr_status"]).unwrap();
    assert!(
        status.contains("current=live")
            && status.contains("pending_reload=true")
            && status.contains("log_file_level=DEBUG log_console_level=ERROR")
            && status.contains("excluded=\n")
    );
    let rejected = candidate
        .replace(r#""name":"site_a""#, r#""name_key":"mode.missing_from_catalog""#)
        .replace(r#""file_level":"debug""#, r#""file_level":"critical""#);
    std::fs::write(&rt.config_path, rejected).unwrap();
    assert!(command(&mut rt, &["fr_reload"]).is_err());
    assert!(rt.diagnostics());
    let status = command(&mut rt, &["fr_status"]).unwrap();
    assert!(status.contains("current=live") && status.contains("log_file_level=DEBUG log_console_level=ERROR"));
    world(|w| w.map_ball = true);
    command(&mut rt, &["fr_next", "site_a"]).unwrap();
    assert_eq!(world(|w| w.scans), 2);
    assert_eq!(select(&mut rt, 3, false), "site_a");
    assert!(command(&mut rt, &["fr_status"]).unwrap().contains("pending_reload=false"));

    world(|w| w.spawns = false);
    std::fs::write(
        &rt.config_path,
        r#"{"schema_version":2,"modes":[{"id":"manual","enabled":true,"name":"M","description":"D","world":{
        "football":{"auto":"a","maps":{"DE_PITCH":{"kickoff":[600,0,14],
        "ct_goal":{"min":[-48,-48,0],"max":[48,48,72]},"t_goal":{"min":[1152,-48,0],"max":[1248,48,72]}}}}}}]}"#,
    )
    .unwrap();
    command(&mut rt, &["fr_reload"]).unwrap();
    assert!(!rt.diagnostics(), "returning both sinks above DEBUG stops sampling immediately");
    assert!(command(&mut rt, &["fr_list", "next"]).unwrap().contains("eligibility=eligible"));
    command(&mut rt, &["fr_next", "manual"]).unwrap();
    assert_eq!(select(&mut rt, 4, false), "manual");
    assert!(rt.controller.freeze_end(rt.round.unwrap()));
    assert!(matches!(
        rt.update_football(1.),
        Some(EngineAction::Football(football::Action::Spawn { .. }))
    ));
    assert_eq!(world(|w| w.scans), 2, "explicit map coordinates bypass automatic discovery");
}

#[test]
fn new_random_match_borrows_the_named_ball_confirmed_after_its_layout() {
    let _sdk = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for present_at_preview in [true, false] {
        world(|w| {
            *w = World {
                spawns: true,
                map_ball: present_at_preview,
                ..World::default()
            }
        });
        let (mut rt, _base) = fixture(&config(&[("random", Some("random_t")), ("site_a", Some("a"))]));
        let _imports = install();
        warm(&mut rt);
        command(&mut rt, &["fr_list", "next"]).unwrap();
        world(|w| w.map_ball = true);
        command(&mut rt, &["fr_next", "site_a"]).unwrap();
        assert_eq!(select(&mut rt, 2, false), "site_a");
        assert!(command(&mut rt, &["fr_status"]).unwrap().contains("map_ball=true"));
        let probes = world(|w| (w.scans, w.ball_lookups));
        command(&mut rt, &["fr_next", "id", "random"]).unwrap();
        assert_eq!(select(&mut rt, 3, false), "random");
        assert!(rt.controller.freeze_end(rt.round.unwrap()));
        let Some(EngineAction::Football(action @ football::Action::MoveMapBall { handle: 812, .. })) = rt.update_football(1.) else {
            panic!("the new match must use map ball 812 (present_at_preview={present_at_preview})");
        };
        rt.football.finish(action, Ok(football::Outcome::Reset)).unwrap();
        assert!(rt.update_football(2.).is_none(), "a successful kickoff moves the map ball only once");
        assert_eq!(world(|w| w.sampled_ball), Some(812));
        assert_eq!(world(|w| (w.scans, w.ball_lookups)), probes);
    }
}

#[test]
fn borrowed_ball_waits_for_a_unique_replacement_without_restarting_the_kickoff() {
    let _sdk = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    world(|w| {
        *w = World {
            spawns: true,
            map_ball: true,
            ..World::default()
        }
    });
    let (mut rt, _base) = fixture(&config(&[("pitch", Some("random_t"))]));
    let _imports = install();
    let old_tick = TAKEOVER_TICK.swap(100, Relaxed);
    let _tick = RestoreImports(|| TAKEOVER_TICK.store(old_tick, Relaxed));
    warm(&mut rt);
    assert_eq!(select(&mut rt, 2, false), "pitch");
    assert!(rt.controller.freeze_end(rt.round.unwrap()));
    let Some(EngineAction::Football(action @ football::Action::MoveMapBall { handle: 812, .. })) = rt.update_football(1.) else {
        panic!("expected the first map ball");
    };
    rt.football.finish(action, Ok(football::Outcome::Reset)).unwrap();
    world(|w| w.map_ball = false);
    assert!(rt.update_football(2.).is_none(), "a missing map ball is not replaced with an owned one");
    world(|w| {
        w.map_ball = true;
        w.ambiguous = true;
    });
    TAKEOVER_TICK.store(101, Relaxed);
    assert!(rt.update_football(2.01).is_none());
    assert_eq!(world(|w| w.ball_lookups), 2, "the match does not probe each frame");
    TAKEOVER_TICK.store(132, Relaxed);
    assert!(rt.update_football(3.).is_none());
    assert_eq!(world(|w| w.sampled_ball), None, "neither ambiguous ball is borrowed");
    world(|w| {
        w.ambiguous = false;
        w.replacement = true;
    });
    TAKEOVER_TICK.store(164, Relaxed);
    assert!(
        rt.update_football(4.).is_none(),
        "a replacement does not repeat the current match's kickoff"
    );
    assert_eq!(world(|w| w.sampled_ball), Some(814));
    assert_eq!(select(&mut rt, 3, false), "pitch");
    assert!(rt.controller.freeze_end(rt.round.unwrap()));
    assert!(matches!(
        rt.update_football(5.),
        Some(EngineAction::Football(football::Action::MoveMapBall { handle: 814, .. }))
    ));
    assert_eq!(world(|w| (w.scans, w.ball_lookups)), (1, 4));
}
