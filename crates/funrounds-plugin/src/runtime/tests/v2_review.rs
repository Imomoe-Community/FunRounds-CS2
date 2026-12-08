// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use crate::{
    damage,
    fault::Mechanism,
    runtime::{leases, rules},
    s2sdk,
};
use plugify::{Str, Vec3};
use std::sync::atomic::Ordering::Relaxed;

unsafe extern "C" fn relocation_team(slot: i32) -> s2sdk::CSTeam {
    if slot == 2 { s2sdk::CSTeam::T } else { s2sdk::CSTeam::CT }
}

unsafe extern "C" fn body_hull(_: usize, _: &Str, field: &Str, _: i32) -> Vec3 {
    if field.as_str() == "m_vecMins" {
        [-16.0, -16.0, 0.0].into()
    } else {
        [16.0, 16.0, 72.0].into()
    }
}

unsafe extern "C" fn ground_trace(
    _: i32,
    from: &Vec3,
    to: &Vec3,
    _: &Vec3,
    _: &Vec3,
    out: &mut Vec3,
    fraction: &mut f32,
    hit: &mut bool,
    _: &mut i32,
    _: &mut bool,
    normal: &mut Vec3,
) -> bool {
    *out = *to;
    if from.z > 0.0 && to.z < 0.0 {
        out.z = 0.0;
        *fraction = from.z / (from.z - to.z);
        *hit = true;
        normal.z = 1.0;
    } else {
        *fraction = 1.0;
    }
    true
}

unsafe extern "C" fn zero_angles(_: i32) -> Vec3 {
    Vec3::default()
}

unsafe extern "C" fn empty_event_string(_: usize, _: &Str) -> Str {
    Str::default()
}

unsafe extern "C" fn rule_event_slot(_: usize, field: &Str) -> i32 {
    if field.as_str() == "attacker" { 5 } else { 2 }
}

unsafe extern "C" fn event_health(_: usize, field: &Str) -> i32 {
    if field.as_str() == "health" { TAKEOVER_HEALTH.load(Relaxed) } else { 0 }
}

fn hit(damage_type: u32, amount: f32) -> damage::Damage {
    damage::Damage {
        victim: 200,
        attacker: -1,
        inflictor: -1,
        weapon_kind: 0,
        hit_group: 0,
        traced_head: false,
        amount,
        damage_type,
        weapon: -1,
        weapon_class: None,
        skip_plugin_rules: false,
    }
}

fn take_rules(runtime: &mut Runtime) -> Vec<rules::RulesAction> {
    runtime
        .engine_actions
        .extract_if(.., |action| matches!(action, EngineAction::Rules(_)))
        .map(|action| {
            let EngineAction::Rules(work) = action else { unreachable!() };
            work
        })
        .collect()
}

fn queue_direct_hit(runtime: &mut Runtime) -> rules::RulesAction {
    assert!(runtime.queue_rule_event(
        LivePlayer::resolve(2).unwrap(),
        LivePlayer::resolve(5),
        v2::RuleEvent::Hit {
            direct_firearm: true,
            lethal: false,
            health_loss: true
        },
        Default::default(),
    ));
    take_rules(runtime).pop().unwrap()
}

#[test]
fn rewind_leaves_a_chicken_at_the_vacated_departure_point() {
    assert_rewind_chicken(false, false);
}

#[test]
fn rewind_keeps_the_destination_and_chicken_if_heal_or_velocity_is_refused() {
    assert_rewind_chicken(true, false);
    assert_rewind_chicken(false, true);
}

fn assert_rewind_chicken(refuse_heal: bool, refuse_velocity: bool) {
    use std::sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize},
    };
    static MOTION: Mutex<([f32; 3], [f32; 3])> = Mutex::new(([0.0; 3], [0.0; 3]));
    static CHICKEN: Mutex<Option<Vec3>> = Mutex::new(None);
    static TELEPORTS: AtomicUsize = AtomicUsize::new(0);
    static HEALS: AtomicUsize = AtomicUsize::new(0);
    static REFUSE_HEAL: AtomicBool = AtomicBool::new(false);
    static REFUSE_VELOCITY: AtomicBool = AtomicBool::new(false);
    const HISTORY: ([f32; 3], [f32; 3]) = ([0.0, 0.0, 0.0], [10.0, 20.0, 30.0]);
    const DEPARTURE: ([f32; 3], [f32; 3]) = ([80.0, 0.0, 0.0], [1.0, 2.0, 3.0]);
    unsafe extern "C" fn origin(slot_or_pawn: i32) -> Vec3 {
        match slot_or_pawn {
            5 | 500 => [250.0, 0.0, 0.0].into(),
            700 => CHICKEN.lock().unwrap().unwrap(),
            _ => MOTION.lock().unwrap().0.into(),
        }
    }
    unsafe extern "C" fn velocity(_: i32) -> Vec3 {
        MOTION.lock().unwrap().1.into()
    }
    unsafe extern "C" fn schema(entity: usize, class: &Str, field: &Str, index: i32) -> i64 {
        match (entity, field.as_str()) {
            (_, "m_pCollision") => 1,
            (700, "m_bTakesDamage" | "m_iHealth") => 1,
            _ => unsafe { takeover_get_schema(entity, class, field, index) },
        }
    }
    unsafe extern "C" fn valid(handle: i32) -> bool {
        handle == 700 || unsafe { takeover_valid(handle) }
    }
    unsafe extern "C" fn create(_: &Str) -> i32 {
        700
    }
    unsafe extern "C" fn spawn(_: i32) {}
    unsafe extern "C" fn teleport(handle: i32, at: &Vec3, _: &Vec3, speed: &Vec3) {
        if handle == 700 {
            *CHICKEN.lock().unwrap() = Some(*at);
        } else {
            TELEPORTS.fetch_add(1, Relaxed);
            let mut motion = MOTION.lock().unwrap();
            motion.0 = (*at).into();
            if !REFUSE_VELOCITY.load(Relaxed) {
                motion.1 = (*speed).into();
            }
        }
    }
    unsafe extern "C" fn heal(slot: i32, hp: i32) {
        HEALS.fetch_add(1, Relaxed);
        if !REFUSE_HEAL.load(Relaxed) {
            unsafe { takeover_set_health(slot, hp) };
        }
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,"modes":[{"id":"composed","enabled":true,"name":"C","description":"C",
            "base":{"rules":[{"when":{"trigger":"on_hit","source":"enemy_damage"},
                "do":[{"action":"temporal_rewind","seconds_ago":1,"leave_chicken":true}]}]}}]}"#,
    );
    add_composed_second(&mut runtime);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientTeam = relocation_team;
            s2sdk::__s2sdk_IsFakeClient = formal53_fake_client; s2sdk::__s2sdk_GetClientEyeAngles = zero_angles;
            s2sdk::__s2sdk_GetClientAbsOrigin = origin; s2sdk::__s2sdk_GetEntityAbsOrigin = origin;
            s2sdk::__s2sdk_GetClientAbsVelocity = velocity;
            s2sdk::__s2sdk_GetEntSchema2 = schema; s2sdk::__s2sdk_GetEntSchemaVector3D2 = body_hull;
            imomoe_native_base::__imomoe_native_base_TracePlayerMovementHull = ground_trace;
            s2sdk::__s2sdk_IsValidEntHandle = valid; s2sdk::__s2sdk_FindEntityByClassname = no_external_chickens;
            s2sdk::__s2sdk_CreateEntityByName = create; s2sdk::__s2sdk_DispatchSpawn = spawn;
            s2sdk::__s2sdk_TeleportEntity = teleport; s2sdk::__s2sdk_SetClientHealth = heal;
        }
    };
    *MOTION.lock().unwrap() = HISTORY;
    *CHICKEN.lock().unwrap() = None;
    TELEPORTS.store(0, Relaxed);
    HEALS.store(0, Relaxed);
    REFUSE_HEAL.store(refuse_heal, Relaxed);
    REFUSE_VELOCITY.store(refuse_velocity, Relaxed);
    TAKEOVER_HEALTH.store(100, Relaxed);
    runtime.record_rewind_history(s2sdk::GetGameTime() - 1.0, 1);
    *MOTION.lock().unwrap() = DEPARTURE;
    TAKEOVER_HEALTH.store(80, Relaxed);
    let work = queue_direct_hit(&mut runtime);
    let _active = quick_defuse::ActiveRuntime::install(runtime);
    rules::execute(work);
    assert_eq!(HEALS.load(Relaxed), 1);
    assert_eq!(TELEPORTS.load(Relaxed), 1, "rewind never rubber-bands");
    assert_eq!(
        *MOTION.lock().unwrap(),
        (HISTORY.0, if refuse_velocity { DEPARTURE.1 } else { HISTORY.1 })
    );
    assert_eq!(*CHICKEN.lock().unwrap(), Some(DEPARTURE.0.into()));
    assert_eq!(TAKEOVER_HEALTH.load(Relaxed), if refuse_heal { 80 } else { 100 });
}

#[test]
fn pending_rewind_config_recovers_when_the_movement_hull_becomes_available() {
    use crate::imomoe_native_base as native;
    unsafe extern "C" fn ready() -> bool {
        true
    }
    unsafe extern "C" fn teleport(_: i32, _: &Vec3, _: &Vec3, _: &Vec3) {}
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(r#"{"schema_version":2,"modes":[{"id":"composed","enabled":true,"name":"C","description":"C"}]}"#);
    let caps = v2::Capabilities {
        temporal_rewind: false,
        ..runtime.controller.capabilities()
    };
    runtime.controller.set_capabilities(caps);
    runtime.faults = crate::fault::Faults::new(caps);
    runtime.capability_reasons.push("temporal_rewind: native:player_movement_hull".into());
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientEyePosition = zero_angles; s2sdk::__s2sdk_GetClientEyeAngles = zero_angles;
            s2sdk::__s2sdk_GetEntSchemaVector3D2 = body_hull; s2sdk::__s2sdk_TeleportEntity = teleport;
            imomoe_native_base::__imomoe_native_base_TracePlayerMovementHull = ground_trace;
        }
    };
    let _not_ready = unsafe {
        let previous = native::__imomoe_native_base_HasPlayerMovementHullSupport;
        native::__imomoe_native_base_HasPlayerMovementHullSupport = None;
        RestoreImports(move || native::__imomoe_native_base_HasPlayerMovementHullSupport = previous)
    };
    runtime
        .controller
        .queue_reload(
            r#"{"schema_version":2,"modes":[{"id":"composed","enabled":true,"name":"C","description":"C",
        "base":{"rules":[{"when":{"trigger":"on_hit","source":"enemy_damage"},"do":[{"action":"temporal_rewind","seconds_ago":1}]}]}}]}"#,
        )
        .unwrap();
    runtime.refresh_rewind_capability();
    assert!(!runtime.controller.capabilities().temporal_rewind);
    unsafe {
        native::__imomoe_native_base_HasPlayerMovementHullSupport = Some(ready);
    }
    runtime.refresh_rewind_capability();
    assert!(runtime.controller.capabilities().temporal_rewind);
    assert!(runtime.capability_reasons.is_empty());
}

mod teleport_geometry {
    use super::*;
    use crate::runtime::spatial_transfer::{along_view, behind_player, bullet_landing, historical_destination_clear, ring_landing};
    use funrounds_core::{ImpactLanding, RingLanding};
    use std::sync::{
        Mutex,
        atomic::{AtomicBool, AtomicI32},
    };

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Scene {
        Step,
        Drop,
        LowCeiling,
        Wall,
        Inside,
        Void,
        BulletCorner,
        BulletCeiling,
        BulletSky,
        Overlap,
        ChronoWall,
        PawnOverFloor,
        PawnOverVoid,
    }

    static SCENE: Mutex<Scene> = Mutex::new(Scene::Step);
    static SOLID_TEAMMATES: AtomicI32 = AtomicI32::new(1);
    static ENEMY_RULE: AtomicI32 = AtomicI32::new(-1);
    static SAME_TEAM: AtomicBool = AtomicBool::new(false);
    static BLOCK_GEOMETRY: AtomicBool = AtomicBool::new(false);
    static MASK_EXCLUSION: AtomicBool = AtomicBool::new(false);

    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == 2 || SAME_TEAM.load(Relaxed) {
            s2sdk::CSTeam::T
        } else {
            s2sdk::CSTeam::CT
        }
    }

    unsafe extern "C" fn find(name: &Str) -> u64 {
        match name.as_str() {
            "mp_solid_teammates" => 1,
            "sf_enemy_collision_follows_teammates" if ENEMY_RULE.load(Relaxed) >= 0 => 2,
            _ => 0,
        }
    }

    unsafe extern "C" fn value(handle: u64) -> Str {
        Str::from_str(
            &if handle == 1 {
                SOLID_TEAMMATES.load(Relaxed)
            } else {
                ENEMY_RULE.load(Relaxed)
            }
            .to_string(),
        )
    }

    unsafe extern "C" fn origin(handle: i32) -> Vec3 {
        if handle == 500 {
            [200.0, 0.0, if *SCENE.lock().unwrap() == Scene::Drop { 44.0 } else { 0.0 }].into()
        } else {
            Vec3::default()
        }
    }

    unsafe extern "C" fn schema(entity: usize, class: &Str, field: &Str, index: i32) -> i64 {
        match field.as_str() {
            "m_pCollision" => entity as i64,
            "m_nInteractsAs" | "m_nInteractsWith" => 1,
            "m_nInteractsExclude" => i64::from(entity == 500 && MASK_EXCLUSION.load(Relaxed)),
            _ => unsafe { takeover_get_schema(entity, class, field, index) },
        }
    }

    unsafe extern "C" fn trace(
        ignored: i32,
        from: &Vec3,
        to: &Vec3,
        _: &Vec3,
        max: &Vec3,
        out: &mut Vec3,
        fraction: &mut f32,
        hit: &mut bool,
        entity: &mut i32,
        solid: &mut bool,
        normal: &mut Vec3,
    ) -> bool {
        let scene = *SCENE.lock().unwrap();
        *out = *to;
        *fraction = 1.0;
        let mut contact = |point: Vec3, plane: [f32; 3], starts_inside| {
            *out = point;
            *fraction = if starts_inside { 0.0 } else { 0.5 };
            *hit = true;
            *normal = plane.into();
            *entity = 0;
            *solid = starts_inside;
        };
        if *from == *to {
            if matches!(scene, Scene::Overlap | Scene::ChronoWall | Scene::PawnOverFloor | Scene::PawnOverVoid) {
                contact(*from, [0.0; 3], true);
                *entity = 500;
            } else if scene == Scene::Inside || (scene == Scene::BulletCorner && from.x > 80.0) {
                contact(*from, [0.0; 3], true);
            }
        } else if max.z == 0.0 {
            match scene {
                Scene::ChronoWall => contact([190.0, 0.0, 64.0].into(), [-1.0, 0.0, 0.0], false),
                Scene::BulletCorner => contact([100.0, 0.0, 64.0].into(), [-1.0, 0.0, 0.0], false),
                Scene::BulletCeiling => contact([90.0, 0.0, 96.0].into(), [0.0, 0.0, -1.0], false),
                Scene::BulletSky => contact([90.0, 0.0, 700.0].into(), [0.0, 0.0, -1.0], false),
                Scene::Wall => contact(*from, [-1.0, 0.0, 0.0], false),
                // Low steps block the old feet-level ray but not a chest ray.
                Scene::Step if from.z.min(to.z) < 30.0 => contact(*from, [-1.0, 0.0, 0.0], false),
                _ => (),
            }
        } else if from.x == to.x && from.y == to.y && from.z > to.z && scene != Scene::Void {
            if matches!(scene, Scene::PawnOverFloor | Scene::PawnOverVoid) {
                if ignored != 500 && from.z >= 72.0 && to.z <= 72.0 {
                    contact(Vec3 { z: 72.0, ..*to }, [0.0, 0.0, 1.0], false);
                    *entity = 500;
                    return true;
                }
                if scene == Scene::PawnOverVoid {
                    return true;
                }
            }
            let (floor, normal) = match scene {
                Scene::Step => (20.0, [0.0, 0.0, 1.0]),
                Scene::Drop => (-12.0, [0.0, 0.4, 0.9165]),
                _ => (0.0, [0.0, 0.0, 1.0]),
            };
            if from.z < floor || (scene == Scene::LowCeiling && from.z >= 36.0) {
                contact(*from, [0.0; 3], true);
            } else if to.z <= floor {
                contact(Vec3 { z: floor, ..*to }, normal, false);
            }
        }
        true
    }

    unsafe extern "C" fn geometry(
        _: &Vec3,
        to: &Vec3,
        _: &Vec3,
        _: &Vec3,
        _: i32,
        _: i32,
        end: &mut Vec3,
        fraction: &mut f64,
        hit: &mut bool,
        _: &mut i32,
        solid: &mut bool,
    ) -> bool {
        *end = *to;
        *solid = BLOCK_GEOMETRY.load(Relaxed);
        *hit = *solid;
        *fraction = if *solid { 0.0 } else { 1.0 };
        *hit
    }

    unsafe extern "C" fn eye_position(_: i32) -> Vec3 {
        [0.0, 0.0, 64.0].into()
    }

    fn with_geometry(test: impl FnOnce(LivePlayer, LivePlayer)) {
        let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let (mut runtime, _base) =
            composed_runtime(r#"{"schema_version":2,"modes":[{"id":"composed","enabled":true,"name":"C","description":"C"}]}"#);
        add_composed_second(&mut runtime);
        let _sdk = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_GetClientTeam = team; s2sdk::__s2sdk_FindConVar = find; s2sdk::__s2sdk_GetConVarValue = value;
                s2sdk::__s2sdk_GetEntityAbsOrigin = origin; s2sdk::__s2sdk_GetClientEyeAngles = zero_angles;
                s2sdk::__s2sdk_GetClientEyePosition = eye_position;
                s2sdk::__s2sdk_GetEntSchema2 = schema; s2sdk::__s2sdk_GetEntSchemaVector3D2 = body_hull;
                s2sdk::__s2sdk_TraceHull = geometry; imomoe_native_base::__imomoe_native_base_TracePlayerMovementHull = trace;
            }
        };
        SOLID_TEAMMATES.store(1, Relaxed);
        SAME_TEAM.store(false, Relaxed);
        ENEMY_RULE.store(-1, Relaxed);
        BLOCK_GEOMETRY.store(false, Relaxed);
        MASK_EXCLUSION.store(false, Relaxed);
        test(LivePlayer::resolve(2).unwrap(), LivePlayer::resolve(5).unwrap());
    }

    #[test]
    fn overlap_respects_convars_and_masks_without_hiding_a_solid_wall() {
        with_geometry(|actor, _| {
            *SCENE.lock().unwrap() = Scene::Overlap;
            let at = Vec3::from([200.0, 0.0, 0.0]);
            let clear = || historical_destination_clear(actor, at).unwrap();
            SAME_TEAM.store(true, Relaxed);
            assert!(!clear(), "solid teammates");
            for mode in [0, 2] {
                SOLID_TEAMMATES.store(mode, Relaxed);
                SAME_TEAM.store(true, Relaxed);
                assert!(clear(), "teammates pass through in mode {mode}");
                SAME_TEAM.store(false, Relaxed);
                ENEMY_RULE.store(-1, Relaxed);
                assert!(!clear(), "enemies stay solid without ServerFixes");
                ENEMY_RULE.store(1, Relaxed);
                assert!(clear(), "ServerFixes makes enemies follow mode {mode}");
            }
            BLOCK_GEOMETRY.store(true, Relaxed);
            assert!(!clear(), "a pass-through pawn can still overlap solid geometry");
            BLOCK_GEOMETRY.store(false, Relaxed);
            SOLID_TEAMMATES.store(1, Relaxed);
            MASK_EXCLUSION.store(true, Relaxed);
            assert!(clear(), "one side's exclusion suffices with solid cvars");
        });
    }

    #[test]
    fn chrono_arrival_only_rejects_physically_blocking_pawns_and_world() {
        with_geometry(|actor, _| {
            *SCENE.lock().unwrap() = Scene::ChronoWall;
            let arrival = || along_view(actor, 300.0);
            SAME_TEAM.store(true, Relaxed);
            assert!(arrival().is_none(), "solid teammate overlaps the arrival");
            SOLID_TEAMMATES.store(0, Relaxed);
            assert_eq!(arrival().unwrap().origin, [173.0, 0.0, 64.0].into());
            SAME_TEAM.store(false, Relaxed);
            assert!(arrival().is_none(), "enemies block unless ServerFixes opts them in");
            ENEMY_RULE.store(1, Relaxed);
            assert!(arrival().is_some());
            BLOCK_GEOMETRY.store(true, Relaxed);
            assert!(arrival().is_none(), "NoBlock never bypasses a solid world trace");
        });
    }

    #[test]
    fn behind_target_finds_steps_dropoffs_and_low_ceilings_without_crossing_walls() {
        with_geometry(|actor, anchor| {
            for (scene, floor) in [(Scene::Step, 20.0), (Scene::Drop, -12.0), (Scene::LowCeiling, 0.0)] {
                *SCENE.lock().unwrap() = scene;
                assert_eq!(behind_player(actor, anchor), Some([136.0, 0.0, floor + 1.0].into()));
            }
            for scene in [Scene::Wall, Scene::Inside] {
                *SCENE.lock().unwrap() = scene;
                assert_eq!(behind_player(actor, anchor), None);
            }
        });
    }

    #[test]
    fn ring_uses_chest_height_and_requires_a_clear_supported_landing() {
        with_geometry(|actor, _| {
            let route = RingLanding {
                radius_units: [64.0; 2],
                floor_probe_units: 48.0,
                candidate_count: 1,
            };
            let land = || ring_landing(actor, actor, Vec3::default(), route, 0.0);
            *SCENE.lock().unwrap() = Scene::Step;
            assert_eq!(land(), Some([64.0, 0.0, 21.0].into()));
            *SCENE.lock().unwrap() = Scene::LowCeiling;
            assert_eq!(land(), Some([64.0, 0.0, 1.0].into()));
            for scene in [Scene::Wall, Scene::Void] {
                *SCENE.lock().unwrap() = scene;
                assert_eq!(land(), None);
            }
        });
    }

    #[test]
    fn a_pass_through_pawn_is_not_floor_support() {
        with_geometry(|actor, _| {
            SAME_TEAM.store(true, Relaxed);
            SOLID_TEAMMATES.store(0, Relaxed);
            let land = |floor_probe_units| {
                let route = RingLanding {
                    radius_units: [200.0; 2],
                    floor_probe_units,
                    candidate_count: 1,
                };
                ring_landing(actor, actor, [0.0, 0.0, 80.0].into(), route, 0.0)
            };
            *SCENE.lock().unwrap() = Scene::PawnOverVoid;
            assert_eq!(land(100.0), None, "a pawn over a pit cannot support teleport");
            *SCENE.lock().unwrap() = Scene::PawnOverFloor;
            assert_eq!(land(100.0), Some([200.0, 0.0, 1.0].into()), "land on the map floor, not the pawn");
            assert_eq!(land(60.0), None, "skipping a pawn must not extend the original probe range");
        });
    }

    #[test]
    fn bullet_impact_finds_floor_under_overhangs_and_backs_away_from_wall_corners() {
        with_geometry(|actor, _| {
            let route = ImpactLanding {
                max_distance_units: 1024.0,
                floor_probe_units: 64.0,
            };
            let land = |impact: Vec3| bullet_landing(actor, actor, Vec3::default(), [0.0, 0.0, 64.0].into(), impact, route);
            *SCENE.lock().unwrap() = Scene::BulletCeiling;
            assert_eq!(land([90.0, 0.0, 96.0].into()), Ok([90.0, 0.0, 1.0].into()));
            *SCENE.lock().unwrap() = Scene::BulletCorner;
            assert_eq!(land([100.0, 0.0, 64.0].into()), Ok([75.0, 0.0, 1.0].into()));
            *SCENE.lock().unwrap() = Scene::BulletSky;
            assert_eq!(land([90.0, 0.0, 700.0].into()), Err("impact_no_supported_clearance"));
        });
    }
}

#[test]
fn behind_chicken_shares_fire_gate_in_either_step_order_and_rejects_external_owner() {
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64};
    static CHICKEN_MODEL: AtomicBool = AtomicBool::new(false);
    static CAMERA: AtomicBool = AtomicBool::new(false);
    static PROP: AtomicBool = AtomicBool::new(false);
    static C4_PROP: AtomicBool = AtomicBool::new(false);
    static SIDE_MODEL_READ: AtomicBool = AtomicBool::new(false);
    static SWITCH_DURING_SIDE_SPAWN: AtomicBool = AtomicBool::new(false);
    static LOSE_LIFE_DURING_SIDE_SPAWN: AtomicBool = AtomicBool::new(false);
    static SWITCHED_WEAPON: AtomicBool = AtomicBool::new(false);
    static SIDE_PROP: AtomicBool = AtomicBool::new(false);
    static REFUSE_SIDE_REMOVAL: AtomicBool = AtomicBool::new(false);
    static C4_PARENT: AtomicI32 = AtomicI32::new(-1);
    static C4_MODE: AtomicI64 = AtomicI64::new(0);
    static C4_COLOR: AtomicI64 = AtomicI64::new(-1);
    static PROPS_CREATED: AtomicI32 = AtomicI32::new(0);
    static VIEW: AtomicI32 = AtomicI32::new(-1);
    static RENDER_MODE: AtomicI64 = AtomicI64::new(0);
    static COLOR: AtomicI64 = AtomicI64::new(-1);
    static ACTOR: std::sync::Mutex<Vec3> = std::sync::Mutex::new(Vec3 { x: 0.0, y: 0.0, z: 0.0 });
    const CHICKEN: &str = "models/chicken/chicken.vmdl";

    unsafe extern "C" fn valid(handle: i32) -> bool {
        match handle {
            700 => CAMERA.load(Relaxed),
            701 => PROP.load(Relaxed),
            702 => C4_PROP.load(Relaxed),
            703 => SIDE_PROP.load(Relaxed),
            124 => true,
            _ => unsafe { takeover_valid(handle) },
        }
    }
    unsafe extern "C" fn create(name: &Str) -> i32 {
        match name.as_str() {
            "custom_player_camera" => {
                CAMERA.store(true, Relaxed);
                700
            }
            "prop_dynamic" => match PROPS_CREATED.fetch_add(1, Relaxed) {
                0 => {
                    PROP.store(true, Relaxed);
                    701
                }
                1 if SWITCH_DURING_SIDE_SPAWN.load(Relaxed) => {
                    SIDE_PROP.store(true, Relaxed);
                    703
                }
                1 | 2 => {
                    C4_PROP.store(true, Relaxed);
                    702
                }
                _ => -1,
            },
            _ => -1,
        }
    }
    unsafe extern "C" fn remove(handle: i32) {
        if handle == 700 {
            CAMERA.store(false, Relaxed);
        }
        if handle == 701 {
            PROP.store(false, Relaxed);
        }
        if handle == 702 {
            C4_PROP.store(false, Relaxed);
        }
        if handle == 703 && !REFUSE_SIDE_REMOVAL.load(Relaxed) {
            SIDE_PROP.store(false, Relaxed);
        }
    }
    unsafe extern "C" fn spawn(_: i32) {}
    unsafe extern "C" fn spawn_prop(handle: i32, _: &plugify::Arr<Str>, _: &plugify::Arr<plugify::Var>) {
        if handle == 703 {
            SWITCHED_WEAPON.store(true, Relaxed);
        }
    }
    unsafe extern "C" fn input(_: i32, _: &Str, _: i32, _: i32, _: &plugify::Var, _: s2sdk::FieldType, _: i32) {}
    unsafe extern "C" fn origin(handle: i32) -> Vec3 {
        if handle == 500 {
            [200.0, 0.0, 0.0].into()
        } else {
            *ACTOR.lock().unwrap()
        }
    }
    unsafe extern "C" fn teleport(handle: i32, position: &Vec3, _: &Vec3, _: &Vec3) {
        if handle == 200 {
            *ACTOR.lock().unwrap() = *position;
        }
    }
    unsafe extern "C" fn schema(entity: usize, class: &Str, field: &Str, index: i32) -> i64 {
        match (entity, field.as_str()) {
            (_, "m_pCollision") => 1,
            (_, "m_pCameraServices") => entity as i64,
            (700, "m_nCameraMode") => 3,
            (700, "m_bClipCameraOffset") => 1,
            (500, "m_nRenderMode") => RENDER_MODE.load(Relaxed),
            (500, "m_clrRender") => COLOR.load(Relaxed),
            (124, "m_nRenderMode") => C4_MODE.load(Relaxed),
            (124, "m_clrRender") => C4_COLOR.load(Relaxed),
            _ => unsafe { takeover_get_schema(entity, class, field, index) },
        }
    }
    unsafe extern "C" fn set_schema(entity: usize, _: &Str, field: &Str, value: i64, _: bool, _: i32) {
        match (entity, field.as_str()) {
            (500, "m_nRenderMode") => RENDER_MODE.store(value, Relaxed),
            (500, "m_clrRender") => COLOR.store(value, Relaxed),
            (124, "m_nRenderMode") => C4_MODE.store(value, Relaxed),
            (124, "m_clrRender") => C4_COLOR.store(value, Relaxed),
            _ => (),
        }
    }
    unsafe extern "C" fn get_handle(entity: usize, class: &Str, field: &Str, index: i32) -> i32 {
        match (entity, field.as_str()) {
            (500, "m_hViewEntity") => VIEW.load(Relaxed),
            (700, "m_hPawn" | "m_hFollowEntity") => 500,
            _ => unsafe { takeover_get_schema_entity_handle(entity, class, field, index) },
        }
    }
    unsafe extern "C" fn set_handle(entity: usize, _: &Str, field: &Str, value: i32, _: bool, _: i32) {
        if entity == 500 && field.as_str() == "m_hViewEntity" {
            VIEW.store(value, Relaxed);
        }
    }
    unsafe extern "C" fn vector(entity: usize, class: &Str, field: &Str, index: i32) -> Vec3 {
        match (entity, field.as_str()) {
            (700, "m_vecFollowOffset") => [0.0, 0.0, 16.0].into(),
            (700, "m_vecCameraOffset") => Vec3::default(),
            _ => unsafe { body_hull(entity, class, field, index) },
        }
    }
    unsafe extern "C" fn set_vector(_: usize, _: &Str, _: &Str, _: &Vec3, _: bool, _: i32) {}
    unsafe extern "C" fn camera_float(_: usize, _: &Str, _: &Str, _: i32) -> f64 {
        f64::from(funrounds_core::ThirdPersonSettings::default().return_strength)
    }
    unsafe extern "C" fn model(handle: i32) -> Str {
        Str::from_str(match handle {
            123 => {
                SIDE_MODEL_READ.store(true, Relaxed);
                if SWITCH_DURING_SIDE_SPAWN.load(Relaxed) {
                    "models/weapons/ak47.vmdl"
                } else {
                    ""
                }
            }
            702 => crate::chicken_entities::C4_MODEL,
            _ if CHICKEN_MODEL.load(Relaxed) => CHICKEN,
            _ => "models/player/test.vmdl",
        })
    }
    unsafe extern "C" fn set_model(handle: i32, model: &Str) {
        if handle == 500 {
            CHICKEN_MODEL.store(model.as_str() == CHICKEN, Relaxed);
        }
    }
    unsafe extern "C" fn classname(handle: i32) -> Str {
        Str::from_str(if handle == 124 { "weapon_c4" } else { "weapon_ak47" })
    }
    unsafe extern "C" fn weapons(slot: i32) -> plugify::Arr<i32> {
        plugify::Arr::from(if slot == 5 { vec![124] } else { vec![] })
    }
    unsafe extern "C" fn set_parent(prop: i32, parent: i32) {
        if prop == 702 {
            C4_PARENT.store(parent, Relaxed);
        }
    }
    unsafe extern "C" fn parent(prop: i32) -> i32 {
        if prop == 702 { C4_PARENT.load(Relaxed) } else { -1 }
    }
    unsafe extern "C" fn local_origin(_: i32, _: &Vec3) {}
    unsafe extern "C" fn active_weapon(slot: i32) -> i32 {
        match slot {
            5 if SWITCHED_WEAPON.load(Relaxed) => 124,
            5 => 123,
            _ => -1,
        }
    }
    unsafe extern "C" fn in_game(slot: i32) -> bool {
        if slot == 5 && LOSE_LIFE_DURING_SIDE_SPAWN.load(Relaxed) && SWITCHED_WEAPON.load(Relaxed) {
            return false;
        }
        unsafe { takeover_in_game(slot) }
    }
    unsafe extern "C" fn owner(_: i32) -> i32 {
        500
    }
    unsafe extern "C" fn model_scale(_: i32) -> f32 {
        1.0
    }
    unsafe extern "C" fn pose(_: i32, _: u8) -> bool {
        true
    }
    unsafe extern "C" fn footsteps(_: i32, _: bool) -> bool {
        true
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_string_vectors();
    crate::test_support::init_plugify_variants();
    for (chicken_first, switch_during_spawn, lose_life_during_spawn) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (true, true, false),
        (true, true, true),
    ] {
        let hold = r#"{"action":"target_control","effect":"hold","duration_seconds":4,"movement":false,"fire":true}"#;
        let chicken = r#"{"action":"temporary_chicken","duration_seconds":1}"#;
        let sequence = if chicken_first { [chicken, hold] } else { [hold, chicken] }.join(",");
        let source = r#"{"schema_version":2,"modes":[{"id":"composed","enabled":true,"name":"C","description":"C",
          "base":{"rules":[{"when":{"trigger":"on_hit","source":"enemy_damage"},"do":{"pick_branch":[
            {"id":"behind-chicken","weight":1,"do":[{"action":"spatial_transfer","route":"behind_target","target":"enemy"},@SEQUENCE@]},
            {"id":"heal","weight":1,"do":[{"action":"heal","fixed":5,"cap":"base_health"}]}]}}]}}]}"#
            .replace("@SEQUENCE@", &sequence);
        let (mut runtime, _base) = composed_runtime(&source);
        add_composed_second(&mut runtime);
        let _sdk = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_GetClientTeam = relocation_team; s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
                s2sdk::__s2sdk_GetClientEyeAngles = zero_angles; s2sdk::__s2sdk_GetEntityAbsAngles = zero_angles;
                s2sdk::__s2sdk_GetClientButtons = formal53_buttons; s2sdk::__s2sdk_GetClientActiveWeapon = active_weapon;
                s2sdk::__s2sdk_GetEntityOwner = owner; s2sdk::__s2sdk_GetEntityModelScale = model_scale;
                s2sdk::__s2sdk_GetClientWeapons = weapons; s2sdk::__s2sdk_GetEntityClassname = classname;
                s2sdk::__s2sdk_IsClientInGame = in_game;
                s2sdk::__s2sdk_GetEntityAngRotation = zero_angles; s2sdk::__s2sdk_GetEntityParent = parent;
                s2sdk::__s2sdk_SetEntityParent = set_parent; s2sdk::__s2sdk_SetEntityLocalOrigin = local_origin;
                s2sdk::__s2sdk_GetEntityAbsOrigin = origin; s2sdk::__s2sdk_TeleportEntity = teleport;
                s2sdk::__s2sdk_GetEntSchema2 = schema; s2sdk::__s2sdk_SetEntSchema2 = set_schema;
                s2sdk::__s2sdk_GetEntSchemaEnt2 = get_handle; s2sdk::__s2sdk_SetEntSchemaEnt2 = set_handle;
                s2sdk::__s2sdk_GetEntSchemaVector3D2 = vector; s2sdk::__s2sdk_SetEntSchemaVector3D2 = set_vector;
                s2sdk::__s2sdk_GetEntSchemaFloat2 = camera_float; s2sdk::__s2sdk_SetEntSchemaFloat2 = composed_write_flash;
                s2sdk::__s2sdk_GetEntityModel = model; s2sdk::__s2sdk_SetEntityModel = set_model;
                s2sdk::__s2sdk_IsValidEntHandle = valid; s2sdk::__s2sdk_CreateEntityByName = create;
                s2sdk::__s2sdk_DispatchSpawn = spawn; s2sdk::__s2sdk_DispatchSpawn2 = spawn_prop;
                s2sdk::__s2sdk_RemoveEntity = remove; s2sdk::__s2sdk_AcceptEntityInput = input;
                s2sdk::__s2sdk_GetHiddenTransmitEntities = formal53_get_hidden;
                s2sdk::__s2sdk_HideTransmitEntity = formal53_hide_transmit; s2sdk::__s2sdk_ShowTransmitEntity = formal53_show_transmit;
                imomoe_native_base::__imomoe_native_base_TracePlayerMovementHull = ground_trace;
                imomoe_native_base::__imomoe_native_base_SetPoseGraphAction = pose;
                imomoe_native_base::__imomoe_native_base_SetPlayerFootstepsSuppressed = footsteps;
            }
        };
        CHICKEN_MODEL.store(false, Relaxed);
        CAMERA.store(false, Relaxed);
        PROP.store(false, Relaxed);
        C4_PROP.store(false, Relaxed);
        SIDE_MODEL_READ.store(false, Relaxed);
        SWITCH_DURING_SIDE_SPAWN.store(switch_during_spawn, Relaxed);
        LOSE_LIFE_DURING_SIDE_SPAWN.store(lose_life_during_spawn, Relaxed);
        SWITCHED_WEAPON.store(false, Relaxed);
        SIDE_PROP.store(false, Relaxed);
        let refuse_side_removal = chicken_first && switch_during_spawn && !lose_life_during_spawn;
        REFUSE_SIDE_REMOVAL.store(refuse_side_removal, Relaxed);
        C4_PARENT.store(-1, Relaxed);
        C4_MODE.store(0, Relaxed);
        C4_COLOR.store(-1, Relaxed);
        PROPS_CREATED.store(0, Relaxed);
        VIEW.store(-1, Relaxed);
        RENDER_MODE.store(0, Relaxed);
        COLOR.store(-1, Relaxed);
        *ACTOR.lock().unwrap() = Vec3::default();
        TAKEOVER_HEALTH.store(100, Relaxed);
        let now = s2sdk::GetGameTime();
        let work = queue_direct_hit(&mut runtime);
        assert_eq!(work.actions.len(), 3);
        assert!(
            runtime
                .effects
                .get_mut(&5)
                .unwrap()
                .grant_attack_hold(now + 0.5, Mechanism::TargetAttackHold)
        );
        TAKEOVER_HEALTH.store(90, Relaxed);
        let fallback = queue_direct_hit(&mut runtime);
        assert!(matches!(fallback.actions.as_slice(), [v2::RuleAction::Heal { .. }]));
        let _active = quick_defuse::ActiveRuntime::install(runtime);
        rules::execute(work);
        quick_defuse::in_runtime(|runtime| {
            let effect = runtime.effects.get_mut(&5).unwrap();
            assert!(!effect.is_chicken(), "late external gate blocks the chicken step");
            assert_eq!(effect.hud_effects()[2].1, Some(now + 0.5), "late external gate blocks the hold step");
            effect.expire_recipe_holds(now + 0.5).unwrap();
        });

        TAKEOVER_HEALTH.store(100, Relaxed);
        let work = quick_defuse::in_runtime(queue_direct_hit);
        rules::execute(work);
        assert!(ACTOR.lock().unwrap().x > 100.0);
        if lose_life_during_spawn {
            assert!(SWITCHED_WEAPON.load(Relaxed));
            assert!(!SIDE_PROP.load(Relaxed), "a stale life still retires the pending side prop");
            assert_eq!(PROPS_CREATED.load(Relaxed), 2, "a stale life must not spawn a C4 accessory");
            continue;
        }
        quick_defuse::in_runtime(|runtime| {
            let effect = runtime.effects.get_mut(&5).unwrap();
            assert!(SIDE_MODEL_READ.load(Relaxed));
            assert_eq!(SWITCHED_WEAPON.load(Relaxed), switch_during_spawn);
            assert_eq!(PROPS_CREATED.load(Relaxed), if switch_during_spawn { 3 } else { 2 });
            assert_eq!(SIDE_PROP.load(Relaxed), refuse_side_removal, "retire a superseded side prop");
            assert_eq!(
                C4_PARENT.load(Relaxed),
                701,
                "a missing or changed side weapon must not skip the C4 mount"
            );
            assert!(
                effect.is_chicken(),
                "chicken first: {chicken_first}; accessory refusal must not cancel the transformation"
            );
            assert_eq!(effect.hud_effects()[2].1, Some(now + 4.0));
            assert_eq!(effect.recipe_resource_owner(leases::Resource::FireGate), Some(Mechanism::ChickenPose));

            REFUSE_SIDE_REMOVAL.store(false, Relaxed);
            TAKEOVER_GAME_TIME.store((now + 2.0).to_bits(), Relaxed);
            let result = effect.update_presentation(|| true);
            TAKEOVER_GAME_TIME.store(now.to_bits(), Relaxed);
            result.unwrap();
            assert!(!effect.is_chicken());
            assert!(!SIDE_PROP.load(Relaxed), "a refused side prop retirement retries on expiry");
            assert!(!C4_PROP.load(Relaxed), "the C4 accessory is retired with the transformation");
            assert!(effect.attack_hold(now + 2.0));
            assert_eq!(effect.recipe_resource_owner(leases::Resource::FireGate), Some(Mechanism::ChickenPose));
            effect.expire_recipe_holds(now + 4.0).unwrap();
            assert!(effect.recipe_resource_free(leases::Resource::FireGate));
        });
    }
}

#[test]
fn merged_unslotted_rules_track_cooldown_and_uses_by_pack_position() {
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for id in ["", r#""id":"shared","#] {
        let rule = r#"{ID"when":{"trigger":"on_fire"},"cooldown_seconds":5,"uses_per_life":2,
            "do":[{"action":"heal","fixed":1}]}"#
            .replace("ID", id);
        let source = r#"{"schema_version":2,"presets":{"second":{"rules_policy":"merge","rules":[RULE]}},
            "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"rules":[RULE]}}]}"#
            .replace("RULE", &rule);
        let (mut runtime, _base) = composed_runtime(&source);
        let _sdk = unsafe {
            mock_imports! { s2sdk::__s2sdk_IsFakeClient = formal53_fake_client; }
        };
        let actor = LivePlayer::resolve(2).unwrap();
        let task = runtime.combat_task(actor).unwrap();
        let fire = |runtime: &mut Runtime, now: f32| {
            TAKEOVER_GAME_TIME.store(now.to_bits(), Relaxed);
            runtime.queue_rule_event(actor, None, v2::RuleEvent::Fire, Default::default());
            take_rules(runtime).len()
        };
        assert_eq!(fire(&mut runtime, 10.0), 1);
        runtime.apply_rule_preset(task, "second", 20.0, 11.0).unwrap();
        assert_eq!(runtime.life_state(2).unwrap().rules.len(), 2);
        assert_eq!(fire(&mut runtime, 11.0), 1, "the new layer has no spent cooldown");
        assert_eq!(fire(&mut runtime, 12.0), 0);
        assert_eq!(fire(&mut runtime, 15.0), 1, "the base rule still has its second use");
        assert_eq!(fire(&mut runtime, 16.0), 1, "the new rule also has a second use");
        assert_eq!(fire(&mut runtime, 22.0), 0);
    }
    TAKEOVER_GAME_TIME.store(0.0f32.to_bits(), Relaxed);
}

#[test]
fn team_rule_sources_split_round_connection_budgets_but_named_slots_share_them() {
    use std::sync::atomic::AtomicBool;
    static IS_CT: AtomicBool = AtomicBool::new(false);
    unsafe extern "C" fn team(_: i32) -> s2sdk::CSTeam {
        if IS_CT.load(Relaxed) { s2sdk::CSTeam::CT } else { s2sdk::CSTeam::T }
    }
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,"modes":[{"id":"composed","name":"C","description":"C","enabled":true,
          "teams":{
            "t":{"rules":[
              {"when":{"trigger":"on_fire"},"cooldown_seconds":10,"uses_per_life":1,"limit_scope":"round_connection","do":[{"action":"heal","fixed":1}]},
              {"slot":"shared","when":{"trigger":"on_fire"},"cooldown_seconds":10,"uses_per_life":2,"limit_scope":"round_connection","do":[{"action":"heal","fixed":2}]}
            ]},
            "ct":{"rules":[
              {"when":{"trigger":"on_fire"},"cooldown_seconds":10,"uses_per_life":1,"limit_scope":"round_connection","do":[{"action":"heal","fixed":3}]},
              {"slot":"shared","when":{"trigger":"on_fire"},"cooldown_seconds":10,"uses_per_life":2,"limit_scope":"round_connection","do":[{"action":"heal","fixed":4}]}
            ]}
          }}]}"#,
    );
    IS_CT.store(false, Relaxed);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientTeam = team;
            s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
            s2sdk::__s2sdk_GetEventPlayerSlot = rule_event_slot;
            s2sdk::__s2sdk_GetEventString = empty_event_string;
        }
    };
    let fire = |runtime: &mut Runtime, now: f32| {
        TAKEOVER_GAME_TIME.store(now.to_bits(), Relaxed);
        runtime.queue_rule_event(LivePlayer::resolve(2).unwrap(), None, v2::RuleEvent::Fire, Default::default());
        take_rules(runtime)
            .into_iter()
            .map(|work| match work.actions.as_slice() {
                [v2::RuleAction::Heal { fixed: Some(amount), .. }] => *amount,
                _ => panic!("expected one heal"),
            })
            .collect::<Vec<_>>()
    };
    let assert_provenance = |runtime: &mut Runtime, is_t, order| {
        let mode = runtime.controller.current_mode().unwrap();
        let (_, sources) = v2::OverlayStack::team_base(mode, is_t).resolve_with_rule_sources(&mut runtime.rng);
        assert_eq!(runtime.birth_layers[&2].1.rule_sources, sources);
        assert!(
            sources
                .iter()
                .all(|source| source.priority == v2::OverlayPriority::Team && source.layer_order == order)
        );
    };
    assert_provenance(&mut runtime, true, 2);
    assert_eq!(fire(&mut runtime, 10.0), [1, 2]);
    let old = runtime.players.identity(2).unwrap();
    let round = runtime.controller.generation();
    TAKEOVER_PLAYER_ALIVE.store(false, Relaxed);
    TAKEOVER_HEALTH.store(0, Relaxed);
    runtime.event("player_death", 0);
    assert!(runtime.players.identity(2).is_none());
    IS_CT.store(true, Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Relaxed);
    TAKEOVER_HEALTH.store(90, Relaxed);
    runtime.spawn(2, 102, true);
    capture_test_life(&mut runtime, 2);
    let new = runtime.players.identity(2).unwrap();
    assert!(new.same_connection(old) && new != old);
    assert_eq!(runtime.controller.generation(), round);
    assert_provenance(&mut runtime, false, 3);
    assert_eq!(fire(&mut runtime, 11.0), [3], "CT gets its own unslotted cooldown and use");
    assert_eq!(fire(&mut runtime, 20.0), [4], "shared slot has one use left after T spent one");
    assert!(fire(&mut runtime, 31.0).is_empty());
    TAKEOVER_GAME_TIME.store(0.0f32.to_bits(), Relaxed);
}

#[test]
fn replacement_scope_cannot_bypass_the_slots_same_life_cooldown_or_quota() {
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for (original, replacement) in [("life", "round_connection"), ("round_connection", "life")] {
        for limit in [1, 2] {
            let source = r#"{"schema_version":2,"presets":{"replacement":{"rules":[
                {"slot":"pulse","when":{"trigger":"on_fire"},"limit_scope":"REPLACEMENT",
                    "uses_per_life":LIMIT,"do":[{"action":"heal","fixed":2}]}
                ]}},"modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"rules":[
                {"slot":"pulse","when":{"trigger":"on_fire"},"limit_scope":"ORIGINAL","cooldown_seconds":5,
                    "uses_per_life":LIMIT,"do":[{"action":"heal","fixed":1}]}
                ]}}]}"#
                .replace("ORIGINAL", original)
                .replace("REPLACEMENT", replacement)
                .replace("LIMIT", &limit.to_string());
            let (mut runtime, _base) = composed_runtime(&source);
            let _sdk = unsafe {
                mock_imports! { s2sdk::__s2sdk_IsFakeClient = formal53_fake_client; }
            };
            let actor = LivePlayer::resolve(2).unwrap();
            let task = runtime.combat_task(actor).unwrap();
            let fire = |runtime: &mut Runtime, now: f32| {
                TAKEOVER_GAME_TIME.store(now.to_bits(), Relaxed);
                runtime.queue_rule_event(actor, None, v2::RuleEvent::Fire, Default::default());
                take_rules(runtime)
            };
            assert_eq!(fire(&mut runtime, 10.0).len(), 1);
            runtime.apply_rule_preset(task, "replacement", 20.0, 11.0).unwrap();
            assert!(fire(&mut runtime, 11.0).is_empty(), "{original} -> {replacement} preserves cooldown");
            let after_cooldown = fire(&mut runtime, 15.0);
            assert_eq!(after_cooldown.len(), limit - 1, "{original} -> {replacement} preserves spent uses");
            assert!(fire(&mut runtime, 16.0).is_empty());
        }
    }
    TAKEOVER_GAME_TIME.store(0.0f32.to_bits(), Relaxed);
}

#[test]
fn rule_knockback_uses_probed_client_velocity_without_teleport() {
    rule_knockback(150, [110.0, 90.0, 40.0]);
}

#[test]
fn zero_knockback_admits_the_sequence_and_does_not_change_velocity() {
    rule_knockback(0, [20.0, -30.0, 40.0]);
}

fn rule_knockback(impulse: i32, expected_velocity: [f32; 3]) {
    use std::sync::Mutex;
    static VELOCITY: Mutex<Vec3> = Mutex::new(Vec3 { x: 20.0, y: -30.0, z: 40.0 });
    unsafe extern "C" fn origin(slot: i32) -> Vec3 {
        if slot == 2 { Vec3::default() } else { [3.0, 4.0, 100.0].into() }
    }
    unsafe extern "C" fn velocity(_: i32) -> Vec3 {
        *VELOCITY.lock().unwrap()
    }
    unsafe extern "C" fn set_velocity(slot: i32, velocity: &Vec3) {
        assert_eq!(slot, 5);
        *VELOCITY.lock().unwrap() = *velocity;
    }
    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == 2 { s2sdk::CSTeam::T } else { s2sdk::CSTeam::CT }
    }
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let source = r#"{"schema_version":2,"modes":[{"id":"composed","name":"C","description":"C","enabled":true,
          "base":{"rules":[{"when":{"trigger":"on_hit","source":"enemy_damage","require_health_loss":false},
            "do":[{"action":"knockback","impulse":IMPULSE},{"action":"heal","fixed":5}]}]}}]}"#;
    let (mut runtime, _base) = composed_runtime(&source.replace("IMPULSE", &impulse.to_string()));
    add_composed_second(&mut runtime);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientTeam = team; s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
            s2sdk::__s2sdk_GetClientAbsOrigin = origin; s2sdk::__s2sdk_GetClientAbsVelocity = velocity;
            s2sdk::__s2sdk_SetClientAbsVelocity = set_velocity;
        }
    };
    let _no_teleport = unsafe {
        let previous = s2sdk::__s2sdk_TeleportEntity;
        s2sdk::__s2sdk_TeleportEntity = None;
        RestoreImports(move || s2sdk::__s2sdk_TeleportEntity = previous)
    };
    *VELOCITY.lock().unwrap() = [20.0, -30.0, 40.0].into();
    assert!(runtime.queue_rule_event(
        LivePlayer::resolve(2).unwrap(),
        LivePlayer::resolve(5),
        v2::RuleEvent::Hit {
            direct_firearm: true,
            lethal: false,
            health_loss: false
        },
        rules::RuleReceipts {
            damage: Some(rules::RuleDamageReceipt { health_loss: 0 }),
            ..Default::default()
        },
    ));
    let [action] = take_rules(&mut runtime).try_into().ok().unwrap();
    let _active = quick_defuse::ActiveRuntime::install(runtime);
    rules::execute(action);
    assert_eq!(*VELOCITY.lock().unwrap(), expected_velocity.into());
    assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 95);
}

#[test]
fn inspect_pick_branch_knocks_back_the_aimed_enemy_without_a_damage_receipt() {
    use std::sync::Mutex;
    static VELOCITY: Mutex<Vec3> = Mutex::new(Vec3 { x: 20.0, y: -30.0, z: 40.0 });
    unsafe extern "C" fn inspect(pawn: i32) -> i32 {
        i32::from(pawn == 200)
    }
    unsafe extern "C" fn origin(slot: i32) -> Vec3 {
        if slot == 2 { Vec3::default() } else { [30.0, 40.0, 100.0].into() }
    }
    unsafe extern "C" fn pawn_origin(pawn: i32) -> Vec3 {
        unsafe { origin(if pawn == 200 { 2 } else { 5 }) }
    }
    unsafe extern "C" fn velocity(_: i32) -> Vec3 {
        *VELOCITY.lock().unwrap()
    }
    unsafe extern "C" fn set_velocity(slot: i32, velocity: &Vec3) {
        assert_eq!(slot, 5);
        *VELOCITY.lock().unwrap() = *velocity;
    }
    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == 2 { s2sdk::CSTeam::T } else { s2sdk::CSTeam::CT }
    }
    unsafe extern "C" fn eye(_: i32) -> Vec3 {
        [0.0, 0.0, 148.0].into()
    }
    unsafe extern "C" fn angles(_: i32) -> Vec3 {
        [0.0, 53.13, 0.0].into()
    }
    unsafe extern "C" fn schema(entity: usize, class: &Str, field: &Str, index: i32) -> i64 {
        if field.as_str() == "m_pCollision" {
            1
        } else {
            unsafe { takeover_get_schema(entity, class, field, index) }
        }
    }
    unsafe extern "C" fn hull(_: usize, _: &Str, field: &Str, _: i32) -> Vec3 {
        if field.as_str() == "m_vecMins" {
            [-16.0, -16.0, 0.0].into()
        } else {
            [16.0, 16.0, 72.0].into()
        }
    }
    unsafe extern "C" fn trace(
        _: i32,
        _: &Vec3,
        end: &Vec3,
        _: &Vec3,
        _: &Vec3,
        out: &mut Vec3,
        fraction: &mut f32,
        _: &mut bool,
        _: &mut i32,
        _: &mut bool,
        _: &mut Vec3,
    ) -> bool {
        *out = *end;
        *fraction = 1.0;
        true
    }
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,"presets":{"push":{"rules":[{
            "when":{"trigger":"on_inspect","with":"any_weapon"},"do":{"pick_branch":[
                {"id":"push","weight":1000000,"do":[{"action":"knockback","impulse":150}]},
                {"id":"heal","weight":1,"do":[{"action":"heal","fixed":5}]}
            ]}
        }]}},"modes":[{"id":"composed","name":"C","description":"C","enabled":true}]}"#,
    );
    add_composed_second(&mut runtime);
    let _sdk = unsafe {
        mock_imports! {
            imomoe_native_base::__imomoe_native_base_GetLookAtWeaponButtonState = inspect;
            imomoe_native_base::__imomoe_native_base_TracePlayerMovementHull = trace;
            s2sdk::__s2sdk_GetClientEyePosition = eye; s2sdk::__s2sdk_GetClientEyeAngles = angles;
            s2sdk::__s2sdk_GetEntSchema2 = schema; s2sdk::__s2sdk_GetEntSchemaVector3D2 = hull;
            s2sdk::__s2sdk_GetClientTeam = team; s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
            s2sdk::__s2sdk_GetEntityAbsOrigin = pawn_origin; s2sdk::__s2sdk_GetClientAbsOrigin = origin;
            s2sdk::__s2sdk_GetClientAbsVelocity = velocity; s2sdk::__s2sdk_SetClientAbsVelocity = set_velocity;
        }
    };
    *VELOCITY.lock().unwrap() = [20.0, -30.0, 40.0].into();
    let mut caps = runtime.controller.capabilities();
    caps.recipe_inspect = true;
    caps.recipe_inspect_target = true;
    runtime.controller.set_capabilities(caps);
    let task = runtime.combat_task(LivePlayer::resolve(2).unwrap()).unwrap();
    runtime.apply_rule_preset(task, "push", 3.0, 10.0).unwrap();
    runtime.update_rule_observers(11.0);
    let [work] = take_rules(&mut runtime).try_into().ok().unwrap();
    assert!(work.damage.is_none());
    assert_eq!(work.target.unwrap().player.slot, 5);
    assert!(matches!(work.actions.as_slice(), [v2::RuleAction::Knockback { .. }]));
    let _active = quick_defuse::ActiveRuntime::install(runtime);
    rules::execute(work);
    assert_eq!(*VELOCITY.lock().unwrap(), [110.0, 90.0, 40.0].into());
}

#[test]
fn parry_return_passes_configured_shield_overflow_to_the_native_callback() {
    use std::sync::atomic::AtomicI32;
    static ARMOR: AtomicI32 = AtomicI32::new(1);
    unsafe extern "C" fn armor(_: i32) -> i32 {
        ARMOR.load(Relaxed)
    }
    unsafe extern "C" fn set_armor(_: i32, value: i32) {
        ARMOR.store(value, Relaxed);
    }
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,"modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{
            "modifiers":{"armor":1},"mechanisms":{"energy_shield":{"damage_divisor":2,"overflow_damage":true}}
        }}]}"#,
    );
    add_composed_second(&mut runtime);
    let _sdk = unsafe {
        mock_imports! { s2sdk::__s2sdk_GetClientArmor = armor; s2sdk::__s2sdk_SetClientArmor = set_armor; }
    };
    ARMOR.store(1, Relaxed);
    let _active = quick_defuse::ActiveRuntime::install(runtime);
    let victim = LivePlayer::resolve(2).unwrap();
    let attacker = LivePlayer::resolve(5).unwrap();
    let context = damage::InternalDamageContext {
        victim: victim.pawn_handle,
        attacker: attacker.pawn_handle,
        inflictor: attacker.pawn_handle,
        weapon: -1,
        victim_slot: victim.slot,
        attacker_slot: attacker.slot,
        headshot: false,
        check_protection: true,
        suppress_lifesteal: true,
        random_heal: None,
        death_weapon: None,
    };
    let incoming = damage::Damage {
        attacker: context.attacker,
        inflictor: context.inflictor,
        skip_plugin_rules: true,
        ..hit(damage::DMG_BULLET, 10.0)
    };
    let mut multiplier = 0.0;
    let action = damage::with_test_damage_frame_token(10, || {
        damage::with_parry_return(context, || crate::damage_decision(incoming, &mut multiplier, &mut false))
    });
    assert_eq!(action, 0, "the shield only absorbs its configured capacity");
    assert_eq!(multiplier * 10.0, 8.0);
    assert_eq!(ARMOR.load(Relaxed), 0);
    quick_defuse::in_runtime(|runtime| assert_eq!(runtime.combat.lives[&2].1.shield(), Some(0)));
}

#[test]
fn lethal_hook_preserves_pre_hit_predicate_and_locks_hp_before_native_death() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (runtime, _base) = composed_runtime(
        r#"{
        "schema_version":2,
        "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"rules":[{
           "when":{"trigger":"on_lethal","sources":["fall"]},
           "if":{"self_min_health":25},"cooldown_seconds":1,"uses_per_life":1,
           "do":[{"action":"invulnerable","duration_seconds":2}]
        }]}}]
    }"#,
    );
    let _sdk = unsafe {
        mock_imports! { s2sdk::__s2sdk_IsFakeClient = formal53_fake_client; }
    };
    let _active = quick_defuse::ActiveRuntime::install(runtime);
    let mut scale = 1.0;
    let mut headshot = false;
    TAKEOVER_HEALTH.store(40, Relaxed);
    assert_eq!(crate::damage_decision(hit(damage::DMG_FALL, 31.0), &mut scale, &mut headshot), 0);
    assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 40);
    assert_eq!(crate::damage_decision(hit(damage::DMG_FALL, 40.0), &mut scale, &mut headshot), 1);
    assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 1);
    quick_defuse::in_runtime(|runtime| {
        let work = take_rules(runtime).pop().unwrap();
        assert_eq!(work.context.self_health, 40);
        assert!(runtime.players.identity(2).is_some(), "the death transition never ran");
    });
    TAKEOVER_HEALTH.store(40, Relaxed);
    assert_eq!(
        crate::damage_decision(hit(damage::DMG_FALL, 50.0), &mut scale, &mut headshot),
        0,
        "the first lock consumed the rule"
    );
}

#[test]
fn death_pick_branch_queues_a_corpse_revive() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,
            "modes":[{"id":"composed","enabled":true,"name":"C","description":"C","base":{"rules":[{
              "when":{"trigger":"on_death"},"uses_per_life":1,"do":{"pick_branch":[
                 {"id":"corpse","weight":1,"do":[{"action":"revive","at_death_spot":true}]}
              ]}
            }]}}]}"#,
    );
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
            s2sdk::__s2sdk_GetEventPlayerSlot = rule_event_slot; s2sdk::__s2sdk_GetEventString = empty_event_string;
        }
    };
    TAKEOVER_PLAYER_ALIVE.store(false, Relaxed);
    TAKEOVER_HEALTH.store(0, Relaxed);
    runtime.event("player_death", 0);
    let work = take_rules(&mut runtime).pop().unwrap();
    assert!(matches!(work.actions.as_slice(), [v2::RuleAction::Revive { .. }]));
    TAKEOVER_PAWN.store(0, Relaxed);
    let _active = quick_defuse::ActiveRuntime::install(runtime);
    rules::execute(work);
    quick_defuse::in_runtime(|runtime| {
        let mut actions = Vec::new();
        runtime.collect_respawn_actions(s2sdk::GetGameTime(), &mut actions);
        assert!(matches!(
            actions.as_slice(),
            [EngineAction::Respawn(respawn::Action::Personal(_, 102, 2, Some(_)))]
        ));
    });
}

#[test]
fn death_revive_uses_corpse_receipt_and_keeps_round_quota_across_respawn() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (runtime, _base) = composed_runtime(
        r#"{
        "schema_version":2,
        "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"rules":[
          {"id":"once","when":{"trigger":"on_death"},"uses_per_life":1,"limit_scope":"round_connection",
           "do":[{"action":"revive","at_death_spot":true}]},
          {"id":"each_life","when":{"trigger":"on_fire"},"uses_per_life":1,
           "do":[{"action":"heal","fixed":10}]}
        ]}}]
    }"#,
    );
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
            s2sdk::__s2sdk_GetEventPlayerSlot = rule_event_slot;
            s2sdk::__s2sdk_GetEventString = empty_event_string;
        }
    };
    let _active = quick_defuse::ActiveRuntime::install(runtime);
    for life in 0..2 {
        let work = quick_defuse::in_runtime(|runtime| {
            TAKEOVER_PLAYER_ALIVE.store(true, Relaxed);
            TAKEOVER_HEALTH.store(90, Relaxed);
            TAKEOVER_PAWN.store(200, Relaxed);
            if life == 1 {
                runtime.spawn(2, 102, true);
                capture_test_life(runtime, 2);
            }
            let alive = LivePlayer::resolve(2).unwrap();
            assert!(runtime.queue_rule_event(alive, None, v2::RuleEvent::Fire, Default::default()));
            assert!(!runtime.queue_rule_event(alive, None, v2::RuleEvent::Fire, Default::default()));
            assert_eq!(take_rules(runtime).len(), 1);
            TAKEOVER_PLAYER_ALIVE.store(false, Relaxed);
            TAKEOVER_HEALTH.store(0, Relaxed);
            runtime.event("player_death", 0);
            assert!(runtime.players.identity(2).is_none());
            let actions = take_rules(runtime);
            assert_eq!(actions.len(), usize::from(life == 0));
            if let Some(work) = actions.first() {
                assert!(work.current(runtime));
            }
            actions
        });
        for work in work {
            TAKEOVER_PAWN.store(0, Relaxed); // native corpse no longer exists at dispatch
            rules::execute(work);
            quick_defuse::in_runtime(|runtime| {
                let mut actions = Vec::new();
                runtime.collect_respawn_actions(s2sdk::GetGameTime(), &mut actions);
                let [EngineAction::Respawn(respawn::Action::Personal(dead, 102, 2, Some(origin)))] = actions.as_slice() else {
                    panic!("personal revive requires a queued, valid dead task");
                };
                assert!(runtime.players.validates_respawn(*dead, runtime.controller.generation()));
                assert_eq!([origin.x, origin.y, origin.z], [10.0, 20.0, 30.0]);
            });
        }
    }
}

#[test]
fn lethal_chain_damage_preserves_hit_center_after_the_victim_pawn_is_retired() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{
        "schema_version":2,
        "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"rules":[{
           "when":{"trigger":"on_hit","source":"any_player_damage","include_lethal":true},
           "do":[{"action":"chain_damage","fraction":0.5,"radius":100}]
        }]}}]
    }"#,
    );
    // Slot 7 is the nearby enemy; slot 5 is the surviving source with a distinct pawn.
    unsafe extern "C" fn third_pawn(slot: i32) -> usize {
        if slot == 7 { 700 } else { unsafe { takeover_current_pawn(slot) } }
    }
    unsafe extern "C" fn third_handle(handle: i32) -> bool {
        handle == 700 || unsafe { takeover_valid(handle) }
    }
    unsafe extern "C" fn third_controller(entity: usize, class: &Str, field: &Str, index: i32) -> i32 {
        if entity == 700 && field.as_str() == "m_hController" {
            107
        } else {
            unsafe { takeover_get_schema_entity_handle(entity, class, field, index) }
        }
    }
    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == 5 { s2sdk::CSTeam::CT } else { s2sdk::CSTeam::T }
    }
    add_composed_second(&mut runtime);
    runtime.players.connect(7);
    runtime.players.spawn(7, 1, 700).unwrap();
    runtime.controllers.insert(7, 107);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_IsFakeClient = formal53_fake_client; s2sdk::__s2sdk_GetClientTeam = team;
            s2sdk::__s2sdk_GetClientPawn = third_pawn; s2sdk::__s2sdk_IsValidEntHandle = third_handle;
            s2sdk::__s2sdk_GetEntSchemaEnt2 = third_controller; s2sdk::__s2sdk_GetEventInt = event_health;
        }
    };
    TAKEOVER_HEALTH.store(60, Relaxed);
    let victim = LivePlayer::resolve(2).unwrap();
    let attacker = LivePlayer::resolve(5).unwrap();
    damage::with_test_damage_frame_token(812, || {
        let receipt = runtime.recipe_hurt_receipt(
            &hit(damage::DMG_BLAST, 120.0),
            &crate::game::DamagePlayers {
                attacker: Some(attacker),
                victim: Some(victim),
            },
        );
        assert!(receipt.is_some());
        runtime.observe_recipe_hurt(receipt);
        TAKEOVER_HEALTH.store(0, Relaxed);
        TAKEOVER_PLAYER_ALIVE.store(false, Relaxed);
        runtime.settle_recipe_hurt(0, 2, 5);
    });
    runtime.track_player_death(2);
    TAKEOVER_PAWN.store(0, Relaxed);
    let work = take_rules(&mut runtime).pop().unwrap();
    let _active = quick_defuse::ActiveRuntime::install(runtime);
    rules::execute(work);
    quick_defuse::in_runtime(|runtime| {
        assert!(runtime.engine_actions.iter().any(|action| matches!(action, EngineAction::ChainDamage(_))));
    });
}

#[test]
fn delayed_damage_replay_fires_armor_only_hit_rules_without_health_loss() {
    use std::sync::atomic::AtomicI32;
    static ARMOR: AtomicI32 = AtomicI32::new(50);
    static VELOCITY: std::sync::Mutex<Vec3> = std::sync::Mutex::new(Vec3 { x: 10.0, y: 0.0, z: 40.0 });
    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == 5 { s2sdk::CSTeam::CT } else { s2sdk::CSTeam::T }
    }
    unsafe extern "C" fn armor(_: i32) -> i32 {
        ARMOR.load(Relaxed)
    }
    unsafe extern "C" fn event_int(_: usize, field: &Str) -> i32 {
        match field.as_str() {
            "health" => TAKEOVER_HEALTH.load(Relaxed),
            "dmg_armor" => 10,
            _ => 0,
        }
    }
    unsafe extern "C" fn origin(slot: i32) -> Vec3 {
        [if slot == 2 { 100.0 } else { 0.0 }, 0.0, 0.0].into()
    }
    unsafe extern "C" fn velocity(_: i32) -> Vec3 {
        *VELOCITY.lock().unwrap()
    }
    unsafe extern "C" fn set_velocity(_: i32, value: &Vec3) {
        *VELOCITY.lock().unwrap() = *value;
    }
    unsafe extern "C" fn native_damage(
        victim: i32,
        inflictor: i32,
        attacker: i32,
        _: &Vec3,
        _: &Vec3,
        amount: f32,
        kind: i32,
        weapon: i32,
        skip: bool,
    ) -> i32 {
        damage::with_test_damage_frame_token(708, || {
            let replay = damage::Damage {
                victim,
                inflictor,
                attacker,
                weapon,
                skip_plugin_rules: skip,
                ..hit(kind as u32, amount)
            };
            if damage::apply_internal_damage(&replay, &mut false, || false) != Some(0) {
                return -1;
            }
            ARMOR.fetch_sub(10, Relaxed);
            quick_defuse::in_runtime(|runtime| runtime.event("player_hurt", 0));
            0
        })
    }
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,"modes":[{"id":"composed","name":"C","description":"C","enabled":true,
          "base":{"mechanisms":{"delayed_damage":{}},"rules":[
            {"when":{"trigger":"on_hit","source":"enemy_damage","require_health_loss":false},"do":[{"action":"knockback","impulse":25}]},
            {"when":{"trigger":"on_hit","source":"enemy_damage","require_health_loss":true},"do":[{"action":"knockback","impulse":100}]}
          ]}}]}"#,
    );
    add_composed_second(&mut runtime);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientTeam = team; s2sdk::__s2sdk_GetClientArmor = armor;
            s2sdk::__s2sdk_GetEventInt = event_int; s2sdk::__s2sdk_GetEventPlayerSlot = rule_event_slot;
            s2sdk::__s2sdk_GetEventString = empty_event_string; s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
            s2sdk::__s2sdk_GetClientAbsOrigin = origin; s2sdk::__s2sdk_GetClientAbsVelocity = velocity;
            s2sdk::__s2sdk_SetClientAbsVelocity = set_velocity;
            imomoe_native_base::__imomoe_native_base_TakeEntityDamageWithWeapon = native_damage;
        }
    };
    ARMOR.store(50, Relaxed);
    *VELOCITY.lock().unwrap() = [10.0, 0.0, 40.0].into();
    let health = s2sdk::GetClientHealth(2);
    let players = crate::game::DamagePlayers {
        victim: LivePlayer::resolve(2),
        attacker: LivePlayer::resolve(5),
    };
    let contact = damage::Damage {
        attacker: 500,
        ..hit(damage::DMG_BLAST, 20.0)
    };
    let mut delayed = runtime.prepare_delayed_damage_with_heal(&contact, &players, 20.0, false, 0).unwrap();
    delayed.recipe_receipt = damage::with_test_damage_frame_token(707, || runtime.recipe_hurt_receipt(&contact, &players));
    assert!(delayed.recipe_receipt.is_some());
    let _active = quick_defuse::ActiveRuntime::install(runtime);
    delayed.execute(s2sdk::IsValidEntHandle).unwrap();

    let [work] = quick_defuse::in_runtime(take_rules).try_into().ok().unwrap();
    assert_eq!(work.damage.unwrap().health_loss, 0);
    assert!(matches!(work.actions.as_slice(), [v2::RuleAction::Knockback { impulse: 25.0 }]));
    rules::execute(work);
    assert_eq!(s2sdk::GetClientArmor(2), 40);
    assert_eq!(s2sdk::GetClientHealth(2), health);
    assert_eq!(*VELOCITY.lock().unwrap(), [35.0, 0.0, 40.0].into());
}

#[test]
fn chain_damage_branch_excludes_the_only_nearby_stale_donor_and_executes_the_fallback() {
    unsafe extern "C" fn valid(handle: i32) -> bool {
        matches!(handle, 104 | 700) || unsafe { takeover_valid(handle) }
    }
    unsafe extern "C" fn rebound(entity: usize, class: &Str, field: &Str, index: i32) -> i32 {
        if (entity, class.as_str(), field.as_str()) == (700, "CBasePlayerPawn", "m_hController") {
            104
        } else {
            unsafe { takeover_get_schema_entity_handle(entity, class, field, index) }
        }
    }
    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == 2 { s2sdk::CSTeam::T } else { s2sdk::CSTeam::CT }
    }
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,"modes":[{"id":"composed","name":"C","description":"C","enabled":true,
          "base":{"rules":[{"when":{"trigger":"on_hit","source":"enemy_damage"},"uses_per_life":1,
            "do":{"pick_branch":[
              {"id":"chain","weight":1000000,"do":[{"action":"chain_damage","fraction":0.5,"radius":100}]},
              {"id":"heal","weight":1,"do":[{"action":"heal","fixed":5,"cap":"base_health"}]}
            ]}}]}}]}"#,
    );
    add_composed_second(&mut runtime);
    runtime.players.connect(7);
    runtime.players.spawn(7, 1, 700).unwrap();
    runtime.controllers.insert(7, 107);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientPawn = third_player_pawn;
            s2sdk::__s2sdk_IsValidEntHandle = valid;
            s2sdk::__s2sdk_GetEntSchemaEnt2 = rebound;
            s2sdk::__s2sdk_GetClientTeam = team;
            s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
        }
    };
    let stale = LivePlayer::resolve(7).unwrap();
    assert_eq!(stale.pawn_controller_handle(), Some(104));
    assert!(runtime.combat_task(stale).is_none());
    let actor = LivePlayer::resolve(2).unwrap();
    let victim = LivePlayer::resolve(5).unwrap();
    let queue_hit = move |runtime: &mut Runtime| {
        runtime.queue_rule_event(
            actor,
            Some(victim),
            v2::RuleEvent::Hit {
                direct_firearm: true,
                lethal: false,
                health_loss: true,
            },
            rules::RuleReceipts {
                damage: Some(rules::RuleDamageReceipt { health_loss: 20 }),
                ..Default::default()
            },
        )
    };
    assert!(queue_hit(&mut runtime));
    let [work] = take_rules(&mut runtime).try_into().ok().unwrap();
    assert!(matches!(work.actions.as_slice(), [v2::RuleAction::Heal { .. }]));
    let _active = quick_defuse::ActiveRuntime::install(runtime);
    rules::execute(work);
    quick_defuse::in_runtime(|runtime| {
        assert_eq!(s2sdk::GetClientHealth(2), 95, "the sole use paid out the fallback");
        assert!(!runtime.engine_actions.iter().any(|action| matches!(action, EngineAction::ChainDamage(_))));
        assert!(!queue_hit(runtime));
    });
}

#[test]
fn hurt_joins_the_verified_shot_impact_and_excludes_an_unavailable_rewind_branch() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let source = r#"{
        "schema_version":2,
        "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"rules":[{
           "when":{"trigger":"on_hurt","source":"enemy_damage"},
           "do":{"pick_branch":[
                {"id":"rewind","weight":1000000,"do":[{"action":"temporal_rewind","seconds_ago":3}]},
                {"id":"impact","weight":1000000,"do":[{"action":"spatial_transfer","target":"self","route":"bullet_impact","bullet_impact":{"max_distance_units":RANGE,"floor_probe_units":128}}]}FALLBACK
           ]}
        }]}}]
    }"#;
    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == 5 { s2sdk::CSTeam::CT } else { s2sdk::CSTeam::T }
    }
    unsafe extern "C" fn eye(_: i32) -> Vec3 {
        Vec3::from([10.0, 20.0, 90.0])
    }
    unsafe extern "C" fn impact_slot(_: usize, _: &Str) -> i32 {
        5
    }
    unsafe extern "C" fn impact_float(_: usize, field: &Str) -> f32 {
        match field.as_str() {
            "x" => 400.0,
            "y" => 50.0,
            "z" => 35.0,
            _ => 0.0,
        }
    }
    unsafe extern "C" fn active_weapon(slot: i32) -> i32 {
        if slot == 5 { 123 } else { -1 }
    }
    unsafe extern "C" fn entity_owner(handle: i32) -> i32 {
        if handle == 123 { 500 } else { -1 }
    }
    unsafe extern "C" fn collision(entity: usize, class: &Str, field: &Str, index: i32) -> i64 {
        if field.as_str() == "m_pCollision" {
            1
        } else {
            unsafe { takeover_get_schema(entity, class, field, index) }
        }
    }
    unsafe extern "C" fn hull_bounds(_: usize, _: &Str, field: &Str, _: i32) -> Vec3 {
        if field.as_str() == "m_vecMins" {
            [-16.0, -16.0, 0.0].into()
        } else {
            [16.0, 16.0, 72.0].into()
        }
    }
    static HAS_FLOOR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
    static TRACE_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    static DESTINATION: std::sync::Mutex<Option<[f32; 3]>> = std::sync::Mutex::new(None);
    unsafe extern "C" fn trace(
        ignored: i32,
        start: &Vec3,
        end: &Vec3,
        mins: &Vec3,
        _: &Vec3,
        out: &mut Vec3,
        fraction: &mut f32,
        hit: &mut bool,
        _: &mut i32,
        start_solid: &mut bool,
        normal: &mut Vec3,
    ) -> bool {
        TRACE_CALLS.fetch_add(1, Relaxed);
        if mins.x == 0.0 {
            // A point trace starting at the attacker's eye only clears his
            // pawn if the attacker (not the hurt player) is the trace owner.
            *start_solid = ignored != 500;
            *out = [400.0, 50.0, 35.0].into();
            *normal = [-1.0, 0.0, 0.0].into();
            *hit = true;
        } else if start.z > end.z && HAS_FLOOR.load(Relaxed) {
            *out = [start.x, start.y, 0.0].into();
            *normal = [0.0, 0.0, 1.0].into();
            *hit = true;
        } else {
            *out = *end;
        }
        *fraction = if *hit { 0.5 } else { 1.0 };
        true
    }
    unsafe extern "C" fn teleport(pawn: i32, at: &Vec3, _: &Vec3, _: &Vec3) {
        if pawn == 200 {
            *DESTINATION.lock().unwrap() = Some((*at).into());
        }
    }
    unsafe extern "C" fn origin(pawn: i32) -> Vec3 {
        if pawn == 200
            && let Some(at) = *DESTINATION.lock().unwrap()
        {
            return at.into();
        }
        unsafe { takeover_entity_origin(pawn) }
    }
    for (in_range, has_floor) in [(true, true), (true, false), (false, true)] {
        HAS_FLOOR.store(has_floor, Relaxed);
        TRACE_CALLS.store(0, Relaxed);
        let can_land = in_range && has_floor;
        *DESTINATION.lock().unwrap() = None;
        let source = source.replace("RANGE", if in_range { "1000" } else { "32" }).replace(
            "FALLBACK",
            if can_land {
                ""
            } else {
                r#",{"id":"heal","weight":1,"do":[{"action":"heal","fixed":5}]}"#
            },
        );
        let (mut runtime, _base) = composed_runtime(&source);
        add_composed_second(&mut runtime);
        let _sdk = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_IsFakeClient = formal53_fake_client; s2sdk::__s2sdk_GetClientTeam = team;
                s2sdk::__s2sdk_GetClientEyePosition = eye; s2sdk::__s2sdk_GetEventPlayerSlot = impact_slot;
                s2sdk::__s2sdk_GetEventFloat = impact_float; s2sdk::__s2sdk_GetEntityOwner = entity_owner;
                s2sdk::__s2sdk_GetClientActiveWeapon = active_weapon;
                s2sdk::__s2sdk_GetEventInt = event_health;
                s2sdk::__s2sdk_GetEntSchema2 = collision; s2sdk::__s2sdk_GetEntSchemaVector3D2 = hull_bounds;
                s2sdk::__s2sdk_TeleportEntity = teleport; s2sdk::__s2sdk_GetEntityAbsOrigin = origin;
                imomoe_native_base::__imomoe_native_base_TracePlayerMovementHull = trace;
            }
        };
        runtime.capture_shot(5, "revolver");
        runtime.capture_fire_recipe(5, "revolver");
        damage::with_test_damage_frame_token(813, || {
            let receipt = runtime.recipe_hurt_receipt(
                &damage::Damage {
                    attacker: 500,
                    inflictor: 500,
                    weapon_kind: 1,
                    weapon: 123,
                    ..hit(damage::DMG_BULLET, 25.0)
                },
                &crate::game::DamagePlayers {
                    attacker: LivePlayer::resolve(5),
                    victim: LivePlayer::resolve(2),
                },
            );
            assert!(receipt.is_some());
            runtime.observe_recipe_hurt(receipt);
            TAKEOVER_HEALTH.store(65, Relaxed);
            runtime.settle_recipe_hurt(0, 2, 5);
        });
        assert!(take_rules(&mut runtime).is_empty(), "the shot's impact can arrive after player_hurt");
        runtime.bullet_impact(0);
        let tick = s2sdk::GetGameTickCount() + 1;
        let fires = runtime.take_fire_recipes(tick);
        runtime.finish_bullet_damage_rules(tick, &fires);
        let mut actions = take_rules(&mut runtime);
        assert_eq!(actions.len(), 1);
        let work = actions.pop().unwrap();
        assert!(work.context.bullet_impact);
        let impact = work.fire.unwrap().impact.unwrap();
        assert_eq!([impact.x, impact.y, impact.z], [400.0, 50.0, 35.0]);
        if can_land {
            assert!(matches!(
                work.actions.as_slice(),
                [v2::RuleAction::SpatialTransfer {
                    route: funrounds_core::SpatialRoute::BulletImpact,
                    ..
                }]
            ));
        } else {
            assert!(matches!(work.actions.as_slice(), [v2::RuleAction::Heal { .. }]));
            if in_range {
                assert!(
                    TRACE_CALLS.load(Relaxed) > 0,
                    "floor feasibility must be measured, not inferred from an impact receipt"
                );
            } else {
                assert_eq!(TRACE_CALLS.load(Relaxed), 0, "out-of-range impact must not reach landing traces");
            }
        }
        let _active = quick_defuse::ActiveRuntime::install(runtime);
        rules::execute(work);
        if can_land {
            let [x, y, z] = DESTINATION.lock().unwrap().expect("transfer must land through native dispatch");
            assert!(x < 400.0 && x > 350.0);
            assert_eq!(y, 50.0);
            assert!(z > 0.0);
        } else {
            assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 70);
            assert_eq!(*DESTINATION.lock().unwrap(), None);
        }
    }
}

#[test]
fn a_defusing_ct_blocks_grounded_transfers_at_selection_and_dispatch() {
    use serde_json::json;
    use std::sync::atomic::{AtomicI32, AtomicUsize};

    static CT: AtomicI32 = AtomicI32::new(2);
    static DEFUSING_PAWN: AtomicI32 = AtomicI32::new(-1);
    static TRACES: AtomicUsize = AtomicUsize::new(0);
    static TELEPORTS: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == CT.load(Relaxed) { s2sdk::CSTeam::CT } else { s2sdk::CSTeam::T }
    }
    unsafe extern "C" fn schema(entity: usize, class: &Str, field: &Str, index: i32) -> i64 {
        match (class.as_str(), field.as_str()) {
            ("CCSPlayerPawn", "m_bIsDefusing") => i64::from(entity as i32 == DEFUSING_PAWN.load(Relaxed)),
            ("CBaseEntity", "m_pCollision") => 1,
            _ => unsafe { takeover_get_schema(entity, class, field, index) },
        }
    }
    unsafe extern "C" fn bounds(_: usize, _: &Str, field: &Str, _: i32) -> Vec3 {
        if field.as_str() == "m_vecMins" {
            [-16.0, -16.0, 0.0].into()
        } else {
            [16.0, 16.0, 72.0].into()
        }
    }
    unsafe extern "C" fn origin(pawn: i32) -> Vec3 {
        if pawn == 500 { [200.0, 0.0, 0.0].into() } else { Vec3::default() }
    }
    unsafe extern "C" fn trace(
        _: i32,
        start: &Vec3,
        end: &Vec3,
        mins: &Vec3,
        _: &Vec3,
        out: &mut Vec3,
        fraction: &mut f32,
        hit: &mut bool,
        _: &mut i32,
        _: &mut bool,
        normal: &mut Vec3,
    ) -> bool {
        TRACES.fetch_add(1, Relaxed);
        if mins.x == 0.0 && start.z > 50.0 {
            *out = [400.0, 50.0, 35.0].into();
            *normal = [-1.0, 0.0, 0.0].into();
            *hit = true;
        } else if mins.x != 0.0 && start.z > end.z {
            *out = [start.x, start.y, 0.0].into();
            *normal = [0.0, 0.0, 1.0].into();
            *hit = true;
        } else {
            *out = *end;
        }
        *fraction = if *hit { 0.5 } else { 1.0 };
        true
    }
    unsafe extern "C" fn teleport(_: i32, _: &Vec3, _: &Vec3, _: &Vec3) {
        TELEPORTS.fetch_add(1, Relaxed);
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for (route, ct, pawn, target) in [
        ("near_origin", 2, 200, "self"),
        ("near_player", 2, 200, "enemy"),
        ("bullet_impact", 2, 200, "self"),
        ("swap", 2, 200, "enemy"),
        ("swap", 5, 500, "enemy"),
    ] {
        let mut transfer = json!({"action":"spatial_transfer","route":route,"target":target});
        match route {
            "near_origin" | "near_player" => transfer[route] = json!({"radius_units":[64,64],"floor_probe_units":32,"candidate_count":4}),
            "bullet_impact" => transfer[route] = json!({"max_distance_units":1000,"floor_probe_units":128}),
            _ => {}
        }
        let config = json!({"schema_version":2,"modes":[{"id":"composed","name":"C","description":"C","enabled":true,
        "base":{"rules":[{"when":{"trigger":"on_hurt","source":"enemy_damage"},"do":{"pick_branch":[
            {"id":"transfer","weight":1,"do":[transfer]},
            {"id":"heal","weight":1,"do":[{"action":"heal","fixed":5,"cap":"base_health"}]}
        ]}}]}}]});
        let (mut runtime, _base) = composed_runtime(&config.to_string());
        add_composed_second(&mut runtime);
        let _sdk = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_GetClientTeam = team; s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
                s2sdk::__s2sdk_GetEntSchema2 = schema; s2sdk::__s2sdk_GetEntSchemaVector3D2 = bounds;
                s2sdk::__s2sdk_GetEntityAbsOrigin = origin; s2sdk::__s2sdk_TeleportEntity = teleport;
                imomoe_native_base::__imomoe_native_base_TracePlayerMovementHull = trace;
            }
        };
        CT.store(ct, Relaxed);
        DEFUSING_PAWN.store(-1, Relaxed);
        TELEPORTS.store(0, Relaxed);
        let actor = LivePlayer::resolve(2).unwrap();
        let attacker = LivePlayer::resolve(5).unwrap();
        let fire = (route == "bullet_impact").then(|| super::super::shooting::FireReceipt {
            actor: super::super::recipes::Participant::capture(&runtime, attacker).unwrap(),
            serial: 1,
            weapon: 123,
            item_definition: 64,
            origin: [200.0, 0.0, 0.0].into(),
            eye: [200.0, 0.0, 80.0].into(),
            impact: Some([400.0, 50.0, 35.0].into()),
        });
        let select = |runtime: &mut Runtime| {
            assert!(
                runtime.queue_rule_event(
                    actor,
                    Some(attacker),
                    v2::RuleEvent::Hurt { direct_firearm: true },
                    rules::RuleReceipts { fire, ..Default::default() },
                ),
                "no branch admitted for {route}"
            );
            let [work] = take_rules(runtime).try_into().ok().unwrap();
            work
        };
        TAKEOVER_HEALTH.store(100, Relaxed); // The heal is infeasible, so a valid landing wins deterministically.
        let transfer = select(&mut runtime);
        assert!(matches!(transfer.actions.as_slice(), [v2::RuleAction::SpatialTransfer { .. }]));
        DEFUSING_PAWN.store(pawn, Relaxed);
        TAKEOVER_HEALTH.store(90, Relaxed);
        TRACES.store(0, Relaxed);
        let heal = select(&mut runtime);
        assert!(
            matches!(heal.actions.as_slice(), [v2::RuleAction::Heal { .. }]),
            "defusing must exclude {route} before the draw"
        );
        assert_eq!(TRACES.load(Relaxed), 0, "a defusing pawn does not reach the landing traces");
        let _active = quick_defuse::ActiveRuntime::install(runtime);
        rules::execute(transfer);
        assert_eq!(TELEPORTS.load(Relaxed), 0, "defusing after the draw must cancel {route}");
        rules::execute(heal);
        assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 95);
    }
}

#[test]
fn failed_timed_buff_rolls_back_and_an_ammo_buff_never_replaces_spawn_weapons() {
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{
        "schema_version":2,
        "presets":{
            "scale":{"modifiers":{"armor":125,"body_scale":1.5,"damage_taken_multiplier":{"mul":0.5}},"mechanisms":{"energy_shield":false},"visual":{"fov":110}},
            "decay":{"mechanisms":{"health_decay":{"interval":2,"percent":10,"floor_percent":50}}},
            "ammo":{"loadout":{"ammo":"reserve"}}
        },
        "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{
           "modifiers":{"armor":100},"mechanisms":{"energy_shield":{"recharge_interval_seconds":2,"recharge_amount":1,"restore_health_on_recharge":false}},
           "loadout":{"clear":true,"weapons":{"pick":[{"from":["ak47","m4a1"],"per_slot":true}],"draw":"per_spawn"}
        }}}]
    }"#,
    );
    unsafe extern "C" fn rejected_view(entity: usize, class: &Str, field: &Str, index: i32) -> i64 {
        if field.as_str() == "m_iDesiredFOV" && f32::from_bits(DROP_SCALE.load(Relaxed)) == 1.5 {
            i64::MAX // an invalid view snapshot after the model-scale write completed
        } else {
            unsafe { takeover_get_schema(entity, class, field, index) }
        }
    }
    static ARMOR: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(60);
    unsafe extern "C" fn armor(_: i32) -> i32 {
        ARMOR.load(Relaxed)
    }
    unsafe extern "C" fn set_armor(_: i32, value: i32) {
        ARMOR.store(value, Relaxed);
    }
    ARMOR.store(60, Relaxed);
    DROP_SCALE.store(1.0f32.to_bits(), Relaxed);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetEntityModelScale = drop_test_scale; s2sdk::__s2sdk_SetEntityModelScale = drop_test_set_scale;
            s2sdk::__s2sdk_GetEntSchema2 = rejected_view;
            s2sdk::__s2sdk_GetClientArmor = armor; s2sdk::__s2sdk_SetClientArmor = set_armor;
        }
    };
    let player = LivePlayer::resolve(2).unwrap();
    let task = runtime.combat_task(player).unwrap();
    let life = &mut runtime.combat.lives.get_mut(&2).unwrap().1;
    life.lose_native_armor(20);
    assert_eq!(life.recharge(30.0, 90, |_| {}), Some(81));
    assert!(
        runtime.apply_rule_preset(task, "scale", 60.0, 10.0).is_err(),
        "the view snapshot fails after the model scale was installed"
    );
    assert_eq!(f32::from_bits(DROP_SCALE.load(Relaxed)), 1.0);
    assert_eq!(runtime.public_properties.model_scale_snapshot(200), None);
    assert_eq!(runtime.birth_layers[&2].2.modifiers.body_scale, None);
    assert_eq!(runtime.life_state(2).unwrap().modifiers.damage_taken_multiplier, 1.0);

    assert_eq!(ARMOR.load(Relaxed), 60, "rollback restores damaged native armor, not the base pack's 100");
    let life = &mut runtime.combat.lives.get_mut(&2).unwrap().1;
    assert_eq!(life.shield(), Some(81), "a rejected overlay must not restore the full shield");
    assert_eq!(life.recharge(31.99, 90, |_| {}), None);
    assert_eq!(life.recharge(32.0, 90, |_| {}), Some(82), "the original absolute deadline must survive");

    runtime.apply_rule_preset(task, "decay", 10.0, 10.0).unwrap();
    runtime.effects.get_mut(&2).unwrap().update_classic(player, 11.0, false).unwrap();
    assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 90);
    runtime.apply_rule_preset(task, "ammo", 5.0, 11.0).unwrap();
    assert_eq!(runtime.life_state(2).unwrap().loadout.ammo, funrounds_core::Ammo::Reserve);
    assert!(
        runtime
            .engine_actions
            .iter()
            .all(|action| !matches!(action, EngineAction::OverlayLoadout(..)))
    );
    runtime.effects.get_mut(&2).unwrap().update_classic(player, 12.0, false).unwrap();
    let after = TAKEOVER_HEALTH.load(Relaxed);
    assert!(after < 90, "ammo changes must neither restart nor disable the active decay");
    runtime.expire_rule_buffs(20.0);
    runtime.effects.get_mut(&2).unwrap().update_classic(player, 20.0, false).unwrap();
    assert_eq!(TAKEOVER_HEALTH.load(Relaxed), after);
    assert_eq!(runtime.life_state(2).unwrap().loadout.ammo, funrounds_core::Ammo::Inherit);
    assert!(
        runtime
            .engine_actions
            .iter()
            .all(|action| !matches!(action, EngineAction::OverlayLoadout(..)))
    );
}

#[test]
fn alive_bound_team_aura_revokes_every_receiver_when_the_source_departs() {
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    unsafe extern "C" fn team_event(_: usize, field: &Str) -> i32 {
        match field.as_str() {
            "oldteam" => 2,
            "team" => 3,
            _ => 0,
        }
    }
    for departure in ["player_death", "player_team", "player_disconnect"] {
        let (mut runtime, _base) = composed_runtime(
            r#"{
            "schema_version":2,
            "presets":{
                "marker":{"modifiers":{"damage_multiplier":{"mul":1.1}}},
                "aura":{"modifiers":{"damage_taken_multiplier":{"mul":0.75}}}
            },
            "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"grants":[{
                "id":"aura","select":{"kind":"per_team","count":1},"lifecycle":"alive_bound",
                "payload":{"self_pool":["marker"],"team_aura_pool":["aura"],"aura_include_self":true}
            }]}]
        }"#,
        );
        let _sdk = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_GetEventPlayerSlot = rule_event_slot; s2sdk::__s2sdk_GetEventInt = team_event;
                s2sdk::__s2sdk_GetEventString = empty_event_string;
            }
        };
        add_composed_second(&mut runtime);
        runtime.schedule_personal_round();
        runtime.update_personal_round(s2sdk::GetGameTime());
        assert_eq!(runtime.life_state(2).unwrap().modifiers.damage_taken_multiplier, 0.75);
        assert_eq!(runtime.life_state(5).unwrap().modifiers.damage_taken_multiplier, 0.75);
        let source = [2, 5]
            .into_iter()
            .find(|slot| runtime.life_state(*slot).unwrap().modifiers.damage_multiplier > 1.0)
            .unwrap();
        unsafe extern "C" fn source_slot(event: usize, field: &Str) -> i32 {
            if field.as_str() == "attacker" { -1 } else { event as i32 }
        }
        let _event = unsafe {
            mock_imports! { s2sdk::__s2sdk_GetEventPlayerSlot = source_slot; }
        };
        let survivor = if source == 2 { 5 } else { 2 };
        runtime.event(departure, source as usize);
        assert_eq!(
            runtime.life_state(survivor).unwrap().modifiers.damage_taken_multiplier,
            1.0,
            "departure={departure}"
        );
    }
}

#[test]
fn chicken_blast_marks_only_the_attributing_participants_headshot_policy() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{
        "schema_version":2,
        "chicken":{},
        "modes":[{"id":"composed","name":"C","description":"C","enabled":true,
            "world":{"ordinary_chickens":true},
            "teams":{"ct":{"modifiers":{"headshots":"only"}}}}]
    }"#,
    );
    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == 5 { s2sdk::CSTeam::CT } else { s2sdk::CSTeam::T }
    }
    let _sdk = unsafe {
        mock_imports! { s2sdk::__s2sdk_GetClientTeam = team; }
    };
    add_composed_second(&mut runtime);
    runtime
        .ordinary_chickens
        .entities
        .track_explosion(2048, runtime.controller.generation(), -17);
    let _active = quick_defuse::ActiveRuntime::install(runtime);
    for (attacker, expected) in [(200, false), (500, true)] {
        let mut scale = 1.0;
        let mut headshot = !expected;
        let blast = damage::Damage {
            attacker,
            inflictor: 2048,
            ..hit(damage::DMG_BLAST, 25.0)
        };
        assert_eq!(crate::damage_decision(blast, &mut scale, &mut headshot), 0);
        assert_eq!(headshot, expected);
    }
}

#[test]
fn zero_speed_preserves_vertical_motion_in_the_native_command_callback() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{
        "schema_version":2,
        "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"modifiers":{"speed":0}}}]
    }"#,
    );
    let player = LivePlayer::resolve(2).unwrap();
    runtime.effects.get_mut(&2).unwrap().update_classic(player, 10.0, false).unwrap();
    let _active = quick_defuse::ActiveRuntime::install(runtime);
    let (mut forward, mut side, mut vertical) = (100.0, -60.0, 30.0);
    assert!(unsafe { crate::chicken_motion::assist(2, 200, 102, 0, true, &mut forward, &mut side, &mut vertical) });
    assert_eq!((forward, side, vertical), (0.0, 0.0, 30.0));
}

#[test]
fn team_name_settings_write_and_restore_the_native_ct_and_t_slots() {
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    let _sdk = install_formal53_imports();
    let config = v2::Config::parse(
        r#"{
        "schema_version":2,
        "modes":[{"id":"names","name":"Names","description":"Names","enabled":true,
            "world":{"team_names":{"ct":"Defenders","t":"Raiders"}}}]
    }"#,
    )
    .unwrap();
    let mut parameters = crate::parameters::Parameters::default();
    parameters.apply(&config.modes[0], Default::default()).unwrap();
    let writes = FORMAL53_GLOBAL_CVAR_CALLS.lock().unwrap().clone();
    assert!(writes.contains(&("mp_teamname_1".into(), "Defenders".into())));
    assert!(writes.contains(&("mp_teamname_2".into(), "Raiders".into())));
    parameters.restore().unwrap();
    assert!(parameters.is_restored());
}

#[test]
fn no_team_flash_is_uniform_and_drives_the_native_hook_without_player_effects() {
    use serde_json::json;
    let pack = json!({"mechanisms":{"no_team_flash":false}});
    for (root, mode, field) in [
        (json!({"presets":{"p":pack}}), json!({}), "no_team_flash"),
        (json!({"world_presets":{"world":{"player_pack":pack}}}), json!({}), "player_pack"),
        (json!({"defaults":{"teams":{"t":pack}}}), json!({}), "teams"),
        (json!({}), json!({"teams":{"t":pack}}), "no_team_flash"),
        (json!({}), json!({"teams":{"ct":pack}}), "no_team_flash"),
        (json!({"warmup":{"teams":{"ct":pack}}}), json!({}), "no_team_flash"),
        (
            json!({}),
            json!({"grants":[{"id":"g","select":{"kind":"all_players"},"payload":{"self_pool":[{"inline":pack}]}}]}),
            "no_team_flash",
        ),
        (
            json!({}),
            json!({"world":{"boss_evolution":{"boss_pool":[{"inline":pack}]}}}),
            "no_team_flash",
        ),
    ] {
        let mut source = root;
        source["schema_version"] = json!(2);
        let mut candidate = json!({"id":"composed","enabled":true,"name":"C","description":"C"});
        candidate.as_object_mut().unwrap().extend(mode.as_object().unwrap().clone());
        source["modes"] = json!([candidate]);
        let error = v2::Config::parse(&source.to_string()).unwrap_err();
        assert!(error.contains(field), "{error}");
    }
    static WRITES: std::sync::Mutex<Vec<bool>> = std::sync::Mutex::new(Vec::new());
    unsafe extern "C" fn set(active: bool) -> bool {
        WRITES.lock().unwrap().push(active);
        true
    }

    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    WRITES.lock().unwrap().clear();
    for (base, expected) in [
        ("{}", true),
        (r#"{"mechanisms":{"no_team_flash":false}}"#, false),
        (r#"{"mechanisms":{"no_team_flash":true}}"#, true),
    ] {
        let source = format!(
            r#"{{"schema_version":2,"defaults":{{"base":{{"mechanisms":{{"no_team_flash":true}}}}}},
            "modes":[{{"id":"composed","enabled":true,"name":"C","description":"C","base":{base}}}]}}"#
        );
        let (mut runtime, _base) = composed_runtime(&source);
        let _sdk = unsafe {
            mock_imports! { imomoe_native_base::__imomoe_native_base_SetTeamFlashProtection = set; }
        };
        let config = runtime.controller.config().unwrap();
        assert_eq!(super::super::mode_demands(config, &config.modes[0], "team_flash"), expected);
        runtime.effects.clear();
        runtime.birth_layers.clear();
        runtime.sync_team_flash().unwrap();
        runtime.sync_team_flash().unwrap();
        runtime.team_flash.apply(false).unwrap();
    }
    assert_eq!(*WRITES.lock().unwrap(), [true, false, true, false]);
}

#[test]
fn pick_branch_cannot_replace_an_enemys_active_third_person_view_with_a_chicken() {
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{
        "schema_version":2,
        "modes":[{"id":"composed","name":"C","description":"C","enabled":true,
            "teams":{"ct":{"visual":{"third_person":true}}},
            "base":{"rules":[{
                "when":{"trigger":"on_hurt","source":"enemy_damage"},
                "do":{"pick_branch":[
                    {"id":"chicken","weight":1000000,"do":[{"action":"temporary_chicken","duration_seconds":3}]},
                    {"id":"heal","weight":1,"do":[{"action":"heal","fixed":10}]}
                ]}
            }]}}]
    }"#,
    );
    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == 5 { s2sdk::CSTeam::CT } else { s2sdk::CSTeam::T }
    }
    let _sdk = unsafe {
        mock_imports! { s2sdk::__s2sdk_GetClientTeam = team; s2sdk::__s2sdk_IsFakeClient = formal53_fake_client; }
    };
    add_composed_second(&mut runtime);
    assert!(runtime.life_state(5).unwrap().visual.third_person.is_some());
    assert!(runtime.queue_rule_event(
        LivePlayer::resolve(2).unwrap(),
        LivePlayer::resolve(5),
        v2::RuleEvent::Hurt { direct_firearm: true },
        Default::default()
    ));
    assert!(matches!(
        take_rules(&mut runtime).pop().unwrap().actions.as_slice(),
        [v2::RuleAction::Heal { .. }]
    ));
}

#[test]
fn known_armor_absorption_is_used_before_consuming_a_lethal_rule() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{
        "schema_version":2,
        "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"rules":[{
           "when":{"trigger":"on_lethal","sources":["enemy_damage"]},
           "cooldown_seconds":1,"uses_per_life":1,
           "do":[{"action":"invulnerable","duration_seconds":2}]
        }]}}]
    }"#,
    );
    static KNOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == 5 { s2sdk::CSTeam::CT } else { s2sdk::CSTeam::T }
    }
    unsafe extern "C" fn vdata(_: i32) -> usize {
        if KNOWN.load(Relaxed) { 1 } else { 0 }
    }
    unsafe extern "C" fn schema(_: usize, _: &Str, field: &Str, _: i32) -> f64 {
        assert_eq!(field.as_str(), "m_flArmorRatio");
        1.5
    }
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientTeam = team; s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
            s2sdk::__s2sdk_GetWeaponVData = vdata; s2sdk::__s2sdk_GetEntSchemaFloat2 = schema;
        }
    };
    add_composed_second(&mut runtime);
    let _active = quick_defuse::ActiveRuntime::install(runtime);
    let mut scale = 1.0;
    let mut headshot = false;
    TAKEOVER_HEALTH.store(40, Relaxed);
    KNOWN.store(false, Relaxed);
    let bullet = || damage::Damage {
        attacker: 500,
        inflictor: 500,
        weapon: 123,
        weapon_kind: 1,
        hit_group: 2,
        ..hit(damage::DMG_BULLET, 60.0)
    };
    assert_eq!(
        crate::damage_decision(bullet(), &mut scale, &mut headshot),
        0,
        "an unknown armor ratio cannot establish lethal damage"
    );
    assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 40);
    KNOWN.store(true, Relaxed);
    assert_eq!(
        crate::damage_decision(bullet(), &mut scale, &mut headshot),
        1,
        "reported armor ratio sends 45 damage to health"
    );
    assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 1, "the ambiguous hit did not consume the one-shot rule");
}

#[test]
fn branch_cannot_convert_the_last_living_enemy() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{
        "schema_version":2,
        "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"rules":[{
            "when":{"trigger":"on_hit","source":"enemy_damage"},
            "do":{"pick_branch":[
                {"id":"convert","weight":1000000,"do":[{"action":"temporary_team_conversion","duration_seconds":3}]},
                {"id":"heal","weight":1,"do":[{"action":"heal","fixed":5}]}
            ]}
        }]}}]
    }"#,
    );
    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == 2 { s2sdk::CSTeam::T } else { s2sdk::CSTeam::CT }
    }
    unsafe extern "C" fn pawn_team(entity: usize, class: &Str, field: &Str, index: i32) -> i64 {
        if field.as_str() == "m_iTeamNum" {
            if entity == 200 { 2 } else { 3 }
        } else {
            unsafe { takeover_get_schema(entity, class, field, index) }
        }
    }
    unsafe extern "C" fn cv(_: &Str) -> u64 {
        1
    }
    unsafe extern "C" fn off(_: u64) -> Str {
        Str::from_str("0")
    }
    unsafe extern "C" fn third_pawn(slot: i32) -> usize {
        if slot == 7 { 700 } else { unsafe { takeover_current_pawn(slot) } }
    }
    unsafe extern "C" fn third_valid(handle: i32) -> bool {
        handle == 700 || unsafe { takeover_valid(handle) }
    }
    unsafe extern "C" fn third_controller(entity: usize, class: &Str, field: &Str, index: i32) -> i32 {
        if entity == 700 && field.as_str() == "m_hController" {
            107
        } else {
            unsafe { takeover_get_schema_entity_handle(entity, class, field, index) }
        }
    }
    add_composed_second(&mut runtime);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
            s2sdk::__s2sdk_GetClientTeam = team;
            s2sdk::__s2sdk_GetEntSchema2 = pawn_team;
            s2sdk::__s2sdk_FindConVar = cv;
            s2sdk::__s2sdk_GetConVarValue = off;
        }
    };
    TAKEOVER_HEALTH.store(70, Relaxed);
    let actor = LivePlayer::resolve(2).unwrap();
    let target = LivePlayer::resolve(5).unwrap();
    assert!(!runtime.rule_conversion_candidate(actor, target, 3.0));
    {
        let _third = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_GetClientPawn = third_pawn; s2sdk::__s2sdk_IsValidEntHandle = third_valid;
                s2sdk::__s2sdk_GetEntSchemaEnt2 = third_controller;
            }
        };
        assert!(
            runtime.rule_conversion_candidate(actor, target, 3.0),
            "the same conversion becomes feasible with a second living enemy"
        );
    }

    assert!(runtime.queue_rule_event(
        actor,
        Some(target),
        v2::RuleEvent::Hit {
            direct_firearm: true,
            lethal: false,
            health_loss: true
        },
        Default::default()
    ));
    let work = take_rules(&mut runtime).pop().unwrap();
    assert!(matches!(work.actions.as_slice(), [v2::RuleAction::Heal { .. }]));
    let _active = quick_defuse::ActiveRuntime::install(runtime);
    rules::execute(work);
    assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 75);
}

#[test]
fn steal_ammo_debits_the_selected_active_clip_without_a_matching_weapon() {
    use std::sync::atomic::AtomicI64;
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{
        "schema_version":2,
        "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"rules":[
            {"when":{"trigger":"on_hit","source":"any_player_damage"},"do":[{"action":"steal_ammo","target":"enemy","clip_bullets":3}]},
            {"when":{"trigger":"on_fire"},"do":[{"action":"steal_ammo","target":"self","clip_bullets":40}]}
        ]}}]
    }"#,
    );
    static AK: AtomicI64 = AtomicI64::new(30);
    static PISTOL: AtomicI64 = AtomicI64::new(4);
    unsafe extern "C" fn active(slot: i32) -> i32 {
        if slot == 2 { 123 } else { 124 }
    }
    unsafe extern "C" fn valid(handle: i32) -> bool {
        handle == 124 || unsafe { takeover_valid(handle) }
    }
    unsafe extern "C" fn owner(handle: i32) -> i32 {
        if handle == 123 { 200 } else { 500 }
    }
    unsafe extern "C" fn class(handle: i32) -> Str {
        match handle {
            123 => Str::from_str("weapon_ak47"),
            124 => Str::from_str("weapon_deagle"),
            _ => unsafe { takeover_class(handle) },
        }
    }
    unsafe extern "C" fn clip(entity: usize, class: &Str, field: &Str, index: i32) -> i64 {
        if field.as_str() == "m_iClip1" {
            if entity == 123 { AK.load(Relaxed) } else { PISTOL.load(Relaxed) }
        } else {
            unsafe { takeover_get_schema(entity, class, field, index) }
        }
    }
    unsafe extern "C" fn debit(entity: usize, _: &Str, field: &Str, value: i64, _: bool, _: i32) {
        if field.as_str() == "m_iClip1" {
            (if entity == 123 { &AK } else { &PISTOL }).store(value, Relaxed);
        }
    }
    add_composed_second(&mut runtime);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
            s2sdk::__s2sdk_GetClientActiveWeapon = active; s2sdk::__s2sdk_IsValidEntHandle = valid;
            s2sdk::__s2sdk_GetEntityOwner = owner; s2sdk::__s2sdk_GetEntityClassname = class;
            s2sdk::__s2sdk_GetEntSchema2 = clip; s2sdk::__s2sdk_SetEntSchema2 = debit;
        }
    };
    AK.store(30, Relaxed);
    PISTOL.store(4, Relaxed);
    let actor = LivePlayer::resolve(2).unwrap();
    let target = LivePlayer::resolve(5).unwrap();
    let event = v2::RuleEvent::Hit {
        direct_firearm: true,
        lethal: false,
        health_loss: true,
    };
    assert!(runtime.queue_rule_event(actor, Some(target), event, Default::default()));
    let work = take_rules(&mut runtime).pop().unwrap();
    let _active = quick_defuse::ActiveRuntime::install(runtime);
    rules::execute(work);
    assert_eq!(PISTOL.load(Relaxed), 1);
    assert_eq!(AK.load(Relaxed), 30, "the actor's full, mismatched gun must not be read as a destination");
    let work = quick_defuse::in_runtime(|runtime| {
        assert!(runtime.queue_rule_event(actor, None, v2::RuleEvent::Fire, Default::default()));
        take_rules(runtime).pop().unwrap()
    });
    rules::execute(work);
    assert_eq!(AK.load(Relaxed), 0, "self debits the current clip down to zero");
    assert_eq!(PISTOL.load(Relaxed), 1);
    quick_defuse::in_runtime(|runtime| {
        assert!(!runtime.queue_rule_event(actor, None, v2::RuleEvent::Fire, Default::default()));
    });
}

#[test]
fn reload_policy_uses_the_uniform_base_even_when_no_player_has_an_effect() {
    use std::sync::Mutex;
    static UPDATES: Mutex<Vec<(bool, bool, bool)>> = Mutex::new(Vec::new());
    unsafe extern "C" fn update(sync: bool, full: bool, immediate: bool) -> i32 {
        UPDATES.lock().unwrap().push((sync, full, immediate));
        1
    }
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{
        "schema_version":2,
        "defaults":{"base":{"loadout":{"allow_full_magazine_reload":true}}},
        "modes":[{"id":"composed","name":"C","description":"C","enabled":true}]
    }"#,
    );
    runtime.effects.clear();
    let _sdk = unsafe {
        mock_imports! { imomoe_native_base::__imomoe_native_base_UpdateReloadPolicy = update; }
    };
    UPDATES.lock().unwrap().clear();
    runtime.sync_reload_policy();
    assert_eq!(UPDATES.lock().unwrap().as_slice(), [(false, true, false)]);
}

#[test]
fn failed_aura_writes_keep_source_ownership_until_native_recovery_settles() {
    use std::sync::atomic::AtomicBool;
    static BLOCK_RESTORE: AtomicBool = AtomicBool::new(false);
    static BLOCK_VIEW: AtomicBool = AtomicBool::new(false);
    unsafe extern "C" fn set_scale(handle: i32, scale: f32) {
        if scale != 1.0 || !BLOCK_RESTORE.load(Relaxed) {
            unsafe { drop_test_set_scale(handle, scale) };
        }
    }
    unsafe extern "C" fn rejected_view(entity: usize, class: &Str, field: &Str, index: i32) -> i64 {
        if field.as_str() == "m_iDesiredFOV" && BLOCK_VIEW.load(Relaxed) {
            i64::MAX
        } else {
            unsafe { takeover_get_schema(entity, class, field, index) }
        }
    }
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for fail_during_apply in [false, true] {
        let (mut runtime, _base) = composed_runtime(
            r#"{
            "schema_version":2,
            "presets":{
                "marker":{"modifiers":{"damage_multiplier":{"mul":1.1}}},
                "aura":{"modifiers":{"body_scale":1.5,"damage_taken_multiplier":{"mul":0.75}},"visual":{"fov":110}}
            },
            "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"grants":[{
                "id":"aura","select":{"kind":"per_team","count":1},"lifecycle":"alive_bound",
                "payload":{"self_pool":["marker"],"team_aura_pool":["aura"]}
            }]}]
        }"#,
        );
        add_composed_second(&mut runtime);
        DROP_SCALE.store(1.0f32.to_bits(), Relaxed);
        BLOCK_RESTORE.store(fail_during_apply, Relaxed);
        BLOCK_VIEW.store(fail_during_apply, Relaxed);
        let _sdk = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_GetEntityModelScale = drop_test_scale;
                s2sdk::__s2sdk_SetEntityModelScale = set_scale;
                s2sdk::__s2sdk_GetEntSchema2 = rejected_view;
            }
        };
        let now = s2sdk::GetGameTime();
        runtime.schedule_personal_round();
        runtime.update_personal_round(now);
        let source = [2, 5]
            .into_iter()
            .find(|&slot| runtime.life_state(slot).unwrap().modifiers.damage_multiplier > 1.0)
            .unwrap();
        let recipient = if source == 2 { 5 } else { 2 };
        assert_eq!(f32::from_bits(DROP_SCALE.load(Relaxed)), 1.5);
        assert_eq!(
            runtime.life_state(recipient).unwrap().modifiers.damage_taken_multiplier,
            if fail_during_apply { 1.0 } else { 0.75 }
        );
        BLOCK_RESTORE.store(true, Relaxed);
        runtime.abandon_personal_player(source);
        assert_eq!(f32::from_bits(DROP_SCALE.load(Relaxed)), 1.5, "native rejection still owns recovery");
        BLOCK_RESTORE.store(false, Relaxed);
        BLOCK_VIEW.store(false, Relaxed);
        runtime.update_personal_round(now + 1.0);
        assert_eq!(f32::from_bits(DROP_SCALE.load(Relaxed)), 1.0);
        assert_eq!(runtime.life_state(recipient).unwrap().modifiers.damage_taken_multiplier, 1.0);
        assert!(!runtime.effects[&recipient].overlay_recovery_pending());
    }
}

unsafe extern "C" fn exact_takeover_pawn(slot: i32) -> usize {
    match slot {
        2 => TAKEOVER_PAWN.load(Relaxed),
        5 => TAKEOVER_SECOND_PAWN.load(Relaxed) as usize,
        _ => 0,
    }
}

#[test]
fn takeover_retries_the_entire_donor_stack_then_restores_round_grants_only_on_donor_respawn() {
    use std::sync::atomic::AtomicBool;
    static BLOCK_UNSCALE: AtomicBool = AtomicBool::new(false);
    unsafe extern "C" fn scale(handle: i32, value: f32) {
        if value != 1.0 || !BLOCK_UNSCALE.load(Relaxed) {
            unsafe { drop_test_set_scale(handle, value) };
        }
    }
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{
        "schema_version":2,
        "presets":{
            "skill":{"modifiers":{"damage_taken_multiplier":0.75}},
            "role":{"modifiers":{"damage_multiplier":1.5}},
            "first":{"modifiers":{"fall_damage_scale":0.4}},
            "last":{"modifiers":{"body_scale":1.5}}
        },
        "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"grants":[
            {"id":"skill","layer":"skill_pick","select":{"kind":"all_players"},"lifecycle":"round","payload":{"self_pool":["skill"]}},
            {"id":"role","layer":"role","select":{"kind":"all_players"},"lifecycle":"alive_bound","payload":{"self_pool":["role"]}}
        ]}]
    }"#,
    );
    add_composed_second(&mut runtime);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientPawn = exact_takeover_pawn;
            s2sdk::__s2sdk_SetEntityModelScale = scale; s2sdk::__s2sdk_GetEntityModelScale = drop_test_scale;
        }
    };
    DROP_SCALE.store(1.0f32.to_bits(), Relaxed);
    BLOCK_UNSCALE.store(false, Relaxed);
    TAKEOVER_PAWN.store(0, Relaxed); // Only the donor belongs to the initial grant roster.
    let now = s2sdk::GetGameTime();
    runtime.schedule_personal_round();
    runtime.update_personal_round(now);
    let donor = runtime.combat_task(LivePlayer::resolve(5).unwrap()).unwrap();
    runtime.apply_rule_preset(donor, "first", 90.0, now).unwrap();
    runtime.apply_rule_preset(donor, "last", 90.0, now).unwrap();
    assert_eq!(runtime.life_state(5).unwrap().modifiers.damage_taken_multiplier, 0.75);
    assert_eq!(runtime.life_state(5).unwrap().modifiers.damage_multiplier, 1.5);
    runtime.queue_bot_takeover(2);
    TAKEOVER_SECOND_PAWN.store(0, Relaxed);
    TAKEOVER_PAWN.store(500, Relaxed);
    BLOCK_UNSCALE.store(true, Relaxed);
    let tick = s2sdk::GetGameTickCount() + 1;
    runtime.apply_pending_takeovers(tick);
    let adopted = runtime.combat_task(LivePlayer::resolve(2).unwrap()).unwrap();
    let (_, keys) = &runtime.rules.takeover_revocations[&2];
    assert_eq!(
        keys.iter().filter(|&&(priority, _)| priority == v2::OverlayPriority::TimedBuff).count(),
        2
    );
    for frame in 1..=2 {
        runtime.expire_rule_buffs(now + frame as f32);
        runtime.retry_takeover_overlays(now + frame as f32);
        let state = runtime.life_state(2).unwrap();
        assert_eq!(
            state.modifiers.fall_damage_scale,
            Some(0.4),
            "a refused batch must not shed even its infallible first buff"
        );
        assert_eq!(state.modifiers.body_scale, Some(1.5));
    }
    BLOCK_UNSCALE.store(false, Relaxed);
    runtime.retry_takeover_overlays(now + 3.0);
    assert!(!runtime.rules.has_takeover_revocation(adopted));
    let state = runtime.life_state(2).unwrap();
    assert_eq!(state.modifiers.fall_damage_scale, None);
    assert_eq!(state.modifiers.body_scale, None);
    assert_eq!(state.modifiers.damage_taken_multiplier, 1.0);
    assert_eq!(state.modifiers.damage_multiplier, 1.0);

    TAKEOVER_SECOND_PAWN.store(200, Relaxed);
    let respawned = runtime.players.spawn(5, u64::try_from(tick + 1).unwrap(), 200).unwrap();
    assert!(respawned.same_connection(donor.player));
    capture_test_life(&mut runtime, 5);
    runtime.update_personal_round(now + 4.0);
    let state = runtime.life_state(5).unwrap();
    assert_eq!(
        state.modifiers.damage_taken_multiplier, 0.75,
        "the saved round skill belongs to the donor connection"
    );
    assert_eq!(state.modifiers.damage_multiplier, 1.0, "the donor's alive-bound role was not saved");
}

#[test]
fn aura_source_departure_waits_for_the_recipient_pawn_to_finish_rebinding() {
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{
        "schema_version":2,
        "presets":{"marker":{"modifiers":{"damage_multiplier":1.1}},"aura":{"modifiers":{"body_scale":1.5}}},
        "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"grants":[{
            "id":"aura","select":{"kind":"all_players"},"lifecycle":"alive_bound",
            "payload":{"self_pool":["marker"],"team_aura_pool":["aura"],"aura_include_self":false}
        }]}]
    }"#,
    );
    add_composed_second(&mut runtime);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientPawn = exact_takeover_pawn;
            s2sdk::__s2sdk_SetEntityModelScale = drop_test_set_scale; s2sdk::__s2sdk_GetEntityModelScale = drop_test_scale;
        }
    };
    DROP_SCALE.store(1.0f32.to_bits(), Relaxed);
    let now = s2sdk::GetGameTime();
    let donor = runtime.combat_task(LivePlayer::resolve(5).unwrap()).unwrap();
    runtime.schedule_personal_round();
    runtime.update_personal_round(now);
    assert_eq!(runtime.life_state(5).unwrap().modifiers.body_scale, Some(1.5));
    runtime.queue_bot_takeover(2);
    TAKEOVER_SECOND_PAWN.store(0, Relaxed);
    TAKEOVER_PAWN.store(500, Relaxed);
    runtime.abandon_personal_player(2);
    assert!(
        runtime.personal_grants.aura_revocation_pending(donor),
        "the old slot is gone but its effect still holds the layer"
    );
    runtime.apply_pending_takeovers(s2sdk::GetGameTickCount() + 1);
    assert_eq!(runtime.life_state(2).unwrap().modifiers.body_scale, None);
    assert_eq!(f32::from_bits(DROP_SCALE.load(Relaxed)), 1.0);
    let adopted = runtime.combat_task(LivePlayer::resolve(2).unwrap()).unwrap();
    assert!(!runtime.personal_grants.aura_revocation_pending(donor));
    assert!(!runtime.personal_grants.aura_revocation_pending(adopted));
}

#[test]
fn boss_handoff_retries_a_rejected_channel_without_overlapping_incumbents() {
    use std::sync::atomic::AtomicBool;
    static REFUSE: AtomicBool = AtomicBool::new(false);
    unsafe extern "C" fn scale(handle: i32, value: f32) {
        if value != 1.0 || !REFUSE.load(Relaxed) {
            unsafe { drop_test_set_scale(handle, value) };
        }
    }
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{
        "schema_version":2,
        "presets":{"boss":{"modifiers":{"body_scale":1.5,"damage_taken_multiplier":0.75}}},
        "modes":[{"id":"composed","name":"C","description":"C","enabled":true,
            "world":{"boss_evolution":{"heal_interval_seconds":1}},
            "grants":[{"id":"leader","layer":"boss","select":{"kind":"periodic_leader"},"lifecycle":"incumbent_handoff",
                "payload":{"self_pool":["boss"]}}]}]
    }"#,
    );
    add_composed_second(&mut runtime);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_SetEntityModelScale = scale; s2sdk::__s2sdk_GetEntityModelScale = drop_test_scale;
        }
    };
    DROP_SCALE.store(1.0f32.to_bits(), Relaxed);
    REFUSE.store(false, Relaxed);
    let now = s2sdk::GetGameTime();
    let first = runtime.players.identity(2);
    let second = runtime.players.identity(5);
    runtime.reconcile_periodic_leaders(first, now);
    let damage = |runtime: &Runtime, slot| runtime.life_state(slot).unwrap().modifiers.damage_taken_multiplier;
    assert_eq!(damage(&runtime, 2), 0.75);

    REFUSE.store(true, Relaxed);
    runtime.reconcile_periodic_leaders(second, now + 1.0);
    assert_eq!(damage(&runtime, 2), 0.75);
    assert_eq!(damage(&runtime, 5), 1.0, "the new incumbent must wait for the previous native lease");
    runtime.reconcile_periodic_leaders(second, now + 2.0);
    assert_eq!(damage(&runtime, 5), 1.0);

    REFUSE.store(false, Relaxed);
    runtime.update_personal_round(now + 2.1);
    assert_eq!(damage(&runtime, 2), 1.0, "a normal tick retires the old incumbent without a new election");
    assert_eq!(damage(&runtime, 5), 0.75);
    runtime.reconcile_periodic_leaders(second, now + 3.0);
    assert_eq!(damage(&runtime, 2), 1.0);
    assert_eq!(damage(&runtime, 5), 0.75);
}

#[test]
fn spatial_rule_branches_check_landing_and_budget_and_can_place_at_a_captured_corpse() {
    use std::sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize},
    };
    static FLOOR: AtomicBool = AtomicBool::new(false);
    static CREATED: AtomicUsize = AtomicUsize::new(0);
    static CHICKEN: Mutex<Option<Vec3>> = Mutex::new(None);
    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == 2 { s2sdk::CSTeam::T } else { s2sdk::CSTeam::CT }
    }
    unsafe extern "C" fn schema(entity: usize, class: &Str, field: &Str, index: i32) -> i64 {
        match (entity, field.as_str()) {
            (_, "m_pCollision") => 1,
            (700, "m_bTakesDamage" | "m_iHealth") => 1,
            _ => unsafe { takeover_get_schema(entity, class, field, index) },
        }
    }
    unsafe extern "C" fn hull(_: usize, _: &Str, field: &Str, _: i32) -> Vec3 {
        if field.as_str() == "m_vecMins" {
            [-16.0, -16.0, 0.0].into()
        } else {
            [16.0, 16.0, 72.0].into()
        }
    }
    unsafe extern "C" fn trace(
        _: i32,
        start: &Vec3,
        end: &Vec3,
        _: &Vec3,
        _: &Vec3,
        out: &mut Vec3,
        fraction: &mut f32,
        hit: &mut bool,
        _: &mut i32,
        _: &mut bool,
        normal: &mut Vec3,
    ) -> bool {
        if start.z > end.z && FLOOR.load(Relaxed) {
            *out = [start.x, start.y, 0.0].into();
            *normal = [0.0, 0.0, 1.0].into();
            *fraction = 0.5;
            *hit = true;
        } else {
            *fraction = 1.0;
            *out = *end;
        }
        true
    }
    unsafe extern "C" fn origin(handle: i32) -> Vec3 {
        match handle {
            700 => CHICKEN.lock().unwrap().unwrap_or_default(),
            500 => [200.0, 0.0, 0.0].into(),
            _ => Vec3::default(),
        }
    }
    unsafe extern "C" fn chicken_valid(handle: i32) -> bool {
        (handle == 700 && CREATED.load(Relaxed) != 0) || unsafe { takeover_valid(handle) }
    }
    unsafe extern "C" fn find(after: i32, name: &Str) -> i32 {
        if after == -1 && name.as_str() == "chicken" && CHICKEN.lock().unwrap().is_some() {
            700
        } else {
            -1
        }
    }
    unsafe extern "C" fn create(_: &Str) -> i32 {
        CREATED.fetch_add(1, Relaxed);
        700
    }
    unsafe extern "C" fn spawn(_: i32) {}
    unsafe extern "C" fn remove(_: i32) {
        *CHICKEN.lock().unwrap() = None;
    }
    unsafe extern "C" fn teleport(handle: i32, position: &Vec3, _: &Vec3, _: &Vec3) {
        if handle == 700 {
            *CHICKEN.lock().unwrap() = Some(*position);
        }
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for (spatial, max_world, on_kill) in [(true, 3, false), (false, 3, false), (false, 1, false), (false, 3, true)] {
        *CHICKEN.lock().unwrap() = None;
        CREATED.store(0, Relaxed);
        FLOOR.store(!spatial, Relaxed);
        let candidate = if spatial {
            r#"{"action":"spatial_transfer","route":"near_player","target":"enemy",
                "near_player":{"radius_units":[64,64],"floor_probe_units":32,"candidate_count":4}}"#
                .to_owned()
        } else {
            r#"{"action":"world_chicken","target":"enemy","placement":{"radius_units":[64,64],
                "floor_probe_units":32,"candidate_count":4},"ttl_seconds":60,"max_owned":1,"max_total_world":WORLD}"#
                .replace("WORLD", &max_world.to_string())
        };
        let source = r#"{"schema_version":2,"modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"rules":[{
            "when":TRIGGER,
            "do":{"pick_branch":[{"id":"candidate","weight":1000000,"do":[ACTION]},
                {"id":"heal","weight":1,"do":[{"action":"heal","fixed":5}]}]}
        }]}}]}"#
            .replace("ACTION", &candidate)
            .replace(
                "TRIGGER",
                if on_kill {
                    r#"{"trigger":"on_kill"}"#
                } else {
                    r#"{"trigger":"on_hit","source":"enemy_damage"}"#
                },
            );
        let (mut runtime, _base) = composed_runtime(&source);
        add_composed_second(&mut runtime);
        let _sdk = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_GetClientTeam = team; s2sdk::__s2sdk_GetEventPlayerSlot = rule_event_slot;
                s2sdk::__s2sdk_GetEventString = empty_event_string; s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
                s2sdk::__s2sdk_GetEntSchema2 = schema; s2sdk::__s2sdk_GetEntSchemaVector3D2 = hull;
                s2sdk::__s2sdk_GetEntityAbsOrigin = origin; s2sdk::__s2sdk_IsValidEntHandle = chicken_valid;
                imomoe_native_base::__imomoe_native_base_TracePlayerMovementHull = trace;
                s2sdk::__s2sdk_FindEntityByClassname = find; s2sdk::__s2sdk_CreateEntityByName = create;
                s2sdk::__s2sdk_DispatchSpawn = spawn; s2sdk::__s2sdk_RemoveEntity = remove; s2sdk::__s2sdk_TeleportEntity = teleport;
            }
        };
        if on_kill {
            TAKEOVER_PLAYER_ALIVE.store(false, Relaxed);
            runtime.event("player_death", 0);
            let [work] = take_rules(&mut runtime).try_into().ok().unwrap();
            assert!(matches!(work.actions.as_slice(), [v2::RuleAction::WorldChicken { .. }]));
            TAKEOVER_PAWN.store(0, Relaxed);
            let _active = quick_defuse::ActiveRuntime::install(runtime);
            rules::execute(work);
            let at = CHICKEN.lock().unwrap().unwrap();
            assert!(
                (at.x.hypot(at.y) - 64.0).abs() < 0.01,
                "use the recorded victim origin, not the killer's position"
            );
            assert_eq!(at.z, 1.0);
            continue;
        }
        let actor = LivePlayer::resolve(2).unwrap();
        let enemy = LivePlayer::resolve(5).unwrap();
        let event = v2::RuleEvent::Hit {
            direct_firearm: true,
            lethal: false,
            health_loss: true,
        };
        let queue = |runtime: &mut Runtime, owner, target| {
            assert!(runtime.queue_rule_event(owner, Some(target), event, Default::default()));
            take_rules(runtime).pop().unwrap()
        };
        if spatial {
            let work = queue(&mut runtime, actor, enemy);
            assert!(
                matches!(work.actions.as_slice(), [v2::RuleAction::Heal { .. }]),
                "blocked near-player landing is not eligible"
            );
            let _active = quick_defuse::ActiveRuntime::install(runtime);
            rules::execute(work);
            assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 95);
        } else {
            let first = queue(&mut runtime, actor, enemy);
            let queued_before_spawn = queue(&mut runtime, actor, enemy);
            assert!(matches!(first.actions.as_slice(), [v2::RuleAction::WorldChicken { .. }]));
            assert!(matches!(queued_before_spawn.actions.as_slice(), [v2::RuleAction::WorldChicken { .. }]));
            let _active = quick_defuse::ActiveRuntime::install(runtime);
            rules::execute(first);
            rules::execute(queued_before_spawn);
            assert_eq!(
                CREATED.load(Relaxed),
                1,
                "the second queued dispatch must still respect the per-owner cap"
            );
            let work = quick_defuse::in_runtime(|runtime| {
                if max_world == 1 {
                    queue(runtime, enemy, actor) // This owner has none; only the total cap can reject it.
                } else {
                    queue(runtime, actor, enemy)
                }
            });
            assert!(matches!(work.actions.as_slice(), [v2::RuleAction::Heal { .. }]));
            if max_world > 1 {
                let other_owner = quick_defuse::in_runtime(|runtime| queue(runtime, enemy, actor));
                assert!(
                    matches!(other_owner.actions.as_slice(), [v2::RuleAction::WorldChicken { .. }]),
                    "one owner's quota must leave another owner's slot available"
                );
            }
        }
    }
}

#[test]
fn per_player_rule_loadout_reuses_its_draw_without_evicting_the_spawn_plan() {
    use rand::{SeedableRng, rngs::StdRng};

    static GIVEN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    unsafe extern "C" fn give(_: i32, name: &Str) -> i32 {
        GIVEN.lock().unwrap().push(name.to_string());
        123
    }
    unsafe extern "C" fn owner(_: i32) -> i32 {
        200
    }

    fn changed_seed(plan: &v2::WeaponsPlan, initial: &[String]) -> u64 {
        (1..64)
            .find(|seed| v2::sample_weapons_plan(plan, &mut StdRng::seed_from_u64(*seed)) != initial)
            .expect("test pool must distinguish reuse from a redraw")
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,"modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{
          "loadout":{"weapons":{"draw":"per_player","pick":[{"from":["glock","p250"],"count":1}]}},
          "rules":[{"when":{"trigger":"on_hit","source":"enemy_damage"},"do":[{
            "action":"grant_loadout","mode":"apply_plan","weapons":{"draw":"per_player","pick":[{"from":["ak47","awp"],"count":1}]}
          }]}]}}]}"#,
    );
    add_composed_second(&mut runtime);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientTeam = relocation_team; s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
            s2sdk::__s2sdk_GiveNamedItem = give; s2sdk::__s2sdk_GetEntityOwner = owner;
        }
    };
    GIVEN.lock().unwrap().clear();
    let task = runtime.combat_task(LivePlayer::resolve(2).unwrap()).unwrap();
    let spawn_plan = runtime.life_state(2).unwrap().loadout.weapons.clone();
    runtime.rng = StdRng::seed_from_u64(0);
    let spawn_draw = runtime.sample_player_weapons(task, &spawn_plan);
    let first = queue_direct_hit(&mut runtime);
    let [
        v2::RuleAction::GrantLoadout {
            weapons: Some(rule_plan), ..
        },
    ] = first.actions.as_slice()
    else {
        panic!("fixture should select its rule loadout");
    };
    let expected = v2::sample_weapons_plan(rule_plan, &mut StdRng::seed_from_u64(0));
    let other_rule_seed = changed_seed(rule_plan, &expected);
    runtime.rng = StdRng::seed_from_u64(0);

    let _active = quick_defuse::ActiveRuntime::install(runtime);
    let grant = |work| {
        rules::execute(work);
        let queued = quick_defuse::in_runtime(|runtime| runtime.engine_actions.pop().unwrap());
        assert!(matches!(queued, EngineAction::RuleLoadout(..)));
        crate::process_rule_loadout(queued);
    };
    grant(first);
    let second = quick_defuse::in_runtime(|runtime| {
        runtime.rng = StdRng::seed_from_u64(changed_seed(&spawn_plan, &spawn_draw));
        assert_eq!(
            runtime.sample_player_weapons(task, &spawn_plan),
            spawn_draw,
            "the rule draw must not evict spawn equipment"
        );
        let work = queue_direct_hit(runtime);
        runtime.rng = StdRng::seed_from_u64(other_rule_seed);
        work
    });
    grant(second);
    let expected = format!("weapon_{}", expected[0]);
    assert_eq!(*GIVEN.lock().unwrap(), [expected.clone(), expected]);
}

#[test]
fn deferred_rule_weapons_cannot_dispatch_through_the_donors_stale_forward_link() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,"modes":[{"id":"composed","enabled":true,"name":"C","description":"C",
            "base":{"loadout":{"weapons":["ak47"]}}}]}"#,
    );
    let _gear = mock_overlay_equipment(200);
    let _sdk = unsafe {
        mock_imports! { s2sdk::__s2sdk_DropWeapon = composed_drop; }
    };
    COMPOSED_DROPPED.store(-1, Relaxed);
    let actor = LivePlayer::resolve(2).unwrap();
    let task = runtime.combat_task(actor).unwrap();
    let plan = runtime.life_state(2).unwrap().loadout.weapons.clone();
    let fired = super::super::FiredWeapon {
        handle: 123,
        classname: "weapon_deagle".into(),
        item_definition: 64,
    };
    runtime.queue_rule_loadout_plan(task, plan.clone());
    runtime.queue_rule_weapon_upgrade(task, plan, Some(&fired), false);
    runtime.queue_rule_weapon_action(task, fired, 0, 1);
    runtime.update_composed(f64::from(s2sdk::GetGameTime()), s2sdk::GetGameTickCount() + 1);

    let Ok([loadout, upgrade, weapon]): Result<[EngineAction; 3], _> = std::mem::take(&mut runtime.engine_actions).try_into() else {
        panic!("all three rule weapon actions should be queued");
    };
    assert!(matches!(loadout, EngineAction::RuleLoadout(..)));
    assert!(matches!(upgrade, EngineAction::Upgrade(..)));
    assert!(matches!(weapon, EngineAction::Composed(super::super::composed::Action::Weapon { .. })));
    assert!([&loadout, &upgrade, &weapon].into_iter().all(|action| runtime.action_valid(action)));
    TAKEOVER_PAWN_CONTROLLER.store(107, Relaxed);
    assert_eq!(LivePlayer::resolve(2), Some(actor));
    assert!(runtime.combat_task(actor).is_none());
    let _active = quick_defuse::ActiveRuntime::install(runtime);

    crate::process_rule_loadout(loadout);
    crate::process_loadout_action(upgrade);
    let EngineAction::Composed(action) = weapon else { unreachable!() };
    crate::execute_valid_action(EngineAction::Composed(action.clone()), || super::super::composed::execute(action)).unwrap();
    assert_eq!(*OVERLAY_GEAR.lock().unwrap(), [(123, 200)]);
    assert_eq!(COMPOSED_DROPPED.load(Relaxed), -1);
}

#[test]
fn weapon_branches_require_an_actual_switch_or_upgrade_target() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{
        "schema_version":2,
        "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"rules":[
            {"when":{"trigger":"on_fire"},"do":{"pick_branch":[
                {"id":"switch","weight":1000000,"do":[{"action":"disarm_or_switch_weapon","switch_weight":1,"drop_weight":0}]},
                {"id":"heal","weight":1,"do":[{"action":"heal","fixed":5}]}
            ]}},
            {"when":{"trigger":"on_kill"},"do":{"pick_branch":[
                {"id":"upgrade","weight":1000000,"do":[{"action":"grant_loadout","mode":"upgrade_one","weapons":["ak47"]}]},
                {"id":"heal","weight":1,"do":[{"action":"heal","fixed":5}]}
            ]}}
        ]}}]
    }"#,
    );
    unsafe extern "C" fn eyes(_: i32) -> Vec3 {
        [10.0, 20.0, 90.0].into()
    }
    unsafe extern "C" fn only_fired(_: i32) -> plugify::Arr<i32> {
        plugify::Arr::from(vec![123])
    }
    add_composed_second(&mut runtime);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_IsFakeClient = formal53_fake_client; s2sdk::__s2sdk_GetClientEyePosition = eyes;
            s2sdk::__s2sdk_GetClientWeapons = only_fired;
        }
    };
    let actor = LivePlayer::resolve(2).unwrap();
    runtime.capture_fire_recipe(2, "revolver");
    let fires = runtime.take_fire_recipes(s2sdk::GetGameTickCount() + 1);
    let [fire] = fires.as_slice() else {
        panic!("expected one original firearm discharge")
    };
    assert!(runtime.queue_rule_event(
        actor,
        None,
        v2::RuleEvent::Fire,
        rules::RuleReceipts {
            fire: Some(*fire),
            ..Default::default()
        }
    ));
    let fired = crate::runtime::FiredWeapon {
        handle: fire.weapon,
        classname: s2sdk::GetEntityClassname(fire.weapon).to_string(),
        item_definition: fire.item_definition,
    };
    let (switch_weight, alternates) = super::super::composed::weapon_action_choices(actor, &fired, u32::MAX, 1).unwrap();
    assert_eq!(switch_weight, 0, "mixed policy excludes an impossible switch instead of rolling it");
    assert!(alternates.is_empty());
    // An active gun at the kill event is not a valid substitute for the killing weapon receipt.
    assert!(runtime.queue_rule_event(actor, LivePlayer::resolve_present(5), v2::RuleEvent::Kill, Default::default()));
    let work = take_rules(&mut runtime);
    assert_eq!(work.len(), 2);
    let _active = quick_defuse::ActiveRuntime::install(runtime);
    for work in work {
        assert!(matches!(work.actions.as_slice(), [v2::RuleAction::Heal { .. }]));
        rules::execute(work);
    }
    assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 100);
}

#[test]
fn kill_event_captures_the_weapon_for_standalone_disarm() {
    unsafe extern "C" fn event_slot(_: usize, field: &Str) -> i32 {
        if field.as_str() == "attacker" { 2 } else { 5 }
    }
    unsafe extern "C" fn event_weapon(_: usize, _: &Str) -> Str {
        Str::from_str("revolver")
    }
    unsafe extern "C" fn weapons(_: i32) -> plugify::Arr<i32> {
        plugify::Arr::from(vec![123])
    }
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,"modes":[{
        "id":"composed","enabled":true,"name":"C","description":"C","base":{"rules":[
            {"when":{"trigger":"on_kill"},"do":[{"action":"disarm_or_switch_weapon","switch_weight":0,"drop_weight":1}]}
        ]}}]}"#,
    );
    add_composed_second(&mut runtime);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_IsFakeClient = formal53_fake_client; s2sdk::__s2sdk_GetClientWeapons = weapons;
            s2sdk::__s2sdk_GetEventPlayerSlot = event_slot; s2sdk::__s2sdk_GetEventString = event_weapon;
            effects::__s2sdk_GetWeaponItemDefinition = takeover_weapon_item_definition;
        }
    };
    runtime.event("player_death", 0);
    let [work] = take_rules(&mut runtime).try_into().ok().unwrap();
    assert!(matches!(work.actions.as_slice(), [v2::RuleAction::DisarmOrSwitchWeapon { .. }]));
    assert_eq!(work.fired.unwrap().handle, 123);
}

#[test]
fn freeze_time_birth_executes_spawn_rules_without_admitting_combat_rules() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{
        "schema_version":2,
        "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"rules":[
            {"when":{"trigger":"on_spawn"},"do":[{"action":"heal","fixed":7}]},
            {"when":{"trigger":"on_fire"},"do":[{"action":"heal","fixed":100}]}
        ]}}]
    }"#,
    );
    let _sdk = unsafe {
        mock_imports! { s2sdk::__s2sdk_IsFakeClient = formal53_fake_client; }
    };
    let mut controller = v2::RoundController::new(runtime.controller.config().cloned(), runtime.controller.capabilities()).unwrap();
    controller.force_next(funrounds_core::NextMode::Id("composed".into())).unwrap();
    let round = controller.round_key(10);
    assert!(controller.start_round(round, false, &mut runtime.rng));
    runtime.controller = controller;
    runtime.round = Some(round);
    runtime.effects.clear();
    runtime.birth_layers.clear();
    let player = LivePlayer::resolve(2).unwrap();
    let task = runtime.combat_task(player).unwrap();
    runtime.prepare_birth(task);
    let action = EngineAction::Loadout(task, player, Vec::new());
    let prepared = runtime
        .take_equipment_effect(&action)
        .unwrap()
        .expect("freeze-time birth prepares equipment");
    runtime.finish_equipment_effect(prepared.map_epoch, &action, prepared.effect, Ok(Ok(())));
    assert_eq!(runtime.controller.phase(), funrounds_core::Phase::Preparing);
    assert!(!runtime.queue_rule_event(player, None, v2::RuleEvent::Fire, Default::default()));
    let mut work = take_rules(&mut runtime);
    assert_eq!(work.len(), 1);
    let _active = quick_defuse::ActiveRuntime::install(runtime);
    rules::execute(work.pop().unwrap());
    assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 97);
}

#[test]
fn queued_on_hit_hold_and_chicken_require_native_pawn_ownership_before_takeover_settles() {
    assert_queued_on_hit_source_is_current(true);
}

#[test]
fn queued_on_hit_hold_and_chicken_require_the_attacker_to_still_be_alive() {
    assert_queued_on_hit_source_is_current(false);
}

fn assert_queued_on_hit_source_is_current(takeover: bool) {
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    static SOURCE_ALIVE: AtomicBool = AtomicBool::new(true);
    static HOLD_WRITES: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "C" fn alive(slot: i32) -> bool {
        slot != 2 || SOURCE_ALIVE.load(Relaxed)
    }
    unsafe extern "C" fn health(slot: i32) -> i32 {
        if slot != 2 || SOURCE_ALIVE.load(Relaxed) { 80 } else { 0 }
    }
    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == 2 { s2sdk::CSTeam::T } else { s2sdk::CSTeam::CT }
    }
    unsafe extern "C" fn model(_: i32) -> Str {
        Str::from_str("models/player/test.vmdl")
    }
    unsafe extern "C" fn movement(_: i32, _: s2sdk::MoveType) {
        HOLD_WRITES.fetch_add(1, Relaxed);
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,
            "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"rules":[{
                "when":{"trigger":"on_hit","source":"enemy_damage"},"do":[
                    {"action":"target_control","effect":"hold","duration_seconds":1,"movement":true,"fire":false},
                    {"action":"temporary_chicken","duration_seconds":3}
                ]}]}}]}"#,
    );
    add_composed_second(&mut runtime);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_IsFakeClient = formal53_fake_client; s2sdk::__s2sdk_GetClientTeam = team;
            s2sdk::__s2sdk_IsClientAlive = alive; s2sdk::__s2sdk_GetClientHealth = health;
            s2sdk::__s2sdk_SetEntityMoveType = movement; s2sdk::__s2sdk_GetEntityModel = model;
        }
    };
    SOURCE_ALIVE.store(true, Relaxed);
    HOLD_WRITES.store(0, Relaxed);
    let actor = LivePlayer::resolve(2).unwrap();
    let target = LivePlayer::resolve(5).unwrap();
    assert!(runtime.queue_rule_event(
        actor,
        Some(target),
        v2::RuleEvent::Hit {
            direct_firearm: true,
            lethal: false,
            health_loss: true
        },
        Default::default()
    ));
    let work = take_rules(&mut runtime).pop().unwrap();
    assert_eq!(work.actions.len(), 2);
    if takeover {
        runtime.queue_bot_takeover(7);
        TAKEOVER_PAWN_CONTROLLER.store(107, Relaxed);
        assert_eq!(LivePlayer::resolve(2), Some(actor), "the donor's forward link still looks live");
        assert_eq!(actor.pawn_controller_handle(), Some(107));
        assert!(runtime.pending_takeovers.iter().any(|task| task.slot == 7));
    } else {
        // The native death precedes the event that retires the tracker identity.
        SOURCE_ALIVE.store(false, Relaxed);
        assert_eq!(LivePlayer::resolve_present(2), Some(actor));
    }
    let _active = quick_defuse::ActiveRuntime::install(runtime);
    rules::execute(work);
    assert_eq!(HOLD_WRITES.load(Relaxed), 0);
    quick_defuse::in_runtime(|runtime| {
        assert_eq!(runtime.players.identity(actor.slot).unwrap().pawn_handle, 200);
        assert_eq!(runtime.combat_task(actor).is_none(), takeover);
        assert!(
            runtime.effects[&5].can_become_timed_chicken(false),
            "queued chicken did not take the target lease"
        );
    });
}

#[test]
fn queued_knockback_and_hold_require_the_targets_native_pawn_ownership() {
    use std::sync::atomic::{AtomicI32, AtomicUsize};
    static TARGET_CONTROLLER: AtomicI32 = AtomicI32::new(105);
    static VELOCITY_WRITES: AtomicUsize = AtomicUsize::new(0);
    static HOLDS: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "C" fn controller(pawn: usize, class: &Str, field: &Str, index: i32) -> i32 {
        if pawn == 500 && class.as_str() == "CBasePlayerPawn" && field.as_str() == "m_hController" {
            TARGET_CONTROLLER.load(Relaxed)
        } else {
            unsafe { takeover_get_schema_entity_handle(pawn, class, field, index) }
        }
    }
    unsafe extern "C" fn pawn(slot: i32) -> usize {
        if slot == 7 { 500 } else { unsafe { exact_takeover_pawn(slot) } }
    }
    unsafe extern "C" fn origin(slot: i32) -> Vec3 {
        Vec3::from([slot as f32, 0.0, 0.0])
    }
    unsafe extern "C" fn set_velocity(_: i32, _: &Vec3) {
        VELOCITY_WRITES.fetch_add(1, Relaxed);
    }
    unsafe extern "C" fn hold(_: i32, _: s2sdk::MoveType) {
        HOLDS.fetch_add(1, Relaxed);
    }
    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == 2 { s2sdk::CSTeam::T } else { s2sdk::CSTeam::CT }
    }
    unsafe extern "C" fn velocity(_: i32) -> Vec3 {
        Vec3::from([150.0, 0.0, 0.0])
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,"modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"rules":[{
            "when":{"trigger":"on_hit","source":"enemy_damage"},"do":[
               {"action":"knockback","impulse":150},
               {"action":"target_control","effect":"hold","duration_seconds":1,"movement":true,"fire":false}
            ]}]}}]}"#,
    );
    add_composed_second(&mut runtime);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_IsFakeClient = formal53_fake_client; s2sdk::__s2sdk_GetClientTeam = team;
            s2sdk::__s2sdk_GetClientPawn = pawn; s2sdk::__s2sdk_GetEntSchemaEnt2 = controller;
            s2sdk::__s2sdk_GetClientAbsOrigin = origin; s2sdk::__s2sdk_GetClientAbsVelocity = velocity;
            s2sdk::__s2sdk_SetClientAbsVelocity = set_velocity; s2sdk::__s2sdk_SetEntityMoveType = hold;
        }
    };
    TARGET_CONTROLLER.store(105, Relaxed);
    VELOCITY_WRITES.store(0, Relaxed);
    HOLDS.store(0, Relaxed);
    let actor = LivePlayer::resolve(2).unwrap();
    let target = LivePlayer::resolve(5).unwrap();
    let old_task = runtime.combat_task(target).unwrap();
    assert!(runtime.queue_rule_event(
        actor,
        Some(target),
        v2::RuleEvent::Hit {
            direct_firearm: true,
            lethal: false,
            health_loss: true
        },
        rules::RuleReceipts {
            damage: Some(rules::RuleDamageReceipt { health_loss: 40 }),
            ..Default::default()
        }
    ));
    let work = take_rules(&mut runtime).pop().unwrap();
    assert_eq!(work.actions.len(), 2);
    runtime.queue_bot_takeover(7);
    TARGET_CONTROLLER.store(107, Relaxed);
    assert_eq!(LivePlayer::resolve(5), Some(target));
    assert_eq!(runtime.players.identity(5), Some(old_task.player));
    assert!(runtime.combat_task(target).is_none());
    assert_eq!(target.pawn_controller_handle(), Some(107));

    let _active = quick_defuse::ActiveRuntime::install(runtime);
    rules::execute(work);
    assert_eq!(VELOCITY_WRITES.load(Relaxed), 0);
    assert_eq!(HOLDS.load(Relaxed), 0);
}

#[test]
fn heal_native_max_health_uses_the_pawn_value_below_configured_base_health() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for (action, expected) in [
        (r#"{"action":"heal","fixed":100,"cap":"native_max_health"}"#, 100),
        (
            r#"{"action":"heal","max_health_fraction":0.5,"max_health_basis":"native_max_health"}"#,
            90,
        ),
    ] {
        let source = format!(
            r#"{{"schema_version":2,"modes":[{{"id":"composed","name":"C","description":"C","enabled":true,
            "base":{{"modifiers":{{"health":120}},"rules":[{{"when":{{"trigger":"on_fire"}},"do":[{action}]}}]}}}}]}}"#
        );
        let (mut runtime, _base) = composed_runtime(&source);
        let _sdk = unsafe {
            mock_imports! { s2sdk::__s2sdk_IsFakeClient = formal53_fake_client; }
        };
        TAKEOVER_HEALTH.store(40, Relaxed);
        let actor = LivePlayer::resolve(2).unwrap();
        assert_eq!(runtime.life_state(2).unwrap().modifiers.health, 120);
        assert_eq!(
            s2sdk::GetEntSchema2(
                actor.pawn_handle as usize,
                &Str::from_str("CBaseEntity"),
                &Str::from_str("m_iMaxHealth"),
                0
            ),
            100
        );
        assert!(runtime.queue_rule_event(actor, None, v2::RuleEvent::Fire, Default::default()));
        let work = take_rules(&mut runtime).pop().unwrap();
        let _active = quick_defuse::ActiveRuntime::install(runtime);
        rules::execute(work);
        assert_eq!(TAKEOVER_HEALTH.load(Relaxed), expected);
    }
}

#[test]
fn enormous_damage_fraction_heals_to_the_configured_cap_without_overflow() {
    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == 2 { s2sdk::CSTeam::T } else { s2sdk::CSTeam::CT }
    }
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for (cap, expected) in [("base_health", 120), ("none", i32::MAX)] {
        let source = format!(
            r#"{{"schema_version":2,"modes":[{{"id":"composed","name":"C","description":"C","enabled":true,
            "base":{{"modifiers":{{"health":120}},"rules":[{{"when":{{"trigger":"on_hurt","source":"enemy_damage"}},"do":[
                {{"action":"heal","fixed":10,"max_health_fraction":0.5,"damage_fraction":1e20,"cap":"{cap}"}}
            ]}}]}}}}]}}"#
        );
        let (mut runtime, _base) = composed_runtime(&source);
        add_composed_second(&mut runtime);
        let _sdk = unsafe {
            mock_imports! { s2sdk::__s2sdk_IsFakeClient = formal53_fake_client; s2sdk::__s2sdk_GetClientTeam = team; }
        };
        TAKEOVER_HEALTH.store(30, Relaxed);
        let actor = LivePlayer::resolve(2).unwrap();
        assert!(runtime.queue_rule_event(
            actor,
            LivePlayer::resolve(5),
            v2::RuleEvent::Hurt { direct_firearm: true },
            rules::RuleReceipts {
                damage: Some(rules::RuleDamageReceipt { health_loss: 40 }),
                ..Default::default()
            }
        ));
        let work = take_rules(&mut runtime).pop().unwrap();
        let _active = quick_defuse::ActiveRuntime::install(runtime);
        rules::execute(work);
        assert_eq!(TAKEOVER_HEALTH.load(Relaxed), expected, "cap: {cap}");
    }
}

#[test]
fn fire_only_hold_cannot_win_or_extend_an_existing_launcher_ice_gate() {
    use std::sync::atomic::{AtomicBool, AtomicI64};
    static HELD: AtomicBool = AtomicBool::new(false);
    static FLAGS: AtomicI64 = AtomicI64::new(1);
    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == 2 { s2sdk::CSTeam::T } else { s2sdk::CSTeam::CT }
    }
    unsafe extern "C" fn movement(pawn: i32) -> s2sdk::MoveType {
        if pawn == 500 && HELD.load(Relaxed) {
            s2sdk::MoveType::None
        } else {
            s2sdk::MoveType::Walk
        }
    }
    unsafe extern "C" fn set_movement(pawn: i32, kind: s2sdk::MoveType) {
        assert_eq!(pawn, 500);
        HELD.store(kind == s2sdk::MoveType::None, Relaxed);
    }
    unsafe extern "C" fn schema(entity: usize, class: &Str, field: &Str, index: i32) -> i64 {
        if entity == 500 && field.as_str() == "m_fFlags" {
            FLAGS.load(Relaxed)
        } else {
            unsafe { takeover_get_schema(entity, class, field, index) }
        }
    }
    unsafe extern "C" fn write_schema(entity: usize, class: &Str, field: &Str, value: i64, notify: bool, index: i32) {
        if entity == 500 && field.as_str() == "m_fFlags" {
            FLAGS.store(value, Relaxed);
        } else {
            unsafe { takeover_set_schema(entity, class, field, value, notify, index) };
        }
    }
    unsafe extern "C" fn gate(_: bool, _: crate::imomoe_native_base::TargetAttackCallback) -> bool {
        true
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,"modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"rules":[{
            "when":{"trigger":"on_hit","source":"enemy_damage"},"do":{"pick_branch":[
                {"id":"fire","weight":1000000,"do":[{"action":"target_control","effect":"hold","duration_seconds":6,"movement":false,"fire":true}]},
                {"id":"heal","weight":1,"do":[{"action":"heal","fixed":5,"cap":"base_health"}]}
            ]}
        }]}}]}"#,
    );
    add_composed_second(&mut runtime);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientTeam = team; s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
            s2sdk::__s2sdk_GetEntityMoveType = movement; s2sdk::__s2sdk_SetEntityMoveType = set_movement;
            s2sdk::__s2sdk_GetEntSchema2 = schema; s2sdk::__s2sdk_SetEntSchema2 = write_schema;
            imomoe_native_base::__imomoe_native_base_SetTargetAttackCallback = gate;
        }
    };
    HELD.store(false, Relaxed);
    FLAGS.store(1, Relaxed);
    TAKEOVER_GAME_TIME.store(10.0f32.to_bits(), Relaxed);
    TAKEOVER_HEALTH.store(100, Relaxed); // Cap prevents the heal from competing before ice.
    let actor = LivePlayer::resolve(2).unwrap();
    let target = LivePlayer::resolve(5).unwrap();
    let hit = v2::RuleEvent::Hit {
        direct_firearm: true,
        lethal: false,
        health_loss: true,
    };
    assert!(runtime.queue_rule_event(actor, Some(target), hit, Default::default()));
    let queued_hold = take_rules(&mut runtime).pop().unwrap();
    assert!(matches!(queued_hold.actions.as_slice(), [v2::RuleAction::TargetControl(_)]));

    assert!(runtime.freeze_ice_target(target, 12.0).unwrap());
    assert!(HELD.load(Relaxed));
    assert_eq!(FLAGS.load(Relaxed), 1 | crate::game::FROZEN_VIEW);
    TAKEOVER_HEALTH.store(80, Relaxed);
    assert!(runtime.queue_rule_event(actor, Some(target), hit, Default::default()));
    let feasible = take_rules(&mut runtime).pop().unwrap();
    assert!(matches!(feasible.actions.as_slice(), [v2::RuleAction::Heal { .. }]));
    let _active = quick_defuse::ActiveRuntime::install(runtime);
    rules::execute(queued_hold); // Admitted before ice took the gate; dispatch must recheck.
    rules::execute(feasible);
    assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 85);
    quick_defuse::in_runtime(|runtime| {
        let effect = runtime.effects.get_mut(&5).unwrap();
        effect.expire_recipe_holds(11.99).unwrap();
        assert!(effect.ice_frozen());
        effect.expire_recipe_holds(12.0).unwrap();
        assert!(!effect.ice_frozen(), "the stale fire hold must not extend ice");
        assert!(effect.recipe_resource_free(super::super::leases::Resource::FireGate));
    });
    assert!(!HELD.load(Relaxed));
    assert_eq!(FLAGS.load(Relaxed), 1);
    TAKEOVER_GAME_TIME.store(0.0f32.to_bits(), Relaxed);
}

#[test]
fn interval_rules_in_the_same_winning_slot_keep_independent_cadences() {
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,
            "defaults":{"base":{"rules":[{"slot":"pulse","when":{"trigger":"on_interval","interval_seconds":0.5,"team_relation":"any"},
                "do":[{"action":"heal","fixed":99}]}]}},
            "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"rules":[
                {"id":"fast","slot":"pulse","when":{"trigger":"on_interval","interval_seconds":1,"team_relation":"any"},"do":[{"action":"heal","fixed":1}]},
                {"slot":"pulse","when":{"trigger":"on_interval","interval_seconds":2,"team_relation":"any"},"do":[{"action":"heal","fixed":2}]}
             ]}}]}"#,
    );
    add_composed_second(&mut runtime);
    let _sdk = unsafe {
        mock_imports! { s2sdk::__s2sdk_IsFakeClient = formal53_fake_client; }
    };
    let task = runtime.combat_task(LivePlayer::resolve(2).unwrap()).unwrap();
    for (now, expected) in [
        (10.0, &[][..]),
        (10.5, &[][..]),
        (11.0, &[1][..]),
        (12.0, &[1, 2][..]),
        (13.0, &[1][..]),
        (14.0, &[1, 2][..]),
    ] {
        runtime.update_rule_observers(now);
        let heals = take_rules(&mut runtime)
            .into_iter()
            .filter(|work| work.task == task)
            .map(|work| {
                let [v2::RuleAction::Heal { fixed: Some(heal), .. }] = work.actions.as_slice() else {
                    panic!("expected one heal");
                };
                *heal
            })
            .collect::<Vec<_>>();
        assert_eq!(heals, expected, "game time {now}");
    }
}

#[test]
fn timed_preset_replacing_named_interval_starts_its_own_clock() {
    assert_interval_replacement_starts_fresh(2);
}

#[test]
fn timed_preset_replacing_identical_interval_uses_its_own_source_clock() {
    assert_interval_replacement_starts_fresh(10);
}

fn assert_interval_replacement_starts_fresh(period: i32) {
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let config = r#"{"schema_version":2,
            "presets":{"faster":{"rules":[
                {"id":"pulse","slot":"pulse","when":{"trigger":"on_interval","interval_seconds":REPLACEMENT,"team_relation":"any"},
                 "do":[{"action":"heal","fixed":REPLACEMENT}]}
            ]}},
            "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"rules":[
                {"id":"pulse","slot":"pulse","when":{"trigger":"on_interval","interval_seconds":10,"team_relation":"any"},
                 "do":[{"action":"heal","fixed":10}]}
            ]}}]}"#
        .replace("REPLACEMENT", &period.to_string());
    let (mut runtime, _base) = composed_runtime(&config);
    add_composed_second(&mut runtime);
    let _sdk = unsafe {
        mock_imports! { s2sdk::__s2sdk_IsFakeClient = formal53_fake_client; }
    };
    let task = runtime.combat_task(LivePlayer::resolve(2).unwrap()).unwrap();
    let observe = |runtime: &mut Runtime, now: f32| {
        runtime.update_rule_observers(now);
        take_rules(runtime).into_iter().filter(|work| work.task == task).collect::<Vec<_>>()
    };
    assert!(observe(&mut runtime, 0.0).is_empty());
    assert!(observe(&mut runtime, 8.0).is_empty());
    runtime.apply_rule_preset(task, "faster", 30.0, 9.0).unwrap();
    assert!(observe(&mut runtime, 9.0).is_empty());
    let due = 9.0 + period as f32;
    assert!(observe(&mut runtime, 10.0).is_empty(), "the old deadline is not inherited");
    assert!(observe(&mut runtime, due - 0.01).is_empty());
    let fired = observe(&mut runtime, due);
    assert!(
        matches!(fired.as_slice(), [work] if matches!(work.actions.as_slice(), [v2::RuleAction::Heal { fixed: Some(amount), .. }] if *amount == period))
    );
}

#[test]
fn grapple_movement_lease_excludes_rule_hold_at_draw_and_dispatch() {
    use super::super::leases::Resource;
    use std::sync::atomic::AtomicU32;
    static GRAVITY: AtomicU32 = AtomicU32::new(1.0f32.to_bits());
    unsafe extern "C" fn gravity(_: i32) -> f32 {
        f32::from_bits(GRAVITY.load(Relaxed))
    }
    unsafe extern "C" fn set_gravity(_: i32, gravity: f32) {
        GRAVITY.store(gravity.to_bits(), Relaxed);
    }
    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == 2 { s2sdk::CSTeam::T } else { s2sdk::CSTeam::CT }
    }
    unsafe extern "C" fn use_held(_: i32, _: i32) -> u64 {
        1 << 5
    }
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,"modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{
            "mechanisms":{"grapple":{}},
            "rules":[{"when":{"trigger":"on_hit","source":"enemy_damage"},"do":{"pick_branch":[
                {"id":"hold","weight":1000000,"do":[{"action":"target_control","effect":"hold","duration_seconds":2,"movement":true,"fire":false}]},
                {"id":"heal","weight":1,"do":[{"action":"heal","fixed":5,"cap":"base_health"}]}
            ]}}]
        }}]}"#,
    );
    add_composed_second(&mut runtime);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientTeam = team; s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
            s2sdk::__s2sdk_GetClientButtons = use_held;
            s2sdk::__s2sdk_GetClientGravity = gravity; s2sdk::__s2sdk_SetClientGravity = set_gravity;
        }
    };
    GRAVITY.store(1.0f32.to_bits(), Relaxed);
    let actor = LivePlayer::resolve(2).unwrap();
    let target = LivePlayer::resolve(5).unwrap();
    let task = runtime.combat_task(target).unwrap();
    let hit = v2::RuleEvent::Hit {
        direct_firearm: true,
        lethal: false,
        health_loss: true,
    };
    TAKEOVER_HEALTH.store(100, Relaxed);
    assert!(runtime.queue_rule_event(actor, Some(target), hit, Default::default()));
    let hold = take_rules(&mut runtime).pop().unwrap();
    assert!(matches!(hold.actions.as_slice(), [v2::RuleAction::TargetControl(_)]));

    runtime.use_target_hook_ready = true;
    let settings = runtime.life_state(5).unwrap().mechanisms.grapple.unwrap();
    runtime
        .start_grapple(task, target, plugify::Vec3 { x: 100.0, y: 0.0, z: 0.0 }, settings)
        .unwrap();
    assert_eq!(s2sdk::GetEntityMoveType(target.pawn_handle), s2sdk::MoveType::Walk);
    assert_eq!(runtime.effects[&5].recipe_resource_owner(Resource::Movement), Some(Mechanism::Grapple));
    TAKEOVER_HEALTH.store(80, Relaxed);
    assert!(runtime.queue_rule_event(actor, Some(target), hit, Default::default()));
    let heal = take_rules(&mut runtime).pop().unwrap();
    assert!(matches!(heal.actions.as_slice(), [v2::RuleAction::Heal { .. }]));
    let _active = quick_defuse::ActiveRuntime::install(runtime);
    rules::execute(hold);
    rules::execute(heal);
    quick_defuse::in_runtime(|runtime| {
        assert_eq!(runtime.effects[&5].recipe_resource_owner(Resource::Movement), Some(Mechanism::Grapple));
        assert_eq!(runtime.effects[&5].hud_effects()[2].1, None);
        assert_eq!(runtime.faults.operation_warning_count(), 0);
    });
    assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 85);
}

#[test]
fn revoking_live_launcher_grant_disarms_and_invalidates_queued_shots() {
    assert_launcher_retires_after_overlay_expires(false);
}

#[test]
fn expiring_launcher_to_different_base_retires_arm_and_keeps_shot_accounting() {
    assert_launcher_retires_after_overlay_expires(true);
}

fn assert_launcher_retires_after_overlay_expires(has_base: bool) {
    use super::super::leases::Resource;
    use std::sync::{
        Mutex,
        atomic::{AtomicBool, AtomicI64},
    };
    static INSPECT: AtomicBool = AtomicBool::new(false);
    static ATTACK: AtomicBool = AtomicBool::new(false);
    static PRIMARY_TICK: AtomicI64 = AtomicI64::new(20);
    static FIRED: Mutex<Vec<u16>> = Mutex::new(Vec::new());
    unsafe extern "C" fn fire(_: i32, definition: u16) -> bool {
        FIRED.lock().unwrap().push(definition);
        true
    }
    unsafe extern "C" fn trace(
        _: &Vec3,
        end: &Vec3,
        _: i32,
        _: i32,
        at: &mut Vec3,
        fraction: &mut f64,
        _: &mut bool,
        _: &mut i32,
        _: &mut bool,
    ) -> bool {
        *at = *end;
        *fraction = 1.0;
        true
    }
    unsafe extern "C" fn inspect(_: i32) -> i32 {
        i32::from(INSPECT.load(Relaxed))
    }
    unsafe extern "C" fn buttons(_: i32, _: i32) -> u64 {
        u64::from(ATTACK.load(Relaxed))
    }
    unsafe extern "C" fn eye(_: i32) -> plugify::Vec3 {
        plugify::Vec3::default()
    }
    unsafe extern "C" fn read(entity: usize, class: &Str, field: &Str, index: i32) -> i64 {
        if entity == 123 && field.as_str() == "m_nNextPrimaryAttackTick" {
            PRIMARY_TICK.load(Relaxed)
        } else {
            unsafe { takeover_get_schema(entity, class, field, index) }
        }
    }
    unsafe extern "C" fn write(entity: usize, class: &Str, field: &Str, value: i64, notify: bool, index: i32) {
        if entity == 123 && field.as_str() == "m_nNextPrimaryAttackTick" {
            PRIMARY_TICK.store(value, Relaxed);
        } else {
            unsafe { takeover_set_schema(entity, class, field, value, notify, index) };
        }
    }
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let source = r#"{"schema_version":2,
            "presets":{"launcher":{"mechanisms":{"grenade_launcher":{"shots_per_life":2,"cooldown_seconds":0,
                "payloads":[{"kind":"native_shot","weapon":"nova","weight":1}]}}}},
            "modes":[{"id":"composed","name":"C","description":"C","enabled":true BASE}]}"#;
    let base = if has_base {
        r#","base":{"mechanisms":{"grenade_launcher":{"shots_per_life":2,"cooldown_seconds":0,
                "payloads":[{"kind":"native_shot","weapon":"xm1014","weight":1}]}}}"#
    } else {
        ""
    };
    let (mut runtime, _base) = composed_runtime(&source.replace(" BASE", base));
    let _gear = mock_overlay_equipment(200);
    let _sdk = unsafe {
        mock_imports! {
            imomoe_native_base::__imomoe_native_base_GetLookAtWeaponButtonState = inspect;
            imomoe_native_base::__imomoe_native_base_FireNativeWeaponShot = fire; s2sdk::__s2sdk_TraceLine = trace;
            s2sdk::__s2sdk_GetClientButtons = buttons; s2sdk::__s2sdk_GetClientEyePosition = eye; s2sdk::__s2sdk_GetClientEyeAngles = eye;
            s2sdk::__s2sdk_GetEntSchema2 = read; s2sdk::__s2sdk_SetEntSchema2 = write;
        }
    };
    FIRED.lock().unwrap().clear();
    PRIMARY_TICK.store(20, Relaxed);
    TAKEOVER_GAME_TIME.store(10.0f32.to_bits(), Relaxed);
    let task = runtime.combat_task(LivePlayer::resolve(2).unwrap()).unwrap();
    runtime.apply_rule_preset(task, "launcher", 1.0, 10.0).unwrap();
    let sample = |runtime: &mut Runtime, tick, inspect, attack| {
        INSPECT.store(inspect, Relaxed);
        ATTACK.store(attack, Relaxed);
        runtime.update_launcher(s2sdk::GetGameTime(), tick);
    };
    sample(&mut runtime, 100, false, false);
    sample(&mut runtime, 101, true, false);
    sample(&mut runtime, 102, false, true);
    let fired = runtime.take_launcher_command(2, 200, 102).unwrap();
    let _active = quick_defuse::ActiveRuntime::install(runtime);
    super::super::launcher::execute(fired);
    assert_eq!(*FIRED.lock().unwrap(), [35]); // Nova.
    let stale = quick_defuse::in_runtime(|runtime| {
        sample(runtime, 103, false, false);
        sample(runtime, 104, false, true);
        let stale = runtime.take_launcher_command(2, 200, 104).unwrap();
        assert!(runtime.action_valid(&EngineAction::GrenadeLauncher(stale)));
        sample(runtime, 105, false, false);
        sample(runtime, 106, false, true); // Leave another native command pending at expiry.
        assert_eq!(
            runtime.effects[&2].recipe_resource_owner(Resource::FireGate),
            Some(Mechanism::GrenadeLauncher)
        );
        assert_eq!(PRIMARY_TICK.load(Relaxed), i64::from(i32::MAX));

        TAKEOVER_GAME_TIME.store(11.0f32.to_bits(), Relaxed);
        runtime.expire_rule_buffs(11.0);
        assert!(!runtime.effects[&2].launcher.is_armed());
        assert!(runtime.effects[&2].recipe_resource_free(Resource::FireGate));
        assert_eq!(PRIMARY_TICK.load(Relaxed), 20);
        assert!(runtime.take_launcher_command(2, 200, 106).is_none());
        assert!(!runtime.action_valid(&EngineAction::GrenadeLauncher(stale)));
        stale
    });
    let next = quick_defuse::in_runtime(|runtime| {
        if !has_base {
            runtime.apply_rule_preset(task, "launcher", 1.0, 11.0).unwrap();
        }
        sample(runtime, 107, false, false);
        sample(runtime, 108, true, false);
        assert!(runtime.effects[&2].launcher.is_armed());
        assert!(!runtime.action_valid(&EngineAction::GrenadeLauncher(stale)));
        sample(runtime, 109, false, true);
        runtime.take_launcher_command(2, 200, 109).unwrap()
    });
    super::super::launcher::execute(stale);
    super::super::launcher::execute(next);
    assert_eq!(*FIRED.lock().unwrap(), [35, if has_base { 25 } else { 35 }]);
    quick_defuse::in_runtime(|runtime| {
        sample(runtime, 110, false, false);
        sample(runtime, 111, false, true);
        assert!(runtime.take_launcher_command(2, 200, 111).is_none(), "the life has spent both shots");
    });
    TAKEOVER_GAME_TIME.store(0.0f32.to_bits(), Relaxed);
}

#[test]
fn revoking_chrono_teleport_cancels_the_unconfirmed_native_shot() {
    use std::sync::atomic::AtomicBool;
    static SHOT_FIRED: AtomicBool = AtomicBool::new(false);
    static MOVE_WRITE: AtomicBool = AtomicBool::new(false);
    unsafe extern "C" fn movement(_: i32, _: s2sdk::MoveType) {
        MOVE_WRITE.store(true, Relaxed);
    }
    unsafe extern "C" fn eye(_: i32) -> Vec3 {
        [0.0, 0.0, 48.0].into()
    }
    unsafe extern "C" fn angles(_: i32) -> Vec3 {
        Vec3::default()
    }
    unsafe extern "C" fn schema(entity: usize, class: &Str, field: &Str, index: i32) -> i64 {
        match field.as_str() {
            "m_pCollision" => 1,
            "m_iClip1" => i64::from(!SHOT_FIRED.load(Relaxed)),
            _ => unsafe { takeover_get_schema(entity, class, field, index) },
        }
    }
    unsafe extern "C" fn fire_time(_: usize, _: &Str, _: &Str, _: i32) -> f64 {
        if SHOT_FIRED.load(Relaxed) { 11.0 } else { 0.0 }
    }
    unsafe extern "C" fn bounds(_: usize, _: &Str, field: &Str, _: i32) -> Vec3 {
        if field.as_str() == "m_vecMins" {
            [-16.0, -16.0, 0.0].into()
        } else {
            [16.0, 16.0, 72.0].into()
        }
    }
    unsafe extern "C" fn wall(
        _: i32,
        start: &Vec3,
        end: &Vec3,
        _: &Vec3,
        _: &Vec3,
        point: &mut Vec3,
        fraction: &mut f32,
        hit: &mut bool,
        _: &mut i32,
        _: &mut bool,
        normal: &mut Vec3,
    ) -> bool {
        if start == end {
            *fraction = 1.0;
            *point = *end;
        } else {
            *fraction = 0.5;
            *point = [100.0, 0.0, 48.0].into();
            *normal = [-1.0, 0.0, 0.0].into();
            *hit = true;
        }
        true
    }

    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,"presets":{"no_transfer":{"mechanisms":{"chrono":null}}},
        "modes":[{"id":"composed","name":"C","description":"C","enabled":true,
            "world":{"taser_charge":1},
            "base":{"loadout":{"weapons":["taser"]},"mechanisms":{"chrono":{"teleport":{"max_distance":200}}}}}]}"#,
    );
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetEntSchema2 = schema; s2sdk::__s2sdk_GetEntSchemaFloat2 = fire_time;
            s2sdk::__s2sdk_GetEntSchemaVector3D2 = bounds; s2sdk::__s2sdk_GetClientEyePosition = eye;
            s2sdk::__s2sdk_GetClientEyeAngles = angles; s2sdk::__s2sdk_SetEntityMoveType = movement;
            imomoe_native_base::__imomoe_native_base_TracePlayerMovementHull = wall;
        }
    };
    let player = LivePlayer::resolve(2).unwrap();
    let task = runtime.combat_task(player).unwrap();
    let weapon = s2sdk::GetClientActiveWeapon(2);
    let mut damage = hit(0, 100.0);
    damage.attacker = player.pawn_handle;
    damage.weapon = weapon;
    SHOT_FIRED.store(false, Relaxed);
    assert!(runtime.chrono_attempt(weapon));
    assert!(runtime.blocks_chrono_damage(&damage), "pre-callback captured a teleport shot");

    runtime.apply_rule_preset(task, "no_transfer", 1.0, 10.0).unwrap();
    assert!(!runtime.blocks_chrono_damage(&damage));
    runtime.expire_rule_buffs(11.0);
    assert!(runtime.life_state(2).unwrap().mechanisms.chrono.is_some());
    SHOT_FIRED.store(true, Relaxed);
    assert!(
        runtime.take_chrono_shot(weapon).is_none(),
        "the old post-callback cannot revive the revoked shot"
    );

    SHOT_FIRED.store(false, Relaxed);
    assert!(runtime.chrono_attempt(weapon));
    SHOT_FIRED.store(true, Relaxed);
    let shot = runtime.take_chrono_shot(weapon).expect("a new shot can use the restored teleport");
    MOVE_WRITE.store(false, Relaxed);
    runtime.finish_chrono_shot(shot, s2sdk::GetEntityAbsOrigin(player.pawn_handle));
    runtime.finish_chrono_shot(shot, [f32::NAN, 0.0, 0.0].into());
    assert!(!MOVE_WRITE.load(Relaxed), "no movement and an unreadable origin must not freeze");
    runtime.finish_chrono_shot(shot, [9.0, 20.0, 30.0].into());
    assert!(MOVE_WRITE.load(Relaxed), "a real displacement attempts to freeze");
}

#[test]
fn expired_movement_only_hold_survives_an_unlinked_bot_takeover() {
    assert_movement_only_hold_expiry(HoldExpiry::Takeover);
}

#[test]
fn movement_only_rule_hold_expires_at_its_deadline_without_attack_hold_demand() {
    assert_movement_only_hold_expiry(HoldExpiry::Normal);
}

#[test]
fn refused_walk_restore_stays_player_local_and_retries_until_confirmed() {
    assert_movement_only_hold_expiry(HoldExpiry::RefusedRestore);
}

enum HoldExpiry {
    Normal,
    Takeover,
    RefusedRestore,
}

fn assert_movement_only_hold_expiry(scenario: HoldExpiry) {
    use super::super::leases::Resource;
    use std::sync::atomic::AtomicBool;
    static HELD: AtomicBool = AtomicBool::new(false);
    static REFUSE_WALK: AtomicBool = AtomicBool::new(false);
    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == 2 { s2sdk::CSTeam::T } else { s2sdk::CSTeam::CT }
    }
    unsafe extern "C" fn movement(pawn: i32) -> s2sdk::MoveType {
        if pawn == 500 && HELD.load(Relaxed) {
            s2sdk::MoveType::None
        } else {
            s2sdk::MoveType::Walk
        }
    }
    unsafe extern "C" fn set_movement(pawn: i32, kind: s2sdk::MoveType) {
        assert_eq!(pawn, 500);
        if kind != s2sdk::MoveType::Walk || !REFUSE_WALK.load(Relaxed) {
            HELD.store(kind == s2sdk::MoveType::None, Relaxed);
        }
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,"modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"rules":[{
            "when":{"trigger":"on_hit","source":"enemy_damage"},
            "do":[{"action":"target_control","effect":"hold","duration_seconds":2,"movement":true,"fire":false}]
        },{
            "when":{"trigger":"on_fire"},"do":[{"action":"heal","fixed":5}]
        }]}}]}"#,
    );
    add_composed_second(&mut runtime);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_IsFakeClient = formal53_fake_client; s2sdk::__s2sdk_GetClientTeam = team;
            s2sdk::__s2sdk_GetEntityMoveType = movement; s2sdk::__s2sdk_SetEntityMoveType = set_movement;
            s2sdk::__s2sdk_GetClientPawn = exact_takeover_pawn;
        }
    };
    HELD.store(false, Relaxed);
    REFUSE_WALK.store(matches!(scenario, HoldExpiry::RefusedRestore), Relaxed);
    assert!(runtime.demands("target_movement_hold"));
    assert!(!runtime.demands("target_attack_hold"));
    assert!(!runtime.demands("grenade_launcher"));
    TAKEOVER_GAME_TIME.store(10.0f32.to_bits(), Relaxed);
    assert!(runtime.queue_rule_event(
        LivePlayer::resolve(2).unwrap(),
        LivePlayer::resolve(5),
        v2::RuleEvent::Hit {
            direct_firearm: true,
            lethal: false,
            health_loss: true
        },
        Default::default()
    ));
    let work = take_rules(&mut runtime).pop().unwrap();
    let _active = quick_defuse::ActiveRuntime::install(runtime);
    rules::execute(work);
    assert!(HELD.load(Relaxed));
    quick_defuse::in_runtime(|runtime| {
        assert_eq!(
            runtime.effects[&5].recipe_resource_owner(Resource::Movement),
            Some(Mechanism::TargetMovementHold)
        );
    });

    let frame = |now: f32| {
        TAKEOVER_GAME_TIME.store(now.to_bits(), Relaxed);
        TAKEOVER_TICK.fetch_add(1, Relaxed);
        quick_defuse::in_runtime(|runtime| {
            runtime.update();
        });
    };
    frame(11.99);
    assert!(HELD.load(Relaxed));
    if matches!(scenario, HoldExpiry::Takeover) {
        quick_defuse::in_runtime(|runtime| runtime.queue_bot_takeover(2));
        TAKEOVER_SECOND_PAWN.store(0, Relaxed);
        TAKEOVER_PAWN.store(0, Relaxed);
        assert!(LivePlayer::resolve_present(5).is_none() && LivePlayer::resolve_present(2).is_none());
        assert!(crate::game::pawn_is_living(500));
        frame(12.0);
        assert!(HELD.load(Relaxed), "the unlinked pawn has no verified slot yet");
        quick_defuse::in_runtime(|runtime| assert_eq!(runtime.effects[&5].hud_effects()[2].1, Some(12.0)));
        TAKEOVER_PAWN.store(500, Relaxed);
        frame(12.1);
        quick_defuse::in_runtime(|runtime| assert_eq!(runtime.effects[&2].identity.pawn_handle, 500));
    } else if matches!(scenario, HoldExpiry::RefusedRestore) {
        frame(12.0);
        let peer_work = quick_defuse::in_runtime(|runtime| {
            assert_eq!(runtime.controller.phase(), funrounds_core::Phase::Running);
            assert_eq!(runtime.faults.operation_warning_count(), 1);
            assert_eq!(runtime.effects[&5].hud_effects()[2].1, Some(12.0));
            assert_eq!(
                runtime.effects[&5].recipe_resource_owner(Resource::Movement),
                Some(Mechanism::TargetMovementHold)
            );
            TAKEOVER_HEALTH.store(80, Relaxed);
            assert!(runtime.queue_rule_event(LivePlayer::resolve(2).unwrap(), None, v2::RuleEvent::Fire, Default::default()));
            take_rules(runtime).pop().unwrap()
        });
        assert!(HELD.load(Relaxed));
        rules::execute(peer_work);
        assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 85, "the peer's heal runs while restoration is blocked");
        REFUSE_WALK.store(false, Relaxed);
        frame(12.1);
    } else {
        frame(12.0);
    }
    assert!(!HELD.load(Relaxed), "restore Walk on the verified pawn");
    let slot = if matches!(scenario, HoldExpiry::Takeover) { 2 } else { 5 };
    quick_defuse::in_runtime(|runtime| assert!(runtime.effects[&slot].recipe_resource_free(Resource::Movement)));
    TAKEOVER_GAME_TIME.store(0.0f32.to_bits(), Relaxed);
}

#[test]
fn movement_hold_refusal_leaves_the_round_and_peer_rule_actions_running() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{
        "schema_version":2,
        "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"rules":[{
            "when":{"trigger":"on_hit","source":"enemy_damage"},
            "do":[{"action":"target_control","effect":"hold","duration_seconds":1,"movement":true,"fire":false},{"action":"heal","fixed":5}]
        }]}}]
    }"#,
    );
    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == 2 { s2sdk::CSTeam::T } else { s2sdk::CSTeam::CT }
    }
    unsafe extern "C" fn walk(_: i32) -> s2sdk::MoveType {
        s2sdk::MoveType::Walk
    }
    unsafe extern "C" fn refuse(_: i32, _: s2sdk::MoveType) {}
    add_composed_second(&mut runtime);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_IsFakeClient = formal53_fake_client; s2sdk::__s2sdk_GetClientTeam = team;
            s2sdk::__s2sdk_GetEntityMoveType = walk; s2sdk::__s2sdk_SetEntityMoveType = refuse;
        }
    };
    TAKEOVER_HEALTH.store(80, Relaxed);
    let actor = LivePlayer::resolve(2).unwrap();
    let target = LivePlayer::resolve(5).unwrap();
    assert!(runtime.controller.capabilities().target_movement_hold);
    assert!(runtime.queue_rule_event(
        actor,
        Some(target),
        v2::RuleEvent::Hit {
            direct_firearm: true,
            lethal: false,
            health_loss: true
        },
        Default::default()
    ));
    let work = take_rules(&mut runtime).pop().unwrap();
    let _active = quick_defuse::ActiveRuntime::install(runtime);
    rules::execute(work);
    quick_defuse::in_runtime(|runtime| {
        assert!(runtime.controller.capabilities().target_movement_hold);
        assert_eq!(runtime.controller.phase(), funrounds_core::Phase::Running);
        assert!(runtime.effects_ready && runtime.effects.contains_key(&5));
        assert_eq!(runtime.faults.operation_warning_count(), 1);
        assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 85, "the unaffected player's heal still executes");
    });
}

#[test]
fn rule_dispatch_still_routes_native_render_mechanism_fault_to_recovery() {
    unsafe extern "C" fn bad_render_mode(entity: usize, class: &Str, field: &Str, index: i32) -> i64 {
        if class.as_str() == "CBaseModelEntity" && field.as_str() == "m_nRenderMode" {
            i64::MAX
        } else {
            unsafe { takeover_get_schema(entity, class, field, index) }
        }
    }
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,"modes":[{"id":"composed","enabled":true,"name":"C","description":"C",
            "base":{"rules":[{"when":{"trigger":"on_fire"},"do":[{"action":"visual_invisibility","duration_seconds":1}]}]}}]}"#,
    );
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_IsFakeClient = formal53_fake_client; s2sdk::__s2sdk_GetEntSchema2 = bad_render_mode;
        }
    };
    assert!(runtime.controller.capabilities().translucent);
    let actor = LivePlayer::resolve(2).unwrap();
    assert!(runtime.queue_rule_event(actor, None, v2::RuleEvent::Fire, Default::default()));
    let work = take_rules(&mut runtime).pop().unwrap();
    let _active = quick_defuse::ActiveRuntime::install(runtime);
    rules::execute(work);
    quick_defuse::in_runtime(|runtime| {
        assert!(!runtime.controller.capabilities().translucent);
        assert_eq!(runtime.controller.phase(), funrounds_core::Phase::Idle);
        assert!(!runtime.effects_ready);
    });
}

#[test]
fn overlay_rejects_refused_armor_and_does_not_undo_later_combat_damage() {
    use std::sync::atomic::{AtomicI32, AtomicU8};
    static ARMOR: AtomicI32 = AtomicI32::new(60);
    static FAULT: AtomicU8 = AtomicU8::new(0);
    unsafe extern "C" fn armor(_: i32) -> i32 {
        ARMOR.load(Relaxed)
    }
    unsafe extern "C" fn put_armor(_: i32, value: i32) {
        if !matches!((FAULT.load(Relaxed), value), (1, 125) | (2, 60)) {
            ARMOR.store(value, Relaxed);
        }
    }
    unsafe extern "C" fn schema(entity: usize, class: &Str, field: &Str, index: i32) -> i64 {
        if FAULT.load(Relaxed) == 2 && field.as_str() == "m_iDesiredFOV" {
            i64::MAX
        } else {
            unsafe { takeover_get_schema(entity, class, field, index) }
        }
    }
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{
        "schema_version":2,
        "presets":{"armor":{"modifiers":{"armor":125}},"armor_view":{"modifiers":{"armor":125},"visual":{"fov":110}}},
        "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"modifiers":{"armor":100}}}]
    }"#,
    );
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientArmor = armor; s2sdk::__s2sdk_SetClientArmor = put_armor;
            s2sdk::__s2sdk_GetEntSchema2 = schema;
        }
    };
    let task = runtime.combat_task(LivePlayer::resolve(2).unwrap()).unwrap();
    ARMOR.store(60, Relaxed);
    FAULT.store(1, Relaxed);
    assert!(runtime.apply_rule_preset(task, "armor", 60.0, 10.0).is_err());
    assert_eq!(ARMOR.load(Relaxed), 60);
    assert_eq!(runtime.life_state(2).unwrap().modifiers.armor, 100);

    FAULT.store(2, Relaxed);
    assert!(runtime.apply_rule_preset(task, "armor_view", 60.0, 11.0).is_err());
    assert_eq!(ARMOR.load(Relaxed), 125);
    assert!(runtime.effects[&2].overlay_recovery_pending());
    ARMOR.store(35, Relaxed); // Damage landed while the native restore was unsettled.
    FAULT.store(0, Relaxed);
    runtime.retry_player_overlay(task).unwrap();
    assert_eq!(ARMOR.load(Relaxed), 35);
    assert!(!runtime.effects[&2].overlay_recovery_pending());
}

static OVERLAY_GEAR: std::sync::Mutex<Vec<(i32, i32)>> = std::sync::Mutex::new(Vec::new());

#[test]
fn body_scale_replacing_rooted_mine_captures_the_pre_mine_baseline() {
    exercise_mine_scale_handoff(ScaleHandoff::GrantAfterMine);
}

#[test]
fn timed_body_scale_rule_waits_for_the_retiring_mines_baseline() {
    exercise_mine_scale_handoff(ScaleHandoff::RuleAfterMine);
}

#[test]
fn potato_mine_waits_for_a_timed_scale_lease_at_inspect_and_presentation() {
    exercise_mine_scale_handoff(ScaleHandoff::MineAfterRule);
}

enum ScaleHandoff {
    RefuseMineScale,
    GrantAfterMine,
    RuleAfterMine,
    MineAfterRule,
}

#[test]
fn refused_mine_scale_releases_only_that_pawns_movement() {
    exercise_mine_scale_handoff(ScaleHandoff::RefuseMineScale);
}

fn exercise_mine_scale_handoff(handoff: ScaleHandoff) {
    use std::sync::atomic::AtomicBool;
    static ROOTED: AtomicBool = AtomicBool::new(false);
    static REFUSE_UNSCALE: AtomicBool = AtomicBool::new(false);
    static REFUSE_MINE_SCALE: AtomicBool = AtomicBool::new(false);
    static INSPECT: AtomicBool = AtomicBool::new(false);
    unsafe extern "C" fn inspect(_: i32) -> i32 {
        i32::from(INSPECT.load(Relaxed))
    }
    unsafe extern "C" fn classname(handle: i32) -> Str {
        if handle == 123 {
            Str::from_str("weapon_knife")
        } else {
            unsafe { takeover_class(handle) }
        }
    }
    unsafe extern "C" fn movement(_: i32) -> s2sdk::MoveType {
        if ROOTED.load(Relaxed) {
            s2sdk::MoveType::None
        } else {
            s2sdk::MoveType::Walk
        }
    }
    unsafe extern "C" fn move_type(_: i32, value: s2sdk::MoveType) {
        ROOTED.store(value == s2sdk::MoveType::None, Relaxed);
    }
    unsafe extern "C" fn velocity(_: i32) -> Vec3 {
        Vec3::default()
    }
    unsafe extern "C" fn set_velocity(_: i32, _: &Vec3) {}
    unsafe extern "C" fn scale(pawn: i32, value: f32) {
        if (value != 1.25 || !REFUSE_UNSCALE.load(Relaxed)) && (value != crate::runtime::potato_mine::SCALE || !REFUSE_MINE_SCALE.load(Relaxed)) {
            unsafe { drop_test_set_scale(pawn, value) };
        }
    }
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,"presets":{
              "disable_mine":{"mechanisms":{"potato_mine":null}},
              "tall":{"mechanisms":{"potato_mine":null},"modifiers":{"body_scale":2.0}},
              "tall_rule":{"mechanisms":{"potato_mine":null},"rules":[{"when":{"trigger":"on_fire"},"do":{"pick_branch":[
                {"id":"scale","weight":1,"do":[{"action":"body_scale","scale":[2,2],"duration_seconds":1}]},
                {"id":"heal","weight":1,"do":[{"action":"heal","fixed":5,"cap":"base_health"}]}
              ]}}]}},
            "modes":[{"id":"composed","name":"C","description":"C","enabled":true,
              "base":{"mechanisms":{"potato_mine":{"arm_seconds":1,"radius":180,"damage":180}}}}]}"#,
    );
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetEntityMoveType = movement; s2sdk::__s2sdk_SetEntityMoveType = move_type;
            s2sdk::__s2sdk_GetEntityAbsVelocity = velocity; s2sdk::__s2sdk_SetEntityAbsVelocity = set_velocity;
            s2sdk::__s2sdk_GetEntityModelScale = drop_test_scale; s2sdk::__s2sdk_SetEntityModelScale = scale;
            s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
            s2sdk::__s2sdk_GetEntityClassname = classname;
            imomoe_native_base::__imomoe_native_base_GetLookAtWeaponButtonState = inspect;
        }
    };
    ROOTED.store(false, Relaxed);
    REFUSE_UNSCALE.store(false, Relaxed);
    DROP_SCALE.store(1.25f32.to_bits(), Relaxed);
    let player = LivePlayer::resolve(2).unwrap();
    let task = runtime.combat_task(player).unwrap();
    if matches!(handoff, ScaleHandoff::RefuseMineScale) {
        let effect = runtime.effects.get_mut(&2).unwrap();
        REFUSE_MINE_SCALE.store(true, Relaxed);
        let result = effect.root_mine_fixture_with_scale(9.0);
        REFUSE_MINE_SCALE.store(false, Relaxed);
        assert_eq!(result.unwrap_err().scope, crate::fault::Scope::Operation("potato_mine.scale"));
        assert!(!ROOTED.load(Relaxed));
        assert!(!effect.mine_rooted() && effect.recipe_resource_free(leases::Resource::Movement));
        assert_eq!(s2sdk::GetEntityModelScale(200), 1.25);
        return;
    }
    if matches!(handoff, ScaleHandoff::MineAfterRule) {
        let sample = |runtime: &mut Runtime, tick, pressed| {
            INSPECT.store(pressed, Relaxed);
            runtime.update_potato_mines(tick, 9.0)
        };
        sample(&mut runtime, 100, false);
        let [pending] = sample(&mut runtime, 101, true).try_into().ok().unwrap();
        assert!(matches!(pending, EngineAction::Presentation(..)));
        let rule = funrounds_core::BodyScale {
            scale: [2.0, 2.0],
            duration_seconds: 1.0,
        };
        assert!(runtime.public_properties.scale_body(task, rule, 2.0, 9.0));
        assert!(
            runtime.take_equipment_effect(&pending).unwrap().is_none(),
            "a scale acquired after inspect wins presentation"
        );
        assert!(runtime.effects[&2].potato_mine.is_none());
        sample(&mut runtime, 102, false);
        assert!(
            sample(&mut runtime, 103, true).is_empty(),
            "inspect must also respect the existing scale lease"
        );
        assert_eq!(s2sdk::GetEntityModelScale(200), 2.0);

        runtime.public_properties.expire_body_scales(10.0, &runtime.players, task.round, true);
        assert_eq!(s2sdk::GetEntityModelScale(200), 1.25);
        sample(&mut runtime, 104, false);
        let [ready] = sample(&mut runtime, 105, true).try_into().ok().unwrap();
        let mut prepared = runtime
            .take_equipment_effect(&ready)
            .unwrap()
            .expect("settled scale allows mine presentation");
        prepared.effect.root_mine_fixture_with_scale(10.0).unwrap();
        runtime.finish_equipment_effect(prepared.map_epoch, &ready, prepared.effect, Ok(Ok(())));
        assert_eq!(s2sdk::GetEntityModelScale(200), 0.23);

        runtime.apply_rule_preset(task, "disable_mine", 5.0, 11.0).unwrap();
        runtime.effects.get_mut(&2).unwrap().update_presentation(|| true).unwrap();
        assert_eq!(s2sdk::GetEntityModelScale(200), 1.25);
        return;
    }
    let queue_fire = |runtime: &mut Runtime, now: f32| {
        TAKEOVER_GAME_TIME.store(now.to_bits(), Relaxed);
        assert!(runtime.queue_rule_event(player, None, v2::RuleEvent::Fire, Default::default()));
        let [work] = take_rules(runtime).try_into().ok().unwrap();
        work
    };
    let queued_before_retirement = if matches!(handoff, ScaleHandoff::RuleAfterMine) {
        TAKEOVER_HEALTH.store(100, Relaxed);
        runtime.apply_rule_preset(task, "tall_rule", 1.0, 8.0).unwrap();
        let work = queue_fire(&mut runtime, 8.5);
        assert!(matches!(work.actions.as_slice(), [v2::RuleAction::BodyScale(_)]));
        runtime.expire_rule_buffs(9.0);
        Some(work)
    } else {
        None
    };
    runtime.effects.get_mut(&2).unwrap().root_mine_fixture_with_scale(9.0).unwrap();
    assert_eq!(s2sdk::GetEntityModelScale(200), 0.23);

    REFUSE_UNSCALE.store(true, Relaxed);
    if let Some(stale) = queued_before_retirement {
        runtime.apply_rule_preset(task, "tall_rule", 10.0, 10.0).unwrap();
        assert!(runtime.effects.get_mut(&2).unwrap().update_presentation(|| true).is_err());
        let _active = quick_defuse::ActiveRuntime::install(runtime);
        rules::execute(stale);
        assert_eq!(s2sdk::GetEntityModelScale(200), 0.23, "dispatch must recheck the scale lease");
        let initially_feasible = quick_defuse::in_runtime(|runtime| {
            assert!(runtime.public_properties.model_scale_snapshot(200).is_none());
            TAKEOVER_HEALTH.store(80, Relaxed);
            queue_fire(runtime, 10.1)
        });
        assert!(matches!(initially_feasible.actions.as_slice(), [v2::RuleAction::Heal { .. }]));
        rules::execute(initially_feasible);
        assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 85);

        REFUSE_UNSCALE.store(false, Relaxed);
        let scaled = quick_defuse::in_runtime(|runtime| {
            runtime.effects.get_mut(&2).unwrap().update_presentation(|| true).unwrap();
            TAKEOVER_HEALTH.store(100, Relaxed);
            queue_fire(runtime, 11.0)
        });
        assert!(matches!(scaled.actions.as_slice(), [v2::RuleAction::BodyScale(_)]));
        rules::execute(scaled);
        quick_defuse::in_runtime(|runtime| {
            assert_eq!(runtime.public_properties.model_scale_snapshot(200), Some((1.25, 2.0)));
            runtime.public_properties.expire_body_scales(12.0, &runtime.players, task.round, true);
        });
        assert_eq!(s2sdk::GetEntityModelScale(200), 1.25);
        TAKEOVER_GAME_TIME.store(0.0f32.to_bits(), Relaxed);
        return;
    }
    assert!(runtime.apply_rule_preset(task, "tall", 1.0, 10.0).is_err());
    assert!(
        runtime.public_properties.model_scale_snapshot(200).is_none(),
        "cannot capture the mine scale"
    );
    REFUSE_UNSCALE.store(false, Relaxed);
    runtime.apply_rule_preset(task, "tall", 1.0, 10.0).unwrap();
    assert_eq!(runtime.public_properties.model_scale_snapshot(200), Some((1.25, 2.0)));
    assert_eq!(s2sdk::GetEntityModelScale(200), 2.0);

    runtime.effects.get_mut(&2).unwrap().update_presentation(|| true).unwrap();
    assert!(!ROOTED.load(Relaxed));
    runtime.expire_rule_buffs(11.0);
    assert_eq!(s2sdk::GetEntityModelScale(200), 1.25);
}

#[test]
fn stale_bot_overlay_and_periodic_movement_wait_for_reverse_ownership() {
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize};
    static ARMOR: AtomicI32 = AtomicI32::new(60);
    static WRITES: AtomicUsize = AtomicUsize::new(0);
    static HEALTH_WRITES: AtomicUsize = AtomicUsize::new(0);
    static SPEED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1.0f32.to_bits());
    static GRAVITY: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1.0f32.to_bits());
    static MOVEMENT_WRITES: std::sync::Mutex<Vec<(&str, i32, f32)>> = std::sync::Mutex::new(Vec::new());
    static REFUSE_ROLLBACK: AtomicBool = AtomicBool::new(false);
    static ADOPTER_BOUND: AtomicBool = AtomicBool::new(false);
    unsafe extern "C" fn pawn(slot: i32) -> usize {
        if slot == 7 && ADOPTER_BOUND.load(Relaxed) {
            200
        } else {
            unsafe { exact_takeover_pawn(slot) }
        }
    }
    unsafe extern "C" fn armor(_: i32) -> i32 {
        ARMOR.load(Relaxed)
    }
    unsafe extern "C" fn speed(_: i32) -> f32 {
        f32::from_bits(SPEED.load(Relaxed))
    }
    unsafe extern "C" fn gravity(_: i32) -> f32 {
        f32::from_bits(GRAVITY.load(Relaxed))
    }
    unsafe extern "C" fn set_speed(slot: i32, value: f32) {
        MOVEMENT_WRITES.lock().unwrap().push(("speed", slot, value));
        SPEED.store(value.to_bits(), Relaxed);
    }
    unsafe extern "C" fn set_gravity(slot: i32, value: f32) {
        MOVEMENT_WRITES.lock().unwrap().push(("gravity", slot, value));
        GRAVITY.store(value.to_bits(), Relaxed);
    }
    unsafe extern "C" fn set_health(slot: i32, health: i32) {
        assert_eq!(slot, 2);
        HEALTH_WRITES.fetch_add(1, Relaxed);
        TAKEOVER_HEALTH.store(health, Relaxed);
    }
    unsafe extern "C" fn set_armor(_: i32, value: i32) {
        WRITES.fetch_add(1, Relaxed);
        if value != 110 || !REFUSE_ROLLBACK.load(Relaxed) {
            ARMOR.store(value, Relaxed);
        }
    }
    unsafe extern "C" fn scale(pawn: i32, value: f32) {
        WRITES.fetch_add(1, Relaxed);
        if value != 1.0 || f32::from_bits(DROP_SCALE.load(Relaxed)) != 3.0 || !REFUSE_ROLLBACK.load(Relaxed) {
            unsafe { drop_test_set_scale(pawn, value) };
        }
    }
    unsafe extern "C" fn schema(entity: usize, class: &Str, field: &Str, index: i32) -> i64 {
        if field.as_str() == "m_iDesiredFOV" && REFUSE_ROLLBACK.load(Relaxed) {
            i64::MAX
        } else {
            unsafe { takeover_get_schema(entity, class, field, index) }
        }
    }

    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for has_rollback in [false, true] {
        let (mut runtime, _base) = composed_runtime(
            r#"{"schema_version":2,"presets":{
                    "first":{"modifiers":{"armor":110,"body_scale":2},
                        "mechanisms":{"health_decay":{"interval":0.5,"percent":10,"floor_percent":50}}},
                    "second":{"modifiers":{"armor":125,"body_scale":{"mul":1.5}},"visual":{"fov":110}}},
                "modes":[{"id":"composed","name":"C","description":"C","enabled":true,
                    "world":{"periodic_speed":{"interval_seconds":0.5,"draw":1.5},
                             "periodic_gravity":{"interval_seconds":0.5,"draw":0.5}},
                    "base":{"modifiers":{"armor":60}}}]}"#,
        );
        let _sdk = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_GetClientArmor = armor; s2sdk::__s2sdk_SetClientArmor = set_armor;
                s2sdk::__s2sdk_SetClientHealth = set_health;
                s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
                s2sdk::__s2sdk_GetClientPawn = pawn;
                s2sdk::__s2sdk_GetClientSpeed = speed; s2sdk::__s2sdk_SetClientSpeed = set_speed;
                s2sdk::__s2sdk_GetClientGravity = gravity; s2sdk::__s2sdk_SetClientGravity = set_gravity;
                s2sdk::__s2sdk_GetEntityModelScale = drop_test_scale; s2sdk::__s2sdk_SetEntityModelScale = scale;
                s2sdk::__s2sdk_GetEntSchema2 = schema;
            }
        };
        ARMOR.store(60, Relaxed);
        DROP_SCALE.store(1.0f32.to_bits(), Relaxed);
        REFUSE_ROLLBACK.store(false, Relaxed);
        ADOPTER_BOUND.store(false, Relaxed);
        SPEED.store(1.0f32.to_bits(), Relaxed);
        GRAVITY.store(1.0f32.to_bits(), Relaxed);
        let bot = LivePlayer::resolve(2).unwrap();
        let task = runtime.combat_task(bot).unwrap();
        runtime.apply_rule_preset(task, "first", 1.0, 10.0).unwrap();
        let frame = |runtime: &mut Runtime, now: f32| {
            TAKEOVER_GAME_TIME.store(now.to_bits(), Relaxed);
            TAKEOVER_TICK.fetch_add(1, Relaxed);
            runtime.update();
        };
        HEALTH_WRITES.store(0, Relaxed);
        frame(&mut runtime, 10.5);
        assert_eq!(HEALTH_WRITES.load(Relaxed), 1, "decay runs for a verified owner");
        let health = TAKEOVER_HEALTH.load(Relaxed);
        if has_rollback {
            REFUSE_ROLLBACK.store(true, Relaxed);
            assert!(runtime.apply_rule_preset(task, "second", 1.0, 10.5).is_err());
            assert!(runtime.effects[&2].overlay_recovery_pending());
            assert!(runtime.public_properties.model_scale_restore_pending(200));
            assert_eq!((s2sdk::GetClientArmor(2), s2sdk::GetEntityModelScale(200)), (125, 3.0));
        }

        runtime.start_periodic_movement(); // First sample is due at 11.0, during the gap.
        MOVEMENT_WRITES.lock().unwrap().clear();
        runtime.queue_bot_takeover(7);
        TAKEOVER_PAWN_CONTROLLER.store(107, Relaxed);
        assert_eq!(runtime.players.identity(2), Some(task.player));
        assert!(runtime.combat_task(LivePlayer::resolve(2).unwrap()).is_none());
        assert!(runtime.owned_live_task_player(task).is_none());
        assert!(!runtime.action_valid(&EngineAction::Presentation(task, bot)));
        REFUSE_ROLLBACK.store(false, Relaxed);
        WRITES.store(0, Relaxed);
        runtime.retry_player_overlay(task).unwrap();
        runtime.public_properties.update(true, &runtime.players, task.round, &mut runtime.rng);
        frame(&mut runtime, 11.0);
        frame(&mut runtime, 11.1);
        assert!(runtime.pending_takeovers.iter().any(|takeover| takeover.slot == 7));
        assert!(
            MOVEMENT_WRITES.lock().unwrap().is_empty(),
            "the stale donor must not receive the new sample"
        );
        assert_eq!(
            runtime.periodic_movement.as_ref().unwrap().1.current(),
            Some(funrounds_core::MovementScale {
                speed: Some(1.5),
                gravity: Some(0.5)
            })
        );
        assert_eq!(HEALTH_WRITES.load(Relaxed), 1, "no periodic writes through the stale donor slot");
        assert_eq!(TAKEOVER_HEALTH.load(Relaxed), health);
        assert!(
            runtime.apply_rule_preset(task, "first", 1.0, 11.0).is_err(),
            "stale overlay apply is rejected too"
        );
        assert_eq!(
            WRITES.load(Relaxed),
            0,
            "neither expiry nor either retry may write via the stale BOT slot"
        );
        assert_eq!(runtime.life_state(2).unwrap().modifiers.body_scale, Some(2.0));
        assert_eq!(runtime.effects[&2].overlay_recovery_pending(), has_rollback);

        ADOPTER_BOUND.store(true, Relaxed);
        frame(&mut runtime, 11.2);
        assert_eq!((s2sdk::GetClientArmor(7), s2sdk::GetEntityModelScale(200)), (60, 1.0));
        assert!(!runtime.effects[&7].overlay_recovery_pending());
        assert!(runtime.public_properties.model_scale_snapshot(200).is_none());
        assert_eq!(*MOVEMENT_WRITES.lock().unwrap(), [("gravity", 7, 0.5), ("speed", 7, 1.5)]);
    }
    TAKEOVER_GAME_TIME.store(0.0f32.to_bits(), Relaxed);
}

static FRAME_SPEED_WRITES: std::sync::Mutex<Vec<(i32, f32)>> = std::sync::Mutex::new(Vec::new());

fn mock_frame_speed() -> impl Drop {
    unsafe extern "C" fn speed(slot: i32) -> f32 {
        FRAME_SPEED_WRITES
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|(owner, _)| *owner == slot)
            .map_or(1.0, |(_, speed)| *speed)
    }
    unsafe extern "C" fn write(slot: i32, speed: f32) {
        FRAME_SPEED_WRITES.lock().unwrap().push((slot, speed));
    }
    FRAME_SPEED_WRITES.lock().unwrap().clear();
    unsafe {
        mock_imports! { s2sdk::__s2sdk_GetClientSpeed = speed; s2sdk::__s2sdk_SetClientSpeed = write; }
    }
}

#[test]
fn frame_composes_speed_curve_ramp_periodic_and_round_adjustment_once() {
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,"modes":[{"id":"composed","name":"C","description":"C","enabled":true,
          "world":{"periodic_speed":{"interval_seconds":1,"draw":1.5}},
          "base":{"modifiers":{"speed":1.25},"mechanisms":{
            "health_curve":{"damage":false,"speed":true,"bands":[{"below_percent":100,"damage":1,"speed":1.2}]},
            "low_hp_ramp":{"max_speed":2,"max_damage":1}
          }}}]}"#,
    );
    let _speed = mock_frame_speed();
    TAKEOVER_HEALTH.store(50, Relaxed);
    TAKEOVER_GAME_TIME.store(10.0f32.to_bits(), Relaxed);
    runtime
        .effects
        .get_mut(&2)
        .unwrap()
        .set_movement_mutators(
            funrounds_core::MovementScale {
                speed: Some(1.25),
                gravity: None,
            },
            false,
        )
        .unwrap();
    let before_frame = FRAME_SPEED_WRITES.lock().unwrap().len();
    runtime.start_periodic_movement();
    TAKEOVER_GAME_TIME.store(11.0f32.to_bits(), Relaxed);
    runtime.update();
    let writes = FRAME_SPEED_WRITES.lock().unwrap();
    let [(slot, speed)] = &writes[before_frame..] else {
        panic!("expected one composed write, got {writes:?}")
    };
    assert_eq!(*slot, 2);
    assert!((speed - (1.25 * 1.2 * 1.5 * 1.5 + 0.25)).abs() < 1e-5);
    TAKEOVER_GAME_TIME.store(0.0f32.to_bits(), Relaxed);
}

#[test]
fn speed_overflow_is_a_player_operation_and_does_not_block_a_peer() {
    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == 5 { s2sdk::CSTeam::CT } else { s2sdk::CSTeam::T }
    }
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,"modes":[{"id":"composed","name":"C","description":"C","enabled":true,
          "world":{"periodic_speed":{"interval_seconds":1,"draw":2}},
          "base":{"modifiers":{"speed":2}},
          "teams":{"t":{"mechanisms":{"health_curve":{"damage":false,"speed":true,
            "bands":[{"below_percent":100,"damage":1,"speed":1e38}]}}}}
        }]}"#,
    );
    let _team = unsafe {
        mock_imports! { s2sdk::__s2sdk_GetClientTeam = team; }
    };
    let _speed = mock_frame_speed();
    add_composed_second(&mut runtime);
    TAKEOVER_HEALTH.store(50, Relaxed);
    TAKEOVER_GAME_TIME.store(10.0f32.to_bits(), Relaxed);
    runtime.start_periodic_movement();
    let round = runtime.controller.generation();
    for now in [11.0f32, 11.1] {
        TAKEOVER_GAME_TIME.store(now.to_bits(), Relaxed);
        runtime.update();
    }
    assert_eq!(*FRAME_SPEED_WRITES.lock().unwrap(), [(5, 4.0)]);
    assert_eq!(runtime.controller.generation(), round);
    assert_eq!(runtime.controller.phase(), funrounds_core::Phase::Running);
    assert_eq!(runtime.controller.current_mode().unwrap().id, "composed");
    assert_eq!(runtime.faults.operation_warning_count(), 1);
    let [warning] = runtime.faults.finish_operation_round().collect::<Vec<_>>().try_into().ok().unwrap();
    assert_eq!(warning.fault.scope, crate::fault::Scope::Operation("movement.speed"));
    assert_eq!(warning.fault.slot, Some(2));
    assert_eq!(warning.occurrences, 2);
    TAKEOVER_GAME_TIME.store(0.0f32.to_bits(), Relaxed);
}

#[test]
fn boss_healing_and_opening_buff_skip_a_stale_bot_slot() {
    use funrounds_core::{BossBattleRound, PostBossOutcome};
    use rand::SeedableRng;
    static WRITES: std::sync::Mutex<Vec<(&str, i32, i32)>> = std::sync::Mutex::new(Vec::new());
    unsafe extern "C" fn heal(slot: i32, value: i32) {
        WRITES.lock().unwrap().push(("health", slot, value));
    }
    unsafe extern "C" fn armor(slot: i32, value: i32) {
        WRITES.lock().unwrap().push(("armor", slot, value));
    }
    unsafe extern "C" fn name(_: i32) -> Str {
        Str::from_str("boss")
    }
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for battle in [false, true] {
        let world = if battle {
            r#"{"boss_battle":{"boss_health_multiplier":2,"boss_armor_multiplier":2}}"#
        } else {
            r#"{"boss_evolution":{"heal_interval_seconds":1}}"#
        };
        let source =
            r#"{"schema_version":2,"modes":[{"id":"composed","name":"C","description":"C","enabled":true,"world":WORLD}]}"#.replace("WORLD", world);
        let (mut runtime, _base) = composed_runtime(&source);
        add_composed_second(&mut runtime);
        let _sdk = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_SetClientHealth = heal; s2sdk::__s2sdk_SetClientArmor = armor;
                s2sdk::__s2sdk_GetClientName = name;
            }
        };
        let now = s2sdk::GetGameTime();
        if battle {
            let roles = (0..8)
                .find_map(|seed| {
                    let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
                    let roles = BossBattleRound::select_roles(1, PostBossOutcome::Ffa, &[200, 500], &mut rng).unwrap();
                    roles.is_boss(200).then_some(roles)
                })
                .expect("fixture selects pawn 200 as boss");
            runtime.seed_boss_fight_fixture(roles);
        } else {
            runtime.start_boss_evolution();
        }
        let update = |runtime: &mut Runtime, at| {
            if battle {
                runtime.update_boss_battle(at)
            } else {
                runtime.update_boss_evolution(at)
            }
            .unwrap();
        };
        WRITES.lock().unwrap().clear();
        TAKEOVER_PAWN_CONTROLLER.store(107, Relaxed);
        assert_eq!(LivePlayer::resolve(2).unwrap().pawn_handle, 200);
        update(&mut runtime, now + 1.0);
        assert!(WRITES.lock().unwrap().iter().all(|(_, slot, _)| *slot != 2));
        if !battle {
            assert!(WRITES.lock().unwrap().iter().any(|(prop, slot, _)| *prop == "health" && *slot == 5));
        }
        TAKEOVER_PAWN_CONTROLLER.store(102, Relaxed);
        update(&mut runtime, now + 2.0);
        let writes = WRITES.lock().unwrap();
        assert!(writes.iter().any(|(prop, slot, _)| *prop == "health" && *slot == 2));
        if battle {
            assert!(writes.contains(&("armor", 2, 100)));
        }
    }
}

#[test]
fn boss_battle_retries_the_original_skill_without_repeating_the_vital_buff() {
    use funrounds_core::{BossBattleRound, PostBossOutcome};
    use rand::{Rng, SeedableRng};
    static VITALS: std::sync::Mutex<Vec<(&str, i32)>> = std::sync::Mutex::new(Vec::new());
    static CHAT: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    unsafe extern "C" fn health(slot: i32, value: i32) {
        assert_eq!(slot, 2);
        VITALS.lock().unwrap().push(("health", value));
        unsafe { takeover_set_health(slot, value) };
    }
    unsafe extern "C" fn armor(slot: i32, value: i32) {
        assert_eq!(slot, 2);
        VITALS.lock().unwrap().push(("armor", value));
    }
    unsafe extern "C" fn chat(slot: i32, text: &Str) {
        assert_eq!(slot, 2);
        CHAT.lock().unwrap().push(text.to_string());
    }

    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,
          "presets":{"amber":{"modifiers":{"damage_taken_multiplier":0.5}},"jade":{"modifiers":{"damage_taken_multiplier":0.75}}},
          "modes":[{"id":"composed","name":"C","description":"C","enabled":true,
            "world":{"boss_battle":{"boss_health_multiplier":2,"boss_armor_multiplier":2,"boss_pool":["amber","jade"]}}}]}"#,
    );
    add_composed_second(&mut runtime);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_SetClientHealth = health;
            s2sdk::__s2sdk_SetClientArmor = armor;
            s2sdk::__s2sdk_PrintToChat = chat;
        }
    };
    VITALS.lock().unwrap().clear();
    CHAT.lock().unwrap().clear();
    let roles = (0..8)
        .find_map(|seed| {
            let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
            let roles = BossBattleRound::select_roles(1, PostBossOutcome::Ffa, &[200, 500], &mut rng).unwrap();
            roles.is_boss(200).then_some(roles)
        })
        .unwrap();
    runtime.seed_boss_fight_fixture(roles);
    let task = runtime.combat_task(LivePlayer::resolve(2).unwrap()).unwrap();
    let config = runtime.controller.config().unwrap();
    let settings = runtime.controller.current_mode().unwrap().world.boss_battle.as_ref().unwrap();
    let pool = v2::expand_pool(&settings.boss_pool, &config.presets, &[], &[]);
    runtime.rng = rand::rngs::StdRng::seed_from_u64(18);
    let mut expected_rng = rand::rngs::StdRng::seed_from_u64(18);
    let expected = v2::draw_weighted_without_replacement(&pool, 1, &mut expected_rng)[0].sample_fixed(&mut expected_rng);
    let damage_taken = if expected.id == "amber" { 0.5 } else { 0.75 };
    runtime.rules.takeover_revocations.insert(2, (task, Vec::new()));
    for now in [10.0, 11.0, 12.0] {
        runtime.update_boss_battle(now).unwrap();
        assert_eq!(runtime.life_state(2).unwrap().modifiers.damage_taken_multiplier, 1.0);
        assert!(CHAT.lock().unwrap().is_empty());
    }
    assert_eq!(*VITALS.lock().unwrap(), [("health", 180), ("armor", 100)]);
    assert_eq!(runtime.rng.next_u64(), expected_rng.next_u64(), "only the initial draw consumed RNG");

    runtime.retry_takeover_overlays(12.5);
    assert!(!runtime.rules.has_takeover_revocation(task));
    runtime.update_boss_battle(13.0).unwrap();
    runtime.update_boss_battle(14.0).unwrap();
    assert_eq!(*VITALS.lock().unwrap(), [("health", 180), ("armor", 100)]);
    assert_eq!(runtime.life_state(2).unwrap().modifiers.damage_taken_multiplier, damage_taken);
    let messages = CHAT.lock().unwrap();
    assert_eq!(messages.len(), 1);
    assert!(messages[0].contains(&expected.id));
}

#[test]
fn boss_battle_keeps_granting_to_other_bosses_when_one_scale_write_is_refused() {
    use funrounds_core::{BossBattleRound, PostBossOutcome};
    use rand::SeedableRng;
    use std::sync::atomic::AtomicI32;
    static BLOCKED_PAWN: AtomicI32 = AtomicI32::new(-1);
    static SCALES: std::sync::Mutex<[f32; 2]> = std::sync::Mutex::new([1.0; 2]);
    unsafe extern "C" fn get_scale(pawn: i32) -> f32 {
        SCALES.lock().unwrap()[usize::from(pawn == 500)]
    }
    unsafe extern "C" fn set_scale(pawn: i32, value: f32) {
        if pawn != BLOCKED_PAWN.load(Relaxed) {
            SCALES.lock().unwrap()[usize::from(pawn == 500)] = value;
        }
    }
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,"presets":{"giant":{"modifiers":{"body_scale":1.5,"damage_taken_multiplier":0.75}}},
          "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"world":{"boss_battle":{"boss_pool":["giant"]}}}]}"#,
    );
    add_composed_second(&mut runtime);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetEntityModelScale = get_scale;
            s2sdk::__s2sdk_SetEntityModelScale = set_scale;
        }
    };
    let mut rng = rand::rngs::StdRng::seed_from_u64(21);
    let roles = (0..12)
        .find_map(|_| {
            let roles = BossBattleRound::select_roles(2, PostBossOutcome::Ffa, &[200, 500, 700], &mut rng).unwrap();
            (roles.is_boss(200) && roles.is_boss(500)).then_some(roles)
        })
        .unwrap();
    runtime.seed_boss_fight_fixture(roles);
    *SCALES.lock().unwrap() = [1.0; 2];
    let first = runtime.effects.values().next().unwrap().identity;
    let peer = if first.slot == 2 { 5 } else { 2 };
    BLOCKED_PAWN.store(first.pawn_handle as i32, Relaxed);
    runtime.update_boss_battle(10.0).unwrap();
    let damage_taken = |runtime: &Runtime, slot| runtime.life_state(slot).unwrap().modifiers.damage_taken_multiplier;
    assert_eq!(runtime.faults.operation_warning_count(), 1);
    assert_eq!(damage_taken(&runtime, first.slot), 1.0);
    assert_eq!(
        damage_taken(&runtime, peer),
        0.75,
        "the next boss still receives its grant in the same update"
    );
    BLOCKED_PAWN.store(-1, Relaxed);
    runtime.update_boss_battle(11.0).unwrap();
    assert_eq!(damage_taken(&runtime, first.slot), 0.75);
}

#[test]
fn equipment_boss_skills_announce_only_after_confirmed_delivery() {
    use funrounds_core::{BossBattleRound, PostBossOutcome};
    use rand::SeedableRng;
    static SKILL_MESSAGES: std::sync::Mutex<Vec<i32>> = std::sync::Mutex::new(Vec::new());
    unsafe extern "C" fn chat(slot: i32, message: &Str) {
        if message.as_str().contains("knife-award") {
            SKILL_MESSAGES.lock().unwrap().push(slot);
        }
    }
    unsafe extern "C" fn name(_: i32) -> Str {
        Str::from_str("test boss")
    }
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for world in [
        r#""boss_battle":{"boss_pool":["knife-award"]}"#,
        r#""boss_evolution":{"heal_interval_seconds":1,"boss_pool":["knife-award"]}"#,
    ] {
        for (attached, rebound_before_commit) in [(true, false), (false, false), (true, true)] {
            let source = r#"{"schema_version":2,"presets":{"knife-award":{"loadout":{"knives":1}}},
              "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"loadout":{"clear":false}},"world":{WORLD}}]}"#
                .replace("WORLD", world);
            let (mut runtime, _base) = composed_runtime(&source);
            add_composed_second(&mut runtime);
            let _gear = mock_overlay_equipment(200);
            let _sdk = unsafe {
                mock_imports! { s2sdk::__s2sdk_PrintToChat = chat; s2sdk::__s2sdk_GetClientName = name; }
            };
            SKILL_MESSAGES.lock().unwrap().clear();
            let now = s2sdk::GetGameTime();
            if world.contains("boss_battle") {
                let mut rng = rand::rngs::StdRng::seed_from_u64(21);
                let roles = (0..8)
                    .find_map(|_| {
                        let roles = BossBattleRound::select_roles(1, PostBossOutcome::Ffa, &[200, 500], &mut rng).unwrap();
                        roles.is_boss(200).then_some(roles)
                    })
                    .unwrap();
                runtime.seed_boss_fight_fixture(roles);
                runtime.update_boss_battle(now + 1.0).unwrap();
            } else {
                runtime.start_boss_evolution();
                runtime.update_boss_evolution(now + 1.0).unwrap();
            }
            assert!(SKILL_MESSAGES.lock().unwrap().is_empty(), "queueing equipment is not delivery");
            DEFER_OVERLAY_ATTACH.store(true, Relaxed);
            assert!(run_overlay_equipment(&mut runtime));
            assert_eq!(runtime.effects[&2].pending_loadout_confirmation().unwrap().handle, 800);
            assert!(SKILL_MESSAGES.lock().unwrap().is_empty(), "a pending native attach is not delivery");

            OVERLAY_GEAR.lock().unwrap().iter_mut().find(|record| record.0 == 800).unwrap().1 = if attached { 200 } else { 500 };
            let tick = s2sdk::GetGameTickCount() + 1;
            TAKEOVER_TICK.store(tick, Relaxed);
            let confirmation = runtime.pending_loadout_settlement_actions(tick).pop().unwrap();
            let mut effect = runtime.take_settle_loadout_effect(&confirmation).unwrap();
            let result = effect.settle_pending_loadout(800, || runtime.action_valid(&confirmation));
            assert_eq!(result.is_ok(), attached);
            if rebound_before_commit {
                TAKEOVER_PAWN_CONTROLLER.store(107, Relaxed);
            }
            runtime.finish_equipment_effect(runtime.world_item_epoch(), &confirmation, effect, Ok(result));
            if world.contains("boss_battle") {
                runtime.update_boss_battle(now + 1.1).unwrap();
            } else {
                runtime.update_boss_evolution(now + 1.1).unwrap();
            }
            let messages = SKILL_MESSAGES.lock().unwrap();
            assert_eq!(messages.as_slice(), if attached && !rebound_before_commit { &[2][..] } else { &[][..] });
        }
    }
    TAKEOVER_PAWN_CONTROLLER.store(102, Relaxed);
}

static REFUSE_OVERLAY_REMOVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

static DEFER_OVERLAY_ATTACH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

unsafe extern "C" fn overlay_inventory(slot: i32) -> plugify::Arr<i32> {
    let pawn = unsafe { exact_takeover_pawn(slot) } as i32;
    plugify::Arr::from(
        OVERLAY_GEAR
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, owner)| *owner == pawn)
            .map(|(handle, _)| *handle)
            .collect::<Vec<_>>(),
    )
}
unsafe extern "C" fn overlay_valid(handle: i32) -> bool {
    OVERLAY_GEAR.lock().unwrap().iter().any(|(owned, _)| *owned == handle) || unsafe { takeover_valid(handle) }
}
unsafe extern "C" fn overlay_owner(handle: i32) -> i32 {
    OVERLAY_GEAR
        .lock()
        .unwrap()
        .iter()
        .find(|(owned, _)| *owned == handle)
        .map_or(-1, |(_, owner)| *owner)
}
unsafe extern "C" fn overlay_class(handle: i32) -> Str {
    if (700..800).contains(&handle) {
        Str::from_str("weapon_ak47")
    } else if (800..900).contains(&handle) {
        Str::from_str("weapon_knife_t")
    } else {
        unsafe { takeover_class(handle) }
    }
}
unsafe extern "C" fn overlay_definition(handle: i32) -> u16 {
    match handle {
        700..800 => 7,
        800..900 => 59,
        _ => 64,
    }
}
unsafe extern "C" fn overlay_give(slot: i32, name: &Str) -> i32 {
    let base = match name.as_str() {
        "weapon_ak47" => 700,
        "weapon_knife_t" => 800,
        _ => return -1,
    };
    let pawn = unsafe { exact_takeover_pawn(slot) } as i32;
    let mut gear = OVERLAY_GEAR.lock().unwrap();
    let handle = gear
        .iter()
        .map(|&(handle, _)| handle)
        .filter(|handle| (base..base + 100).contains(handle))
        .max()
        .map_or(base, |last| last + 1);
    gear.push((handle, if DEFER_OVERLAY_ATTACH.load(Relaxed) { -1 } else { pawn }));
    handle
}
unsafe extern "C" fn overlay_remove(slot: i32, handle: i32) {
    if !REFUSE_OVERLAY_REMOVE.load(Relaxed) {
        let pawn = unsafe { exact_takeover_pawn(slot) } as i32;
        OVERLAY_GEAR.lock().unwrap().retain(|&record| record != (handle, pawn));
    }
}
unsafe extern "C" fn overlay_remove_entity(handle: i32) {
    if !REFUSE_OVERLAY_REMOVE.load(Relaxed) {
        OVERLAY_GEAR.lock().unwrap().retain(|&(weapon, _)| weapon != handle);
    }
}
fn mock_overlay_equipment(base_pawn: i32) -> impl Drop {
    *OVERLAY_GEAR.lock().unwrap() = vec![(123, base_pawn)];
    REFUSE_OVERLAY_REMOVE.store(false, Relaxed);
    DEFER_OVERLAY_ATTACH.store(false, Relaxed);
    unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientPawn = exact_takeover_pawn; s2sdk::__s2sdk_GetClientWeapons = overlay_inventory;
            s2sdk::__s2sdk_IsValidEntHandle = overlay_valid; s2sdk::__s2sdk_GetEntityClassname = overlay_class;
            s2sdk::__s2sdk_GetEntityOwner = overlay_owner; s2sdk::__s2sdk_GiveNamedItem = overlay_give;
            s2sdk::__s2sdk_RemoveWeapon = overlay_remove; s2sdk::__s2sdk_RemoveEntity = overlay_remove_entity;
            effects::__s2sdk_GetWeaponItemDefinition = overlay_definition;
        }
    }
}

fn take_overlay_equipment(runtime: &mut Runtime) -> EngineAction {
    let index = runtime
        .engine_actions
        .iter()
        .position(|action| matches!(action, EngineAction::OverlayLoadout(..)))
        .expect("expected deferred native equipment action");
    runtime.engine_actions.remove(index)
}

fn finish_overlay_equipment(runtime: &mut Runtime, action: &EngineAction, prepared: crate::runtime::PreparedEquipmentEffect) -> bool {
    let EngineAction::OverlayLoadout(_, _, request) = action else {
        unreachable!()
    };
    let mut effect = prepared.effect;
    let result = effect.apply_overlay_loadout(request, || runtime.action_valid(action));
    let accepted = result.is_ok();
    runtime.finish_equipment_effect(prepared.map_epoch, action, effect, Ok(result));
    accepted
}

fn run_overlay_equipment(runtime: &mut Runtime) -> bool {
    let action = take_overlay_equipment(runtime);
    let prepared = runtime
        .take_equipment_effect(&action)
        .unwrap()
        .expect("overlay request retains its effect");
    finish_overlay_equipment(runtime, &action, prepared)
}

#[test]
fn boss_election_on_the_deadline_precedes_failed_or_successful_handoff_cleanup() {
    use std::sync::atomic::{AtomicBool, AtomicI32};
    static LEADER: AtomicI32 = AtomicI32::new(2);
    static HEALS: std::sync::Mutex<Vec<(i32, i32)>> = std::sync::Mutex::new(Vec::new());
    static CHAT: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    static REFUSE_SCALE: AtomicBool = AtomicBool::new(false);
    unsafe extern "C" fn health(slot: i32) -> i32 {
        if slot == LEADER.load(Relaxed) { 250 } else { 80 }
    }
    unsafe extern "C" fn heal(slot: i32, hp: i32) {
        HEALS.lock().unwrap().push((slot, hp));
    }
    unsafe extern "C" fn chat(_: i32, message: &Str) {
        CHAT.lock().unwrap().push(message.to_string());
    }
    unsafe extern "C" fn name(slot: i32) -> Str {
        Str::from_str(match slot {
            2 => "old-incumbent",
            5 => "stale-nominee",
            _ => "current-winner",
        })
    }
    unsafe extern "C" fn valid(handle: i32) -> bool {
        handle == 700 || unsafe { takeover_valid(handle) }
    }
    unsafe extern "C" fn scale(handle: i32, value: f32) {
        if handle != 200 || value != 1.0 || !REFUSE_SCALE.load(Relaxed) {
            unsafe { drop_test_set_scale(handle, value) };
        }
    }
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for refuse_on_deadline in [true, false] {
        let (mut runtime, _base) = composed_runtime(
            r#"{"schema_version":2,
              "presets":{"leader":{"modifiers":{"body_scale":1.5,"damage_taken_multiplier":0.75}}},
              "modes":[{"id":"composed","name":"C","description":"C","enabled":true,
                "world":{"boss_evolution":{"heal_interval_seconds":1,"incumbent_heal":17,"challenger_heal":9,"boss_pool":["leader"],
                  "threshold_hp":200,"random_damage":{"tiers":[{"weight":1,"kind":"multiplier","min":2,"max":2}]}}}}]}"#,
        );
        let _sdk = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_GetClientHealth = health; s2sdk::__s2sdk_SetClientHealth = heal;
                s2sdk::__s2sdk_GetClientName = name; s2sdk::__s2sdk_PrintToChat = chat;
                s2sdk::__s2sdk_GetClientPawn = third_player_pawn; s2sdk::__s2sdk_IsValidEntHandle = valid;
                s2sdk::__s2sdk_GetEntSchemaEnt2 = third_player_reverse_controller;
                s2sdk::__s2sdk_SetEntityModelScale = scale; s2sdk::__s2sdk_GetEntityModelScale = drop_test_scale;
            }
        };
        add_composed_second(&mut runtime);
        runtime.players.connect(7);
        runtime.players.spawn(7, 1, 700).unwrap();
        runtime.controllers.insert(7, 107);
        capture_test_life(&mut runtime, 7);
        LEADER.store(2, Relaxed);
        REFUSE_SCALE.store(false, Relaxed);
        DROP_SCALE.store(1.0f32.to_bits(), Relaxed);
        let now = s2sdk::GetGameTime();
        let damage_taken = |runtime: &Runtime, slot| runtime.life_state(slot).unwrap().modifiers.damage_taken_multiplier;
        runtime.start_boss_evolution();
        runtime.update_boss_evolution(now + 1.0).unwrap();
        assert_eq!(damage_taken(&runtime, 2), 0.75);
        assert!(runtime.boss_random_damage(), "the installed incumbent is above threshold");

        LEADER.store(5, Relaxed);
        REFUSE_SCALE.store(true, Relaxed);
        assert!(runtime.update_boss_evolution(now + 2.0).is_err());
        assert_eq!(damage_taken(&runtime, 2), 0.75, "the previous incumbent is still installed");
        assert_eq!(damage_taken(&runtime, 5), 1.0);
        assert!(
            !runtime.boss_random_damage(),
            "the incumbent's post-heal 97 HP disables the gate despite the nominee's 259 HP"
        );
        HEALS.lock().unwrap().clear();
        CHAT.lock().unwrap().clear();
        LEADER.store(7, Relaxed);
        REFUSE_SCALE.store(refuse_on_deadline, Relaxed);
        assert_eq!(runtime.update_boss_evolution(now + 3.0).is_err(), refuse_on_deadline);
        assert_eq!(*HEALS.lock().unwrap(), [(2, 97), (5, 89), (7, 259)]);
        if refuse_on_deadline {
            assert_eq!(damage_taken(&runtime, 7), 1.0, "the fresh nominee still waits on cleanup");
            assert!(!runtime.boss_random_damage(), "a new nominee still does not own the gate");
            REFUSE_SCALE.store(false, Relaxed);
            runtime.update_boss_evolution(now + 3.1).unwrap();
            assert_eq!(HEALS.lock().unwrap().len(), 3, "settling before the next deadline does not heal again");
        }
        assert_eq!(damage_taken(&runtime, 5), 1.0);
        assert_eq!(damage_taken(&runtime, 7), 0.75);
        assert!(runtime.boss_random_damage(), "settlement activates the winner's threshold gate");
        let messages = CHAT.lock().unwrap();
        assert!(messages.iter().any(|message| message.contains("current-winner")));
        assert!(messages.iter().all(|message| !message.contains("stale-nominee")));
    }
}

#[test]
fn boss_evolution_waits_for_explicit_leader_grants_before_promoting_the_nominee() {
    use std::sync::atomic::{AtomicBool, AtomicI32};
    static LEADER: AtomicI32 = AtomicI32::new(2);
    static REFUSE_SCALE: AtomicBool = AtomicBool::new(false);
    static REFUSE_REGRANT: AtomicBool = AtomicBool::new(false);
    static REGRANT_SCALES: std::sync::Mutex<Vec<f32>> = std::sync::Mutex::new(Vec::new());
    static CHAT: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    unsafe extern "C" fn health(slot: i32) -> i32 {
        if slot == LEADER.load(Relaxed) { 250 } else { 80 }
    }
    unsafe extern "C" fn name(slot: i32) -> Str {
        Str::from_str(if slot == 2 { "previous-leader" } else { "next-leader" })
    }
    unsafe extern "C" fn chat(_: i32, message: &Str) {
        CHAT.lock().unwrap().push(message.to_string());
    }
    unsafe extern "C" fn scale(handle: i32, amount: f32) {
        if handle == 500 && amount > 1.0 {
            REGRANT_SCALES.lock().unwrap().push(amount);
            if REFUSE_REGRANT.load(Relaxed) {
                return;
            }
        }
        if handle != 200 || amount != 1.0 || !REFUSE_SCALE.load(Relaxed) {
            unsafe { drop_test_set_scale(handle, amount) };
        }
    }

    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,
          "presets":{"leader":{"name":"leader-skill","modifiers":{"body_scale":1.5,"damage_taken_multiplier":0.75}},
                     "other":{"name":"other-leader-skill","modifiers":{"body_scale":1.75,"damage_taken_multiplier":0.75}},
                     "aura":{"name":"teammate-aura","modifiers":{"fall_damage_scale":0.5}}},
          "modes":[{"id":"composed","name":"C","description":"C","enabled":true,
            "grants":[{"id":"leader","layer":"boss","select":{"kind":"periodic_leader"},"lifecycle":"incumbent_handoff",
              "payload":{"self_pool":["leader","other"],"team_aura_pool":["aura"],"aura_include_self":false}}],
            "world":{"boss_evolution":{"heal_interval_seconds":1,"incumbent_heal":17,"challenger_heal":9,
              "threshold_hp":200,"random_damage":{"tiers":[{"weight":1,"kind":"multiplier","min":2,"max":2}]}}}}]}"#,
    );
    add_composed_second(&mut runtime);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientHealth = health;
            s2sdk::__s2sdk_GetClientName = name; s2sdk::__s2sdk_PrintToChat = chat;
            s2sdk::__s2sdk_SetEntityModelScale = scale; s2sdk::__s2sdk_GetEntityModelScale = drop_test_scale;
        }
    };
    LEADER.store(2, Relaxed);
    REFUSE_SCALE.store(false, Relaxed);
    REFUSE_REGRANT.store(false, Relaxed);
    DROP_SCALE.store(1.0f32.to_bits(), Relaxed);
    CHAT.lock().unwrap().clear();

    let damage = |runtime: &Runtime, slot| runtime.life_state(slot).unwrap().modifiers.damage_taken_multiplier;
    let now = s2sdk::GetGameTime();
    runtime.start_boss_evolution();
    runtime.update_boss_evolution(now + 1.0).unwrap();
    assert_eq!(damage(&runtime, 2), 0.75);
    assert!(runtime.boss_random_damage());

    LEADER.store(5, Relaxed);
    REFUSE_SCALE.store(true, Relaxed);
    runtime.update_boss_evolution(now + 2.0).unwrap();
    assert_eq!(damage(&runtime, 2), 0.75);
    assert_eq!(damage(&runtime, 5), 1.0);
    assert!(
        !runtime.boss_random_damage(),
        "the 97 HP incumbent retains the gate, not the 259 HP nominee"
    );
    assert!(CHAT.lock().unwrap().iter().all(|message| !message.contains("next-leader")));

    REFUSE_SCALE.store(false, Relaxed);
    runtime.update_boss_evolution(now + 2.1).unwrap();
    assert_eq!(damage(&runtime, 2), 1.0);
    assert_eq!(damage(&runtime, 5), 0.75);
    assert!(runtime.boss_random_damage(), "the gate follows the promoted nominee");
    assert!(CHAT.lock().unwrap().iter().any(|message| message.contains("next-leader")));

    // Exercise the already-cleared channel that an incumbent must regain after re-election.
    assert!(runtime.retire_periodic_leader_grants(now + 2.2));
    REGRANT_SCALES.lock().unwrap().clear();
    CHAT.lock().unwrap().clear();
    REFUSE_REGRANT.store(true, Relaxed);
    runtime.update_boss_evolution(now + 3.0).unwrap();
    let drawn_scale = REGRANT_SCALES.lock().unwrap()[0];
    assert_eq!(damage(&runtime, 5), 1.0, "a refused overlay is not installed");
    assert_eq!(runtime.life_state(2).unwrap().modifiers.fall_damage_scale, Some(0.5));
    let announcements = |name: &str| CHAT.lock().unwrap().iter().filter(|line| line.contains(name)).count();
    assert_eq!(announcements("leader-skill"), 0);
    assert_eq!(announcements("teammate-aura"), 1);
    let pending = runtime.personal_grants.pending_leader_overlay("leader").unwrap();
    runtime.update_boss_evolution(now + 4.0).unwrap();
    assert_eq!(
        runtime.personal_grants.pending_leader_overlay("leader"),
        Some(pending),
        "another election does not redraw"
    );
    assert_eq!(announcements("teammate-aura"), 1);
    REFUSE_REGRANT.store(false, Relaxed);
    runtime.update_personal_round(now + 4.1);
    assert_eq!(damage(&runtime, 5), 0.75);
    assert!(runtime.birth_layers[&5].1.pack(pending).is_some());
    assert_eq!(runtime.personal_grants.pending_leader_overlay("leader"), None);
    assert_eq!(*REGRANT_SCALES.lock().unwrap(), [drawn_scale; 3]);
    assert_eq!(announcements("leader-skill"), 1);
    assert_eq!(announcements("teammate-aura"), 1, "the delivered teammate is never replayed");
}

#[test]
fn built_in_boss_handoff_keeps_the_drawn_successor_until_old_equipment_is_gone() {
    use std::sync::atomic::{AtomicBool, AtomicI32};
    static LEADER: AtomicI32 = AtomicI32::new(2);
    static HEALS: std::sync::Mutex<Vec<(i32, i32)>> = std::sync::Mutex::new(Vec::new());
    static REFUSE_SCALE: AtomicBool = AtomicBool::new(false);
    unsafe extern "C" fn health(slot: i32) -> i32 {
        if slot == LEADER.load(Relaxed) { 250 } else { 80 }
    }
    unsafe extern "C" fn heal(slot: i32, hp: i32) {
        HEALS.lock().unwrap().push((slot, hp));
    }
    unsafe extern "C" fn name(_: i32) -> Str {
        Str::from_str("test player")
    }
    unsafe extern "C" fn scale(handle: i32, amount: f32) {
        if amount != 1.0 || !REFUSE_SCALE.load(Relaxed) {
            unsafe { drop_test_set_scale(handle, amount) };
        }
    }

    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{
        "schema_version":2,
        "presets":{"leader":{"modifiers":{"body_scale":1.5,"damage_taken_multiplier":0.75},"loadout":{"weapons":["ak47"]}},
                   "explicit":{"modifiers":{"fall_damage_scale":0.5}}},
        "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"loadout":{"clear":false}},
            "grants":[{"id":"explicit","layer":"boss","select":{"kind":"periodic_leader"},"lifecycle":"incumbent_handoff",
              "payload":{"self_pool":["explicit"]}}],
            "world":{"boss_evolution":{"heal_interval_seconds":1,"incumbent_heal":17,"challenger_heal":9,"boss_pool":["leader"]}}}]
    }"#,
    );
    add_composed_second(&mut runtime);
    let _gear = mock_overlay_equipment(200);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientHealth = health; s2sdk::__s2sdk_SetClientHealth = heal; s2sdk::__s2sdk_GetClientName = name;
            s2sdk::__s2sdk_SetEntityModelScale = scale; s2sdk::__s2sdk_GetEntityModelScale = drop_test_scale;
        }
    };
    LEADER.store(2, Relaxed);
    HEALS.lock().unwrap().clear();
    REFUSE_SCALE.store(false, Relaxed);
    DROP_SCALE.store(1.0f32.to_bits(), Relaxed);
    let now = s2sdk::GetGameTime();
    let damage = |runtime: &Runtime, slot| runtime.life_state(slot).unwrap().modifiers.damage_taken_multiplier;
    runtime.start_boss_evolution();
    runtime.update_boss_evolution(now + 1.0).unwrap();
    assert!(run_overlay_equipment(&mut runtime));
    assert_eq!(*OVERLAY_GEAR.lock().unwrap(), [(123, 200), (700, 200)]);

    LEADER.store(5, Relaxed);
    REFUSE_SCALE.store(true, Relaxed);
    assert!(
        runtime.update_boss_evolution(now + 2.0).is_err(),
        "the first old-incumbent revocation fails before equipment"
    );
    assert_eq!(damage(&runtime, 2), 0.75);
    HEALS.lock().unwrap().clear();
    LEADER.store(2, Relaxed);
    REFUSE_SCALE.store(false, Relaxed);
    runtime.update_boss_evolution(now + 2.1).unwrap();
    assert_eq!(damage(&runtime, 5), 1.0, "queued revocation cannot advance the successor");

    let action = take_overlay_equipment(&mut runtime);
    let prepared = runtime.take_equipment_effect(&action).unwrap().unwrap();
    runtime.update_boss_evolution(now + 2.2).unwrap();
    assert_eq!(
        damage(&runtime, 5),
        1.0,
        "in-flight removal is not settlement even while its effect is checked out"
    );
    REFUSE_OVERLAY_REMOVE.store(true, Relaxed);
    assert!(!finish_overlay_equipment(&mut runtime, &action, prepared));
    runtime.update_boss_evolution(now + 2.3).unwrap();
    assert_eq!(damage(&runtime, 5), 1.0, "refused weapon removal stays pending");
    assert!(HEALS.lock().unwrap().is_empty(), "cleanup retries before the deadline do not heal");

    LEADER.store(5, Relaxed);
    for at in [3.0, 4.0] {
        runtime.update_boss_evolution(now + at).unwrap();
        assert_eq!(damage(&runtime, 5), 1.0, "the elected successor still waits for old gear");
    }
    assert_eq!(*HEALS.lock().unwrap(), [(2, 97), (5, 259), (2, 97), (5, 259)]);
    REFUSE_OVERLAY_REMOVE.store(false, Relaxed);
    assert!(run_overlay_equipment(&mut runtime));
    assert_eq!(
        *OVERLAY_GEAR.lock().unwrap(),
        [(123, 200)],
        "revocation strips only the owned grant weapon over clear:false"
    );

    runtime.update_boss_evolution(now + 4.4).unwrap();
    assert_eq!(HEALS.lock().unwrap().len(), 4, "cleanup settlement is not a pulse");
    assert_eq!(damage(&runtime, 2), 1.0);
    assert_eq!(
        damage(&runtime, 5),
        0.75,
        "keep the successor chosen at the original election even after HP changes"
    );
    assert!(run_overlay_equipment(&mut runtime));
    assert_eq!(*OVERLAY_GEAR.lock().unwrap(), [(123, 200), (700, 500)]);
    runtime.update_boss_evolution(now + 5.0).unwrap();
    assert_eq!(
        &HEALS.lock().unwrap()[4..],
        [(2, 89), (5, 267)],
        "settlement did not shift the next deadline"
    );

    LEADER.store(2, Relaxed);
    runtime.update_boss_evolution(now + 6.0).unwrap();
    assert_eq!(damage(&runtime, 5), 1.0, "the incumbent overlay is stripped before its weapon settles");
    let explicit = |runtime: &Runtime| runtime.life_state(5).unwrap().modifiers.fall_damage_scale;
    assert_eq!(
        explicit(&runtime),
        None,
        "the explicit channel retires while the built-in weapon is still settling"
    );
    LEADER.store(5, Relaxed);
    runtime.update_boss_evolution(now + 7.0).unwrap();
    assert_eq!(damage(&runtime, 2), 1.0, "re-election cancels the obsolete handoff");
    assert!(run_overlay_equipment(&mut runtime));
    runtime.update_personal_round(now + 7.1);
    runtime.update_boss_evolution(now + 7.1).unwrap();
    assert_eq!(damage(&runtime, 5), 0.75, "the re-elected incumbent gets its original pack back");
    assert_eq!(
        explicit(&runtime),
        Some(0.5),
        "re-election also restores the already retired explicit channel"
    );
    assert!(run_overlay_equipment(&mut runtime));
    assert_eq!(*OVERLAY_GEAR.lock().unwrap(), [(123, 200), (700, 500)]);
}

#[test]
fn pick_branch_skips_a_preset_while_its_recipient_waits_for_takeover_revocation() {
    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == 2 { s2sdk::CSTeam::CT } else { s2sdk::CSTeam::T }
    }
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,"presets":{"rifle":{"loadout":{"weapons":["ak47"]}},"guard":{"modifiers":{"damage_taken_multiplier":0.5}}},
            "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"loadout":{"clear":false},"rules":[{
              "when":{"trigger":"on_hit","source":"enemy_damage"},"uses_per_life":2,"do":{"pick_branch":[
                 {"id":"preset","weight":1000000,"do":[{"action":"apply_preset","target":"enemy","preset":"guard","duration_seconds":5}]},
                 {"id":"heal","weight":1,"do":[{"action":"heal","fixed":5,"cap":"base_health"}]}
              ]}
            }]}}]}"#,
    );
    add_composed_second(&mut runtime);
    let _gear = mock_overlay_equipment(500);
    let _sdk = unsafe {
        mock_imports! { s2sdk::__s2sdk_IsFakeClient = formal53_fake_client; s2sdk::__s2sdk_GetClientTeam = team; }
    };
    let actor = LivePlayer::resolve(2).unwrap();
    let target = LivePlayer::resolve(5).unwrap();
    let task = runtime.combat_task(target).unwrap();
    let now = s2sdk::GetGameTime();
    let rifle = runtime.controller.config().unwrap().presets["rifle"].pack.clone();
    runtime.set_player_pack(task, v2::OverlayPriority::Role, 1, Some(rifle), now).unwrap();
    assert!(run_overlay_equipment(&mut runtime));
    runtime.revoke_takeover_overlays(task, now, false).unwrap();
    assert!(runtime.rules.has_takeover_revocation(task));

    let event = v2::RuleEvent::Hit {
        direct_firearm: true,
        lethal: false,
        health_loss: true,
    };
    TAKEOVER_HEALTH.store(80, Relaxed);
    assert!(runtime.queue_rule_event(actor, Some(target), event, Default::default()));
    let work = take_rules(&mut runtime).pop().unwrap();
    assert!(matches!(work.actions.as_slice(), [v2::RuleAction::Heal { .. }]));
    let _active = quick_defuse::ActiveRuntime::install(runtime);
    rules::execute(work);
    assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 85);

    TAKEOVER_HEALTH.store(100, Relaxed);
    let work = quick_defuse::in_runtime(|runtime| {
        assert!(
            !runtime.queue_rule_event(actor, Some(target), event, Default::default()),
            "neither branch is feasible now"
        );
        assert!(take_rules(runtime).is_empty());
        assert!(run_overlay_equipment(runtime));
        runtime.retry_takeover_overlays(now + 0.1);
        assert!(!runtime.rules.has_takeover_revocation(task));
        assert!(
            runtime.queue_rule_event(actor, Some(target), event, Default::default()),
            "the blocked branch did not spend the last use"
        );
        take_rules(runtime).pop().unwrap()
    });
    assert!(matches!(work.actions.as_slice(), [v2::RuleAction::ApplyPreset { .. }]));
    rules::execute(work);
    quick_defuse::in_runtime(|runtime| {
        assert_eq!(runtime.life_state(5).unwrap().modifiers.damage_taken_multiplier, 0.5);
        assert!(
            !runtime.queue_rule_event(actor, Some(target), event, Default::default()),
            "the two successful choices spent the quota"
        );
    });
}

#[test]
fn deferred_knife_grant_rollback_spares_the_other_pawns_pickup() {
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,"presets":{"knife":{"loadout":{"knives":1}}},
            "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"loadout":{"clear":false}}}]}"#,
    );
    add_composed_second(&mut runtime);
    let _gear = mock_overlay_equipment(200);
    let player = LivePlayer::resolve(2).unwrap();
    let recipient = LivePlayer::resolve(5).unwrap();
    let task = runtime.combat_task(player).unwrap();
    let pack = runtime.controller.config().unwrap().presets["knife"].pack.clone();
    let now = s2sdk::GetGameTime();
    runtime.set_player_pack(task, v2::OverlayPriority::Role, 2, Some(pack), now).unwrap();
    DEFER_OVERLAY_ATTACH.store(true, Relaxed);
    assert!(run_overlay_equipment(&mut runtime));
    assert_eq!(runtime.effects[&2].pending_loadout_confirmation().unwrap().handle, 800);

    OVERLAY_GEAR.lock().unwrap().iter_mut().find(|record| record.0 == 800).unwrap().1 = recipient.pawn_handle;
    let tick = s2sdk::GetGameTickCount() + 1;
    TAKEOVER_TICK.store(tick, Relaxed);
    let confirmation = runtime.pending_loadout_settlement_actions(tick).pop().unwrap();
    let mut effect = runtime.take_settle_loadout_effect(&confirmation).unwrap();
    let result = effect.settle_pending_loadout(800, || runtime.action_valid(&confirmation));
    assert!(result.is_err(), "the original recipient never received the grant");
    runtime.finish_equipment_effect(runtime.world_item_epoch(), &confirmation, effect, Ok(result));

    let [remove] = runtime.take_equipment_cleanup().try_into().expect("rollback registered the grant handle");
    assert!(matches!(
        remove,
        crate::effects::equipment::Action::Remove {
            handle: 800,
            owner: crate::effects::equipment::RemovalOwner::PawnItem(200),
            ..
        }
    ));
    let result = crate::effects::equipment::execute(remove, || runtime.action_valid(&EngineAction::Equipment(remove)));
    runtime.finish_equipment_action(remove, result);
    assert!(runtime.take_equipment_cleanup().is_empty(), "the rollback yields the claimed item");
    assert!(!runtime.equipment_lifecycle.pawn_item_retirement_pending(200));
    assert_eq!(*OVERLAY_GEAR.lock().unwrap(), [(123, 200), (800, 500)]);
    assert!(runtime.effects[&2].pending_loadout_confirmation().is_none());
}

#[test]
fn takeover_retains_the_donor_batch_until_native_weapon_revocation_settles() {
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{
        "schema_version":2,
        "presets":{"rifle":{"loadout":{"weapons":["ak47"]}}},
        "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"loadout":{"clear":false}}}]
    }"#,
    );
    add_composed_second(&mut runtime);
    let _gear = mock_overlay_equipment(500);
    let donor = runtime.combat_task(LivePlayer::resolve(5).unwrap()).unwrap();
    let pack = runtime.controller.config().unwrap().presets["rifle"].pack.clone();
    let now = s2sdk::GetGameTime();
    runtime
        .set_player_pack(donor, v2::OverlayPriority::SkillPick, 1, Some(pack), now)
        .unwrap();
    DEFER_OVERLAY_ATTACH.store(true, Relaxed);
    assert!(run_overlay_equipment(&mut runtime));
    assert!(
        runtime.equipment_lifecycle.overlay_request(donor).is_some(),
        "a granted handle is not yet a settled weapon"
    );
    assert_eq!(runtime.effects[&5].pending_loadout_confirmation().unwrap().handle, 700);
    DEFER_OVERLAY_ATTACH.store(false, Relaxed);
    OVERLAY_GEAR.lock().unwrap().last_mut().unwrap().1 = 500;
    let settle_tick = s2sdk::GetGameTickCount() + 1;
    TAKEOVER_TICK.store(settle_tick, Relaxed);
    let confirmation = runtime.pending_loadout_settlement_actions(settle_tick).pop().unwrap();
    let mut effect = runtime.take_settle_loadout_effect(&confirmation).unwrap();
    let result = effect.settle_pending_loadout(700, || runtime.action_valid(&confirmation));
    assert!(result.is_ok(), "{result:?}");
    runtime.finish_equipment_effect(runtime.world_item_epoch(), &confirmation, effect, Ok(result));
    assert!(runtime.equipment_lifecycle.overlay_request(donor).is_none());

    assert_eq!(*OVERLAY_GEAR.lock().unwrap(), [(123, 500), (700, 500)]);
    runtime.queue_bot_takeover(2);
    TAKEOVER_SECOND_PAWN.store(0, Relaxed);
    TAKEOVER_PAWN.store(500, Relaxed);
    runtime.apply_pending_takeovers(s2sdk::GetGameTickCount() + 1);
    let adopted = runtime.combat_task(LivePlayer::resolve(2).unwrap()).unwrap();
    assert!(runtime.rules.has_takeover_revocation(adopted));
    assert!(runtime.equipment_lifecycle.overlay_request(adopted).is_some());
    REFUSE_OVERLAY_REMOVE.store(true, Relaxed);
    assert!(!run_overlay_equipment(&mut runtime));
    runtime.retry_takeover_overlays(now + 1.0);
    assert!(runtime.rules.has_takeover_revocation(adopted));
    assert_eq!(*OVERLAY_GEAR.lock().unwrap(), [(123, 500), (700, 500)]);
    REFUSE_OVERLAY_REMOVE.store(false, Relaxed);
    assert!(run_overlay_equipment(&mut runtime));
    runtime.retry_takeover_overlays(now + 2.0);
    assert!(!runtime.rules.has_takeover_revocation(adopted));
    assert_eq!(*OVERLAY_GEAR.lock().unwrap(), [(123, 500)]);
}

#[test]
fn boss_takeover_before_election_rebinds_the_incumbent_until_its_weapon_is_removed() {
    use std::sync::atomic::AtomicI32;
    static LEADER: AtomicI32 = AtomicI32::new(5);
    unsafe extern "C" fn health(slot: i32) -> i32 {
        if slot == LEADER.load(Relaxed) { 250 } else { 80 }
    }
    unsafe extern "C" fn heal(_: i32, _: i32) {}
    unsafe extern "C" fn name(_: i32) -> Str {
        Str::from_str("test incumbent")
    }

    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let source = r#"{
        "schema_version":2,
        "presets":{"leader":{"modifiers":{"damage_taken_multiplier":0.75},"loadout":{"weapons":["ak47"]}}},
        "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"loadout":{"clear":false}},
            "world":{"boss_evolution":{"heal_interval_seconds":1,"boss_pool":["leader"]}}}]
    }"#;
    let (mut runtime, _base) = composed_runtime(source);
    add_composed_second(&mut runtime);
    let _gear = mock_overlay_equipment(500);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientHealth = health; s2sdk::__s2sdk_SetClientHealth = heal; s2sdk::__s2sdk_GetClientName = name;
        }
    };
    LEADER.store(5, Relaxed);
    let now = s2sdk::GetGameTime();
    runtime.start_boss_evolution();
    runtime.update_boss_evolution(now + 1.0).unwrap();
    assert!(run_overlay_equipment(&mut runtime));
    assert_eq!(*OVERLAY_GEAR.lock().unwrap(), [(123, 500), (700, 500)]);

    runtime.queue_bot_takeover(2);
    TAKEOVER_SECOND_PAWN.store(0, Relaxed);
    TAKEOVER_PAWN.store(500, Relaxed);
    let tick = s2sdk::GetGameTickCount() + 1;
    runtime.apply_pending_takeovers(tick);
    let adopted = runtime.combat_task(LivePlayer::resolve(2).unwrap()).unwrap();
    assert!(runtime.rules.has_takeover_revocation(adopted));

    // The donor's connection respawns on a different pawn and enters the next election.
    TAKEOVER_SECOND_PAWN.store(200, Relaxed);
    runtime.players.spawn(5, u64::try_from(tick + 1).unwrap(), 200).unwrap();
    capture_test_life(&mut runtime, 5);
    let damage = |runtime: &Runtime, slot| runtime.life_state(slot).unwrap().modifiers.damage_taken_multiplier;
    runtime.update_boss_evolution(now + 2.0).unwrap();
    assert_eq!(
        damage(&runtime, 5),
        1.0,
        "election must withdraw from the adopted pawn, not the retired donor task"
    );
    REFUSE_OVERLAY_REMOVE.store(true, Relaxed);
    assert!(!run_overlay_equipment(&mut runtime));
    runtime.retry_takeover_overlays(now + 2.1);
    runtime.update_boss_evolution(now + 2.1).unwrap();
    assert_eq!(damage(&runtime, 5), 1.0);
    assert_eq!(*OVERLAY_GEAR.lock().unwrap(), [(123, 500), (700, 500)]);

    REFUSE_OVERLAY_REMOVE.store(false, Relaxed);
    assert!(run_overlay_equipment(&mut runtime));
    runtime.retry_takeover_overlays(now + 2.2);
    runtime.update_boss_evolution(now + 2.2).unwrap();
    assert_eq!(damage(&runtime, 2), 1.0);
    assert_eq!(damage(&runtime, 5), 0.75);
    assert_eq!(*OVERLAY_GEAR.lock().unwrap(), [(123, 500)]);
}

#[test]
fn takeover_boss_keeps_incumbent_healing_and_gear_handoff_when_the_new_fov_is_unavailable() {
    use std::sync::atomic::{AtomicBool, AtomicI32};
    static ADOPTED_HEAL: AtomicI32 = AtomicI32::new(0);
    static FAIL_ADOPTER_VIEW: AtomicBool = AtomicBool::new(false);
    unsafe extern "C" fn health(slot: i32) -> i32 {
        if slot == 5 { 250 } else { 80 }
    }
    unsafe extern "C" fn heal(slot: i32, value: i32) {
        if slot == 2 {
            ADOPTED_HEAL.store(value, Relaxed);
        }
    }
    unsafe extern "C" fn name(_: i32) -> Str {
        Str::from_str("test incumbent")
    }
    unsafe extern "C" fn view(entity: usize, class: &Str, field: &Str, index: i32) -> i64 {
        if entity == 102 && field.as_str() == "m_iDesiredFOV" && FAIL_ADOPTER_VIEW.swap(false, Relaxed) {
            i64::MAX
        } else {
            unsafe { takeover_get_schema(entity, class, field, index) }
        }
    }

    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for refuse_view in [false, true] {
        let (mut runtime, _base) = composed_runtime(
            r#"{
            "schema_version":2,
            "presets":{"leader":{"modifiers":{"damage_taken_multiplier":0.75},"loadout":{"weapons":["ak47"]},"visual":{"fov":115}}},"modes":[
                {"id":"composed","name":"C","description":"C","enabled":true,"base":{"loadout":{"clear":false}},
                    "world":{"boss_evolution":{"heal_interval_seconds":1,"boss_pool":["leader"]}}}]
        }"#,
        );
        add_composed_second(&mut runtime);
        let _gear = mock_overlay_equipment(500);
        let _sdk = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_GetClientHealth = health; s2sdk::__s2sdk_SetClientHealth = heal; s2sdk::__s2sdk_GetClientName = name;
                s2sdk::__s2sdk_GetEntSchema2 = view;
            }
        };
        let now = s2sdk::GetGameTime();
        runtime.start_boss_evolution();
        runtime.update_boss_evolution(now + 1.0).unwrap();
        assert!(run_overlay_equipment(&mut runtime));
        assert_eq!(*OVERLAY_GEAR.lock().unwrap(), [(123, 500), (700, 500)]);
        FAIL_ADOPTER_VIEW.store(refuse_view, Relaxed);
        runtime.queue_bot_takeover(2);
        TAKEOVER_SECOND_PAWN.store(0, Relaxed);
        TAKEOVER_PAWN.store(500, Relaxed);
        let tick = s2sdk::GetGameTickCount() + 1;
        runtime.apply_pending_takeovers(tick);
        let adopted = runtime.combat_task(LivePlayer::resolve(2).unwrap()).unwrap();
        assert!(runtime.effects.contains_key(&2), "a local FOV error must not retire the effect");
        assert!(!FAIL_ADOPTER_VIEW.load(Relaxed), "takeover exercised the controller read");
        assert!(run_overlay_equipment(&mut runtime));
        runtime.retry_takeover_overlays(now + 1.5);
        assert!(!runtime.rules.has_takeover_revocation(adopted));

        TAKEOVER_SECOND_PAWN.store(200, Relaxed);
        runtime.players.spawn(5, u64::try_from(tick + 1).unwrap(), 200).unwrap();
        capture_test_life(&mut runtime, 5);
        let damage = |runtime: &Runtime| runtime.life_state(5).unwrap().modifiers.damage_taken_multiplier;
        runtime.update_boss_evolution(now + 2.0).unwrap();
        assert_eq!(ADOPTED_HEAL.load(Relaxed), 155, "the adopted incumbent gets +75, not +50");
        assert_eq!(damage(&runtime), 0.75);
    }
}

#[test]
fn dead_adopted_boss_blocks_successor_until_its_model_scale_is_restored() {
    use std::sync::atomic::AtomicBool;
    static REFUSE_RESTORE: AtomicBool = AtomicBool::new(false);
    unsafe extern "C" fn health(slot: i32) -> i32 {
        if slot == 5 { 250 } else { 80 }
    }
    unsafe extern "C" fn heal(_: i32, _: i32) {}
    unsafe extern "C" fn scale(handle: i32, amount: f32) {
        if amount != 1.0 || !REFUSE_RESTORE.load(Relaxed) {
            unsafe { drop_test_set_scale(handle, amount) };
        }
    }
    unsafe extern "C" fn event_slot(_: usize, field: &Str) -> i32 {
        if field.as_str() == "userid" { 2 } else { -1 }
    }

    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,
            "presets":{"leader":{"modifiers":{"body_scale":1.5,"damage_taken_multiplier":0.75}}},
            "modes":[{"id":"composed","name":"C","description":"C","enabled":true,
                      "world":{"boss_evolution":{"heal_interval_seconds":1,"boss_pool":["leader"]}}}]}"#,
    );
    add_composed_second(&mut runtime);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientHealth = health; s2sdk::__s2sdk_SetClientHealth = heal;
            s2sdk::__s2sdk_SetEntityModelScale = scale; s2sdk::__s2sdk_GetEntityModelScale = drop_test_scale;
            s2sdk::__s2sdk_GetEventPlayerSlot = event_slot; s2sdk::__s2sdk_GetEventString = empty_event_string;
        }
    };
    DROP_SCALE.store(1.0f32.to_bits(), Relaxed);
    REFUSE_RESTORE.store(false, Relaxed);
    let now = s2sdk::GetGameTime();
    runtime.start_boss_evolution();
    runtime.update_boss_evolution(now + 1.0).unwrap();
    assert_eq!(super::super::public_properties::State::entity_model_scale(500), Some(1.5));

    REFUSE_RESTORE.store(true, Relaxed);
    runtime.queue_bot_takeover(2);
    TAKEOVER_SECOND_PAWN.store(0, Relaxed);
    TAKEOVER_PAWN.store(500, Relaxed);
    let tick = s2sdk::GetGameTickCount() + 1;
    runtime.apply_pending_takeovers(tick);
    assert_eq!(runtime.players.identity(2).unwrap().pawn_handle, 500);
    TAKEOVER_PLAYER_ALIVE.store(false, Relaxed);
    runtime.event("player_death", 0);
    assert!(runtime.players.identity(2).is_none());
    assert!(runtime.public_properties.model_scale_restore_pending(500));
    assert!(runtime.retired_effects.is_empty());
    assert!(!runtime.equipment_lifecycle.pawn_item_retirement_pending(500));

    TAKEOVER_SECOND_PAWN.store(200, Relaxed);
    runtime.players.spawn(5, u64::try_from(tick + 1).unwrap(), 200).unwrap();
    capture_test_life(&mut runtime, 5);
    let damage_multiplier = |runtime: &Runtime| runtime.life_state(5).unwrap().modifiers.damage_taken_multiplier;
    runtime.update_boss_evolution(now + 2.0).unwrap();
    assert_eq!(damage_multiplier(&runtime), 1.0, "scale is the only outstanding retirement receipt");
    assert_eq!(super::super::public_properties::State::entity_model_scale(500), Some(1.5));

    REFUSE_RESTORE.store(false, Relaxed);
    runtime
        .public_properties
        .update(false, &runtime.players, runtime.controller.generation(), &mut runtime.rng);
    assert!(!runtime.public_properties.model_scale_restore_pending(500));
    assert_eq!(super::super::public_properties::State::entity_model_scale(500), Some(1.0));
    runtime.update_boss_evolution(now + 2.1).unwrap();
    assert_eq!(damage_multiplier(&runtime), 0.75);
}

#[test]
fn round_cleanup_and_shutdown_keep_grant_weapons_until_native_removal_acknowledges() {
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for round_transition in [false, true] {
        let (mut runtime, _base) = composed_runtime(
            r#"{
            "schema_version":2,"presets":{"rifle":{"loadout":{"weapons":["ak47"]}}},
            "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"loadout":{"clear":false}}}]
        }"#,
        );
        let _gear = mock_overlay_equipment(200);
        let player = LivePlayer::resolve(2).unwrap();
        let task = runtime.combat_task(player).unwrap();
        let pack = runtime.controller.config().unwrap().presets["rifle"].pack.clone();
        let now = s2sdk::GetGameTime();
        runtime.set_player_pack(task, v2::OverlayPriority::SkillPick, 1, Some(pack), now).unwrap();
        assert!(run_overlay_equipment(&mut runtime));
        assert_eq!(*OVERLAY_GEAR.lock().unwrap(), [(123, 200), (700, 200)]);
        let cleanup = |runtime: &mut Runtime| {
            if round_transition {
                runtime.cleanup_effects(true);
                assert!(!runtime.cleanup_complete_for_round_transition_without_bombs());
            } else {
                assert!(runtime.shutdown().is_err());
            }
        };
        cleanup(&mut runtime);
        let [retire] = runtime.take_equipment_cleanup().try_into().expect("one owned grant entity to retire");
        cleanup(&mut runtime); // cancelling again must not lose the already issued removal
        assert!(matches!(
            retire,
            crate::effects::equipment::Action::Remove {
                handle: 700,
                owner: crate::effects::equipment::RemovalOwner::PawnItem(200),
                ..
            }
        ));
        assert!(runtime.action_valid(&EngineAction::Equipment(retire)));
        REFUSE_OVERLAY_REMOVE.store(true, Relaxed);
        let result = crate::effects::equipment::execute(retire, || runtime.action_valid(&EngineAction::Equipment(retire)));
        runtime.finish_equipment_action(retire, result);
        assert!(!runtime.equipment_lifecycle.is_clean());
        REFUSE_OVERLAY_REMOVE.store(false, Relaxed);
        let [retry] = runtime
            .take_equipment_cleanup()
            .try_into()
            .expect("refusal leaves a recoverable native removal");
        let result = crate::effects::equipment::execute(retry, || runtime.action_valid(&EngineAction::Equipment(retry)));
        runtime.finish_equipment_action(retry, result);
        assert!(runtime.equipment_lifecycle.is_clean());
        assert_eq!(*OVERLAY_GEAR.lock().unwrap(), [(123, 200)]);
    }
}

#[test]
fn round_leases_knife_drop_for_grants_and_revokes_an_unclaimed_grant_knife() {
    use std::sync::atomic::AtomicBool;
    static DROP_ENABLED: AtomicBool = AtomicBool::new(false);
    unsafe extern "C" fn find(name: &Str) -> u64 {
        if name.as_str() == "mp_drop_knife_enable" {
            4
        } else {
            unsafe { takeover_find_convar(name) }
        }
    }
    unsafe extern "C" fn get(handle: u64) -> Str {
        if handle == 4 {
            Str::from_str(if DROP_ENABLED.load(Relaxed) { "1" } else { "0" })
        } else {
            unsafe { takeover_get_convar(handle) }
        }
    }
    unsafe extern "C" fn set(handle: u64, value: &Str, replicate: bool, notify: bool) {
        if handle == 4 {
            DROP_ENABLED.store(value.as_str() == "1", Relaxed);
        } else {
            unsafe { takeover_set_convar(handle, value, replicate, notify) };
        }
    }
    unsafe extern "C" fn no_clients() -> i32 {
        0
    }
    unsafe extern "C" fn create(_: u16, _: &Vec3, _: bool) -> i32 {
        OVERLAY_GEAR.lock().unwrap().push((950, -1));
        950
    }

    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,"presets":{"knife":{"loadout":{"knives":2}}},
            "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"loadout":{"clear":false}},
                      "grants":[{"id":"round","select":{"kind":"all_players"},"payload":{"self_pool":["knife"]}}]}]}"#,
    );
    let _gear = mock_overlay_equipment(200);
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_FindConVar = find; s2sdk::__s2sdk_GetConVarValue = get; s2sdk::__s2sdk_SetConVarValue = set;
            imomoe_native_base::__imomoe_native_base_CreateWorldItem = create;
        }
    };
    DROP_ENABLED.store(false, Relaxed);
    runtime.refresh_round_demands();
    {
        let _max_clients = unsafe {
            mock_imports! { s2sdk::__s2sdk_GetMaxClients = no_clients; }
        };
        runtime.activate_round(runtime.round.unwrap(), s2sdk::GetGameTickCount(), true).unwrap();
    }
    assert!(
        DROP_ENABLED.load(Relaxed),
        "a reachable multi-knife grant leases the ConVar even with no players yet"
    );
    let task = runtime.combat_task(LivePlayer::resolve(2).unwrap()).unwrap();
    let pack = runtime.controller.config().unwrap().presets["knife"].pack.clone();
    let now = s2sdk::GetGameTime();
    runtime.set_player_pack(task, v2::OverlayPriority::Role, 2, Some(pack), now).unwrap();
    assert!(run_overlay_equipment(&mut runtime));
    {
        let mut gear = OVERLAY_GEAR.lock().unwrap();
        gear.iter_mut().find(|record| record.0 == 800).unwrap().1 = -1; // Player drops the equipped grant knife.
    }
    let keys = [(v2::OverlayPriority::Role, 2)];
    assert!(!runtime.remove_player_packs(task, &keys, now + 1.0).unwrap());
    REFUSE_OVERLAY_REMOVE.store(true, Relaxed);
    assert!(!run_overlay_equipment(&mut runtime));
    assert!(!runtime.remove_player_packs(task, &keys, now + 1.1).unwrap());
    REFUSE_OVERLAY_REMOVE.store(false, Relaxed);
    assert!(run_overlay_equipment(&mut runtime));
    assert!(runtime.remove_player_packs(task, &keys, now + 1.2).unwrap());
    assert_eq!(*OVERLAY_GEAR.lock().unwrap(), [(123, 200)]);

    runtime.parameters.restore().unwrap();
    assert!(!DROP_ENABLED.load(Relaxed));
}

#[test]
fn knives_only_overlay_grants_and_retires_its_knife_over_a_nonclearing_loadout() {
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{
        "schema_version":2,"presets":{"knife":{"loadout":{"knives":1}}},
        "modes":[{"id":"composed","name":"C","description":"C","enabled":true,"base":{"loadout":{"clear":false}}}]
    }"#,
    );
    let _gear = mock_overlay_equipment(200);
    let task = runtime.combat_task(LivePlayer::resolve(2).unwrap()).unwrap();
    let pack = runtime.controller.config().unwrap().presets["knife"].pack.clone();
    let now = s2sdk::GetGameTime();
    runtime.set_player_pack(task, v2::OverlayPriority::Role, 2, Some(pack), now).unwrap();
    assert!(
        run_overlay_equipment(&mut runtime),
        "knives-only change must reach the native equipment sink"
    );
    assert_eq!(*OVERLAY_GEAR.lock().unwrap(), [(123, 200), (800, 200)]);

    let keys = [(v2::OverlayPriority::Role, 2)];
    assert!(!runtime.remove_player_packs(task, &keys, now + 1.0).unwrap());
    assert!(run_overlay_equipment(&mut runtime));
    assert!(runtime.remove_player_packs(task, &keys, now + 2.0).unwrap());
    assert_eq!(*OVERLAY_GEAR.lock().unwrap(), [(123, 200)], "retire only the dynamically granted knife");
}

#[test]
fn live_two_knife_grant_equips_one_spawns_one_and_preserves_the_firearm_draw() {
    static DROPS: std::sync::Mutex<Vec<(u16, [f32; 3])>> = std::sync::Mutex::new(Vec::new());
    unsafe extern "C" fn create(definition: u16, at: &Vec3, _: bool) -> i32 {
        DROPS.lock().unwrap().push((definition, [at.x, at.y, at.z]));
        OVERLAY_GEAR.lock().unwrap().push((950, -1));
        950
    }

    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{
        "schema_version":2,"presets":{"knife":{"loadout":{"knives":2}}},
        "modes":[{"id":"composed","name":"C","description":"C","enabled":true,
            "base":{"loadout":{"clear":false,"weapons":{"pick":[{"from":["ak47","m4a1"],"per_slot":true}],"draw":"per_spawn"}}}}]
    }"#,
    );
    let _gear = mock_overlay_equipment(200);
    let _sdk = unsafe {
        mock_imports! { imomoe_native_base::__imomoe_native_base_CreateWorldItem = create; }
    };
    DROPS.lock().unwrap().clear();
    let player = LivePlayer::resolve(2).unwrap();
    let task = runtime.combat_task(player).unwrap();
    runtime.effects.get_mut(&2).unwrap().drawn_loadout_weapons = vec!["ak47".to_owned()];
    OVERLAY_GEAR.lock().unwrap().push((700, 200));
    let pack = runtime.controller.config().unwrap().presets["knife"].pack.clone();
    let now = s2sdk::GetGameTime();
    runtime.set_player_pack(task, v2::OverlayPriority::Role, 2, Some(pack), now).unwrap();
    assert!(run_overlay_equipment(&mut runtime));
    let origin = s2sdk::GetEntityAbsOrigin(player.pawn_handle);
    assert_eq!(*DROPS.lock().unwrap(), [(59, [origin.x, origin.y, origin.z + 16.0])]);
    let mut granted = OVERLAY_GEAR.lock().unwrap().clone();
    granted.sort_unstable();
    assert_eq!(granted, [(123, 200), (700, 200), (800, 200), (950, -1)]);
    assert_eq!(runtime.effects[&2].drawn_loadout_weapons, ["ak47"]);

    let keys = [(v2::OverlayPriority::Role, 2)];
    assert!(!runtime.remove_player_packs(task, &keys, now + 1.0).unwrap());
    assert!(run_overlay_equipment(&mut runtime));
    assert!(runtime.remove_player_packs(task, &keys, now + 2.0).unwrap());
    assert_eq!(*OVERLAY_GEAR.lock().unwrap(), [(123, 200), (700, 200)]);
}

#[test]
fn refused_native_birth_vital_prevents_commit_and_spawn_rule() {
    use std::sync::atomic::{AtomicI32, AtomicU8};
    static REFUSE: AtomicU8 = AtomicU8::new(0);
    static ARMOR: AtomicI32 = AtomicI32::new(60);
    static HELMET: AtomicI32 = AtomicI32::new(0);
    unsafe extern "C" fn health(slot: i32, value: i32) {
        if REFUSE.load(Relaxed) != 0 {
            unsafe { takeover_set_health(slot, value) };
        }
    }
    unsafe extern "C" fn armor(_: i32) -> i32 {
        ARMOR.load(Relaxed)
    }
    unsafe extern "C" fn set_armor(_: i32, value: i32) {
        if REFUSE.load(Relaxed) != 1 {
            ARMOR.store(value, Relaxed);
        }
    }
    unsafe extern "C" fn get_schema(entity: usize, class: &Str, field: &Str, index: i32) -> i64 {
        if field.as_str() == "m_bHasHelmet" {
            i64::from(HELMET.load(Relaxed))
        } else {
            unsafe { takeover_get_schema(entity, class, field, index) }
        }
    }
    unsafe extern "C" fn set_schema(entity: usize, class: &Str, field: &Str, value: i64, notify: bool, index: i32) {
        if field.as_str() == "m_bHasHelmet" {
            if REFUSE.load(Relaxed) != 2 {
                HELMET.store(value as i32, Relaxed);
            }
        } else {
            unsafe { takeover_set_schema(entity, class, field, value, notify, index) };
        }
    }
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for refusal in 0..=2 {
        let (mut runtime, _base) = composed_runtime(
            r#"{
            "schema_version":2,"modes":[{"id":"composed","enabled":true,"name":"C","description":"C",
                "base":{"modifiers":{"health":140,"armor":125,"helmet":true},"rules":[
                    {"when":{"trigger":"on_spawn"},"do":[{"action":"heal","fixed":5}]}]}}]
        }"#,
        );
        let _sdk = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_SetClientHealth = health; s2sdk::__s2sdk_GetClientArmor = armor;
                s2sdk::__s2sdk_SetClientArmor = set_armor; s2sdk::__s2sdk_GetEntSchema2 = get_schema; s2sdk::__s2sdk_SetEntSchema2 = set_schema;
            }
        };
        TAKEOVER_HEALTH.store(90, Relaxed);
        ARMOR.store(60, Relaxed);
        HELMET.store(0, Relaxed);
        REFUSE.store(refusal, Relaxed);
        let player = LivePlayer::resolve(2).unwrap();
        let task = runtime.combat_task(player).unwrap();
        runtime.effects.remove(&2);
        let birth = EngineAction::Loadout(task, player, Vec::new());
        let mut prepared = runtime.take_equipment_effect(&birth).unwrap().expect("capture a fresh birth transaction");
        let outcome = prepared.effect.apply(&[], || runtime.action_valid(&birth));
        assert!(
            matches!(
                &outcome,
                Err(crate::fault::PlayerFailure::Failed {
                    operation: "loadout.birth",
                    ..
                })
            ),
            "{refusal}: {outcome:?}"
        );
        runtime.finish_equipment_effect(prepared.map_epoch, &birth, prepared.effect, Ok(outcome));
        assert!(runtime.equipment_lifecycle.birth_aborted(task));
        assert!(!runtime.effects.contains_key(&2));
        assert!(take_rules(&mut runtime).is_empty(), "a failed birth cannot fire on_spawn");
        REFUSE.store(3, Relaxed);
        runtime.retry_retired_effects();
        assert_eq!(
            (TAKEOVER_HEALTH.load(Relaxed), ARMOR.load(Relaxed), HELMET.load(Relaxed)),
            (90, 60, 0),
            "earlier successfully written birth vitals are restored after failure of field {refusal}"
        );
    }
}

#[test]
fn takeover_reported_after_disable_restores_an_older_aborted_birth() {
    assert_aborted_birth_armor_rollback(AbortedBirthHandoff::ReportedAfterDisable);
}

#[test]
fn cleanup_and_shutdown_retain_aborted_birth_rollback_through_unlinked_takeover() {
    assert_aborted_birth_armor_rollback(AbortedBirthHandoff::DisableDuringGap);
}

#[test]
fn takeover_binding_gap_retains_aborted_birth_vitals_without_writing_through_either_slot() {
    assert_aborted_birth_armor_rollback(AbortedBirthHandoff::BindingGap);
}

#[test]
fn takeover_keeps_aborted_birth_armor_rollback_bound_to_the_same_pawn() {
    assert_aborted_birth_armor_rollback(AbortedBirthHandoff::Immediate);
}

#[test]
fn aborted_helmet_write_keeps_refused_armor_rollback_until_readback_confirms() {
    assert_aborted_birth_armor_rollback(AbortedBirthHandoff::None);
}

enum AbortedBirthHandoff {
    None,
    Immediate,
    BindingGap,
    DisableDuringGap,
    ReportedAfterDisable,
}

fn assert_aborted_birth_armor_rollback(handoff: AbortedBirthHandoff) {
    let takeover = !matches!(handoff, AbortedBirthHandoff::None);
    let late_event = matches!(handoff, AbortedBirthHandoff::ReportedAfterDisable);
    let disable = late_event || matches!(handoff, AbortedBirthHandoff::DisableDuringGap);
    use std::sync::atomic::{AtomicBool, AtomicI32};
    static ARMOR: AtomicI32 = AtomicI32::new(60);
    static RESTORE_SLOT: AtomicI32 = AtomicI32::new(-1);
    static REFUSE_RESTORE: AtomicBool = AtomicBool::new(true);
    unsafe extern "C" fn armor(_: i32) -> i32 {
        ARMOR.load(Relaxed)
    }
    unsafe extern "C" fn set_armor(slot: i32, value: i32) {
        if value != 60 || !REFUSE_RESTORE.load(Relaxed) {
            ARMOR.store(value, Relaxed);
            if value == 60 {
                RESTORE_SLOT.store(slot, Relaxed);
            }
        }
    }
    unsafe extern "C" fn helmet_unchanged(entity: usize, class: &Str, field: &Str, index: i32) -> i64 {
        if field.as_str() == "m_bHasHelmet" {
            0
        } else {
            unsafe { takeover_get_schema(entity, class, field, index) }
        }
    }
    unsafe extern "C" fn refuse_helmet(entity: usize, class: &Str, field: &Str, value: i64, notify: bool, index: i32) {
        if field.as_str() != "m_bHasHelmet" {
            unsafe { takeover_set_schema(entity, class, field, value, notify, index) };
        }
    }
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,"modes":[{"id":"composed","enabled":true,"name":"C","description":"C",
            "base":{"modifiers":{"health":140,"armor":125,"helmet":true}}}]}"#,
    );
    let donor = if takeover {
        add_composed_second(&mut runtime);
        5
    } else {
        2
    };
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientArmor = armor; s2sdk::__s2sdk_SetClientArmor = set_armor;
            s2sdk::__s2sdk_GetEntSchema2 = helmet_unchanged; s2sdk::__s2sdk_SetEntSchema2 = refuse_helmet;
            s2sdk::__s2sdk_GetClientPawn = exact_takeover_pawn; s2sdk::__s2sdk_GetEventPlayerSlot = rule_event_slot;
        }
    };
    ARMOR.store(60, Relaxed);
    RESTORE_SLOT.store(-1, Relaxed);
    REFUSE_RESTORE.store(true, Relaxed);
    TAKEOVER_HEALTH.store(90, Relaxed);
    let player = LivePlayer::resolve(donor).unwrap();
    let task = runtime.combat_task(player).unwrap();
    runtime.effects.remove(&donor);
    runtime.equipment_lifecycle.cancel_player(donor);
    let birth = EngineAction::Loadout(task, player, Vec::new());
    let mut prepared = runtime.take_equipment_effect(&birth).unwrap().unwrap();
    let outcome = prepared.effect.apply(&[], || runtime.action_valid(&birth));
    assert!(outcome.is_err(), "helmet write was refused after armor had confirmed");
    assert_eq!(ARMOR.load(Relaxed), 125);
    runtime.finish_equipment_effect(prepared.map_epoch, &birth, prepared.effect, Ok(outcome));

    runtime.retry_retired_effects();
    assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 90);
    assert_eq!(ARMOR.load(Relaxed), 125);
    assert_eq!(runtime.retired_effects.len(), 1, "the unconfirmed armor restore remains owned");
    if takeover {
        if !late_event {
            runtime.queue_bot_takeover(2);
        }
        TAKEOVER_SECOND_PAWN.store(0, Relaxed);
        TAKEOVER_PAWN.store(500, Relaxed);
        let tick = s2sdk::GetGameTickCount() + 1;
        if disable || matches!(handoff, AbortedBirthHandoff::BindingGap) {
            TAKEOVER_PLAYER_ALIVE.store(false, Relaxed);
            TAKEOVER_PAWN_CONTROLLER.store(105, Relaxed);
            TAKEOVER_PAWN.store(0, Relaxed);
            assert!(LivePlayer::resolve_present(donor).is_none());
            assert!(LivePlayer::resolve_present(2).is_none());
            assert!(crate::game::pawn_is_living(500));
            if late_event {
                runtime.command(crate::commands::Command::Enable(false), -1).unwrap();
                assert_ne!(runtime.controller.generation(), task.round);
                assert!(runtime.pending_takeovers.is_empty());
                assert_eq!(
                    runtime.retired_effects.len(),
                    1,
                    "disable cannot erase live pawn vitals before the event arrives"
                );
                runtime.event("bot_takeover", 0);
                assert!(
                    runtime
                        .pending_takeovers
                        .iter()
                        .any(|pending| pending.rollback_only && pending.round != task.round)
                );
            }
            runtime.apply_pending_takeovers(tick);
            assert!(runtime.pending_takeovers.iter().any(|pending| pending.slot == 2));

            REFUSE_RESTORE.store(false, Relaxed); // Any restoration through either slot would now succeed.
            runtime.retry_retired_effects();
            assert_eq!(RESTORE_SLOT.load(Relaxed), -1);
            assert_eq!(ARMOR.load(Relaxed), 125);
            assert_eq!(runtime.retired_effects.len(), 1, "both forward links are absent");
            if disable && !late_event {
                runtime.command(crate::commands::Command::Enable(false), -1).unwrap();
                assert_ne!(runtime.controller.generation(), task.round);
                assert!(!runtime.effects_ready);
                assert!(runtime.shutdown().is_err(), "unload must wait for the rollback");
                assert!(
                    runtime
                        .pending_takeovers
                        .iter()
                        .any(|entry| entry.rollback_only && entry.round == task.round)
                );
                assert_eq!(runtime.retired_effects.len(), 1);
            }

            TAKEOVER_PAWN.store(500, Relaxed);
            assert!(LivePlayer::resolve(2).is_none(), "the recipient's reverse link has not settled");
            runtime.retry_retired_effects();
            assert_eq!(RESTORE_SLOT.load(Relaxed), -1);
            assert_eq!(runtime.retired_effects.len(), 1, "a forward link alone still cannot authorize writes");
            REFUSE_RESTORE.store(true, Relaxed);
            TAKEOVER_PAWN_CONTROLLER.store(102, Relaxed);
        }
        runtime.retry_retired_effects();
        assert_eq!(runtime.retired_effects.len(), 1, "the deferred native rebind cannot discard rollback");
        if disable {
            TAKEOVER_TICK.store(tick + 1, Relaxed);
            assert!(runtime.shutdown().is_err(), "native armor still refuses restoration after adoption");
            assert!(runtime.pending_takeovers.is_empty());
        } else {
            runtime.apply_pending_takeovers(tick + 1);
        }
        let adopted = runtime.combat_task(LivePlayer::resolve(2).unwrap()).unwrap();
        assert_eq!(runtime.retired_effects[0].identity, adopted.player);
        runtime.retry_retired_effects();
        assert_eq!(ARMOR.load(Relaxed), 125);
        if !disable {
            assert!(runtime.equipment_lifecycle.birth_aborted(adopted));
        }
        assert!(!runtime.equipment_lifecycle.birth_committed(adopted));
        assert!(!runtime.effects.contains_key(&2));
    }

    REFUSE_RESTORE.store(false, Relaxed);
    if disable {
        runtime.shutdown().unwrap();
    } else {
        runtime.retry_retired_effects();
    }
    assert_eq!(ARMOR.load(Relaxed), 60);
    assert_eq!(RESTORE_SLOT.load(Relaxed), 2);
    assert!(runtime.retired_effects.is_empty());
}

#[test]
fn aborted_birth_death_cannot_evaluate_or_dispatch_its_revive_rule() {
    unsafe extern "C" fn refuse_health(_: i32, _: i32) {}
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _base) = composed_runtime(
        r#"{"schema_version":2,"modes":[{"id":"composed","enabled":true,"name":"C","description":"C",
            "base":{"modifiers":{"health":140},"rules":[{"when":{"trigger":"on_death"},"do":[{"action":"revive"}]}]}}]}"#,
    );
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_SetClientHealth = refuse_health; s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
            s2sdk::__s2sdk_GetEventPlayerSlot = rule_event_slot; s2sdk::__s2sdk_GetEventString = empty_event_string;
        }
    };
    TAKEOVER_HEALTH.store(90, Relaxed);
    let player = LivePlayer::resolve(2).unwrap();
    let task = runtime.combat_task(player).unwrap();
    runtime.effects.remove(&2);
    runtime.equipment_lifecycle.cancel_player(2);
    let birth = EngineAction::Loadout(task, player, Vec::new());
    let mut prepared = runtime.take_equipment_effect(&birth).unwrap().unwrap();
    let outcome = prepared.effect.apply(&[], || runtime.action_valid(&birth));
    assert!(outcome.is_err());
    runtime.finish_equipment_effect(prepared.map_epoch, &birth, prepared.effect, Ok(outcome));
    assert!(runtime.equipment_lifecycle.birth_aborted(task));
    assert_eq!(
        runtime.life_state(2).unwrap().rules.len(),
        1,
        "staged rules still exist for the failed task"
    );

    TAKEOVER_PLAYER_ALIVE.store(false, Relaxed);
    TAKEOVER_HEALTH.store(0, Relaxed);
    runtime.event("player_death", 0);
    assert!(runtime.players.identity(2).is_none(), "the real death event retired the task");
    assert!(take_rules(&mut runtime).is_empty(), "staged on_death must never queue a revive");
}

#[test]
fn swap_rechecks_both_movement_holds_without_requiring_position_readback() {
    use std::sync::atomic::{AtomicI32, AtomicUsize};
    static HELD: AtomicI32 = AtomicI32::new(-1);
    static TELEPORTS: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == 2 { s2sdk::CSTeam::T } else { s2sdk::CSTeam::CT }
    }
    unsafe extern "C" fn move_type(pawn: i32) -> s2sdk::MoveType {
        if HELD.load(Relaxed) == pawn {
            s2sdk::MoveType::None
        } else {
            s2sdk::MoveType::Walk
        }
    }
    unsafe extern "C" fn set_move_type(pawn: i32, kind: s2sdk::MoveType) {
        HELD.store(if kind == s2sdk::MoveType::None { pawn } else { -1 }, Relaxed);
    }
    unsafe extern "C" fn schema(entity: usize, class: &Str, field: &Str, index: i32) -> i64 {
        if field.as_str() == "m_pCollision" {
            1
        } else {
            unsafe { takeover_get_schema(entity, class, field, index) }
        }
    }
    unsafe extern "C" fn hull(_: usize, _: &Str, field: &Str, _: i32) -> Vec3 {
        if field.as_str() == "m_vecMins" {
            [-16.0, -16.0, 0.0].into()
        } else {
            [16.0, 16.0, 72.0].into()
        }
    }
    unsafe extern "C" fn origin(handle: i32) -> Vec3 {
        if handle == 500 { [200.0, 0.0, 0.0].into() } else { Vec3::default() }
    }
    unsafe extern "C" fn trace(
        _: i32,
        _: &Vec3,
        at: &Vec3,
        _: &Vec3,
        _: &Vec3,
        out: &mut Vec3,
        fraction: &mut f32,
        _: &mut bool,
        _: &mut i32,
        _: &mut bool,
        _: &mut Vec3,
    ) -> bool {
        *out = *at;
        *fraction = 1.0;
        true
    }
    unsafe extern "C" fn teleport(_: i32, _: &Vec3, _: &Vec3, _: &Vec3) {
        TELEPORTS.fetch_add(1, Relaxed);
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for held in [2, 5] {
        let (mut runtime, _base) = composed_runtime(
            r#"{
            "schema_version":2,"modes":[{"id":"composed","enabled":true,"name":"C","description":"C",
                "base":{"rules":[{"when":{"trigger":"on_hit","source":"enemy_damage"},"do":{"pick_branch":[
                    {"id":"swap","weight":1,"do":[{"action":"spatial_transfer","route":"swap","target":"enemy"}]},
                    {"id":"heal","weight":1,"do":[{"action":"heal","fixed":5,"cap":"base_health"}]}]}}]}}]
        }"#,
        );
        add_composed_second(&mut runtime);
        HELD.store(-1, Relaxed);
        TELEPORTS.store(0, Relaxed);
        let _sdk = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_GetClientTeam = team; s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
                s2sdk::__s2sdk_GetEntityMoveType = move_type; s2sdk::__s2sdk_SetEntityMoveType = set_move_type;
                s2sdk::__s2sdk_GetEntSchema2 = schema; s2sdk::__s2sdk_GetEntSchemaVector3D2 = hull;
                s2sdk::__s2sdk_GetEntityAbsOrigin = origin; s2sdk::__s2sdk_TeleportEntity = teleport;
                imomoe_native_base::__imomoe_native_base_TracePlayerMovementHull = trace;
            }
        };
        let actor = LivePlayer::resolve(2).unwrap();
        let target = LivePlayer::resolve(5).unwrap();
        let event = v2::RuleEvent::Hit {
            direct_firearm: true,
            lethal: false,
            health_loss: true,
        };
        TAKEOVER_HEALTH.store(100, Relaxed);
        assert!(runtime.queue_rule_event(actor, Some(target), event, Default::default()));
        let swap = take_rules(&mut runtime).pop().unwrap();
        assert!(matches!(swap.actions.as_slice(), [v2::RuleAction::SpatialTransfer { .. }]));
        assert!(
            runtime
                .effects
                .get_mut(&held)
                .unwrap()
                .grant_movement_hold(s2sdk::GetGameTime() + 5.0)
                .unwrap()
        );
        HELD.store(-1, Relaxed); // Even if the engine's move type drifts back, the plugin still owns the hold.

        let _active = quick_defuse::ActiveRuntime::install(runtime);
        rules::execute(swap);
        assert_eq!(
            TELEPORTS.load(Relaxed),
            0,
            "a held participant acquired after selection must block dispatch"
        );
        TAKEOVER_HEALTH.store(90, Relaxed);
        let heal = quick_defuse::in_runtime(|runtime| {
            assert!(runtime.queue_rule_event(actor, Some(target), event, Default::default()));
            take_rules(runtime).pop().unwrap()
        });
        assert!(
            matches!(heal.actions.as_slice(), [v2::RuleAction::Heal { .. }]),
            "the held participant must also exclude the branch before the draw"
        );
        rules::execute(heal);
        assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 95);
        let swap = quick_defuse::in_runtime(|runtime| {
            runtime
                .effects
                .get_mut(&held)
                .unwrap()
                .expire_movement_hold(s2sdk::GetGameTime() + 5.0)
                .unwrap();
            TAKEOVER_HEALTH.store(100, Relaxed);
            queue_direct_hit(runtime)
        });
        rules::execute(swap);
        assert_eq!(
            TELEPORTS.load(Relaxed),
            2,
            "unchanged native readback must not suppress the second teleport"
        );
    }
}

#[test]
fn relocation_rechecks_hard_holds_and_interrupts_only_single_player_movement_leases() {
    use crate::effects::TemporaryMovementOwner::{Grapple, WallHang};
    use std::sync::atomic::{AtomicBool, AtomicU32};
    static HELD: AtomicBool = AtomicBool::new(false);
    static GRAVITY: [AtomicU32; 2] = [const { AtomicU32::new(1.0f32.to_bits()) }; 2];
    static X: AtomicU32 = AtomicU32::new(0);
    static TELEPORTS: std::sync::Mutex<Vec<(i32, f32)>> = std::sync::Mutex::new(Vec::new());

    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == 2 { s2sdk::CSTeam::T } else { s2sdk::CSTeam::CT }
    }
    unsafe extern "C" fn move_type(pawn: i32) -> s2sdk::MoveType {
        if pawn == 200 && HELD.load(Relaxed) {
            s2sdk::MoveType::None
        } else {
            s2sdk::MoveType::Walk
        }
    }
    unsafe extern "C" fn set_move_type(_: i32, kind: s2sdk::MoveType) {
        HELD.store(kind == s2sdk::MoveType::None, Relaxed);
    }
    unsafe extern "C" fn gravity(slot: i32) -> f32 {
        f32::from_bits(GRAVITY[usize::from(slot == 5)].load(Relaxed))
    }
    unsafe extern "C" fn set_gravity(slot: i32, value: f32) {
        GRAVITY[usize::from(slot == 5)].store(value.to_bits(), Relaxed);
    }
    unsafe extern "C" fn schema(entity: usize, class: &Str, field: &Str, index: i32) -> i64 {
        if field.as_str() == "m_pCollision" {
            1
        } else {
            unsafe { takeover_get_schema(entity, class, field, index) }
        }
    }
    unsafe extern "C" fn hull(_: usize, _: &Str, field: &Str, _: i32) -> Vec3 {
        if field.as_str() == "m_vecMins" {
            [-16.0, -16.0, 0.0].into()
        } else {
            [16.0, 16.0, 72.0].into()
        }
    }
    unsafe extern "C" fn origin(slot_or_pawn: i32) -> Vec3 {
        if matches!(slot_or_pawn, 5 | 500) {
            [200.0, 0.0, 0.0].into()
        } else {
            [f32::from_bits(X.load(Relaxed)), 0.0, 0.0].into()
        }
    }
    unsafe extern "C" fn angles(_: i32) -> Vec3 {
        Vec3::default()
    }
    unsafe extern "C" fn trace(
        _: i32,
        from: &Vec3,
        to: &Vec3,
        _: &Vec3,
        _: &Vec3,
        out: &mut Vec3,
        fraction: &mut f32,
        hit: &mut bool,
        _: &mut i32,
        _: &mut bool,
        normal: &mut Vec3,
    ) -> bool {
        *out = *to;
        if from.z > 0.0 && to.z < 0.0 {
            out.z = 0.0;
            *fraction = from.z / (from.z - to.z);
            *hit = true;
            normal.z = 1.0;
        } else {
            *fraction = 1.0;
        }
        true
    }
    unsafe extern "C" fn teleport(pawn: i32, at: &Vec3, _: &Vec3, _: &Vec3) {
        let slot = if pawn == 200 { 2 } else { 5 };
        TELEPORTS.lock().unwrap().push((pawn, unsafe { gravity(slot) }));
        X.store(at.x.to_bits(), Relaxed);
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for (route, owner, moving_slot) in [
        ("rewind", WallHang, 2),
        ("behind_target", Grapple, 2),
        ("swap", Grapple, 2),
        ("swap", WallHang, 5),
    ] {
        let action = if route == "rewind" {
            r#"{"action":"temporal_rewind","seconds_ago":1}"#.to_owned()
        } else {
            format!(r#"{{"action":"spatial_transfer","route":"{route}","target":"enemy"}}"#)
        };
        let source = r#"{"schema_version":2,"modes":[{"id":"composed","enabled":true,"name":"C","description":"C",
            "base":{"rules":[{"when":{"trigger":"on_hit","source":"enemy_damage"},"do":{"pick_branch":[
                {"id":"relocate","weight":1,"do":[@ACTION@]},
                {"id":"heal","weight":1,"do":[{"action":"heal","fixed":5,"cap":"base_health"}]}]}}]}}]}"#
            .replace("@ACTION@", &action);
        let (mut runtime, _base) = composed_runtime(&source);
        add_composed_second(&mut runtime);
        let _sdk = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_GetClientTeam = team; s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
                s2sdk::__s2sdk_GetEntityMoveType = move_type; s2sdk::__s2sdk_SetEntityMoveType = set_move_type;
                s2sdk::__s2sdk_GetClientGravity = gravity; s2sdk::__s2sdk_SetClientGravity = set_gravity;
                s2sdk::__s2sdk_GetClientButtons = formal53_buttons; s2sdk::__s2sdk_GetClientEyeAngles = angles;
                s2sdk::__s2sdk_GetEntSchema2 = schema; s2sdk::__s2sdk_GetEntSchemaVector3D2 = hull;
                s2sdk::__s2sdk_GetClientAbsOrigin = origin; s2sdk::__s2sdk_GetEntityAbsOrigin = origin;
                s2sdk::__s2sdk_GetEntityAbsVelocity = composed_velocity; s2sdk::__s2sdk_TeleportEntity = teleport;
                imomoe_native_base::__imomoe_native_base_TracePlayerMovementHull = trace;
            }
        };
        HELD.store(false, Relaxed);
        for gravity in &GRAVITY {
            gravity.store(1.0f32.to_bits(), Relaxed);
        }
        TELEPORTS.lock().unwrap().clear();
        X.store(0.0f32.to_bits(), Relaxed);
        let now = s2sdk::GetGameTime();
        runtime.record_rewind_history(now - 1.0, 1);
        X.store(50.0f32.to_bits(), Relaxed);
        TAKEOVER_HEALTH.store(100, Relaxed); // Only relocation is feasible until the hold scenario.
        let actor = LivePlayer::resolve(2).unwrap();
        let enemy = LivePlayer::resolve(5).unwrap();
        let select = |runtime: &mut Runtime| {
            let event = v2::RuleEvent::Hit {
                direct_firearm: true,
                lethal: false,
                health_loss: true,
            };
            assert!(runtime.queue_rule_event(actor, Some(enemy), event, Default::default()), "{route}");
            take_rules(runtime).pop().unwrap()
        };
        let temporary_move = |runtime: &mut Runtime| {
            runtime
                .effects
                .get_mut(&moving_slot)
                .unwrap()
                .acquire_temporary_movement(owner, 0.0)
                .unwrap();
        };
        let expected = |work: &rules::RulesAction| {
            assert!(
                matches!(
                    work.actions.as_slice(),
                    [v2::RuleAction::TemporalRewind { .. } | v2::RuleAction::SpatialTransfer { .. }]
                ),
                "{route}"
            );
        };
        if route == "rewind" {
            let work = select(&mut runtime);
            expected(&work);
            assert!(runtime.effects.get_mut(&2).unwrap().grant_movement_hold(now + 1.0).unwrap());
            TAKEOVER_HEALTH.store(90, Relaxed);
            let fallback = select(&mut runtime);
            assert!(matches!(fallback.actions.as_slice(), [v2::RuleAction::Heal { .. }]));
            let _active = quick_defuse::ActiveRuntime::install(runtime);
            rules::execute(work);
            assert!(TELEPORTS.lock().unwrap().is_empty(), "a late hard hold must cancel the rewind");
            rules::execute(fallback);
            assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 95);
            quick_defuse::in_runtime(|runtime| {
                runtime.effects.get_mut(&2).unwrap().expire_movement_hold(now + 1.1).unwrap();
            });
            TAKEOVER_HEALTH.store(100, Relaxed);
            let work = quick_defuse::in_runtime(|runtime| {
                temporary_move(runtime);
                select(runtime)
            });
            expected(&work);
            rules::execute(work);
            assert_eq!(f32::from_bits(X.load(Relaxed)), 0.0, "rewind reaches the historical position");
        } else if route == "swap" {
            let work = select(&mut runtime);
            expected(&work);
            temporary_move(&mut runtime);
            TAKEOVER_HEALTH.store(90, Relaxed);
            let fallback = select(&mut runtime);
            assert!(matches!(fallback.actions.as_slice(), [v2::RuleAction::Heal { .. }]));
            let _active = quick_defuse::ActiveRuntime::install(runtime);
            rules::execute(work);
            assert!(TELEPORTS.lock().unwrap().is_empty(), "swap must not interrupt either participant's lease");
            assert_eq!(unsafe { gravity(moving_slot) }, 0.0);
            rules::execute(fallback);
            assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 95);
            continue;
        } else {
            temporary_move(&mut runtime);
            let work = select(&mut runtime);
            expected(&work);
            let _active = quick_defuse::ActiveRuntime::install(runtime);
            rules::execute(work);
            assert!(f32::from_bits(X.load(Relaxed)) > 100.0, "transfer reaches the position behind the enemy");
        }
        assert_eq!(
            *TELEPORTS.lock().unwrap(),
            [(200, 1.0)],
            "temporary gravity must be restored before teleport"
        );
    }
}
