// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
static TRACE: AtomicUsize = AtomicUsize::new(0);

fn test_round() -> RoundGeneration {
    RoundController::new(None, funrounds_core::Capabilities::default()).unwrap().generation()
}

fn test_source(round: RoundGeneration, slot: i32, pawn_handle: i32, tick: i32) -> Source {
    let mut tracker = PlayerTracker::default();
    tracker.connect(slot);
    let identity = tracker.spawn(slot, 1, pawn_handle as u32).unwrap();
    Source {
        task: PlayerTask { round, player: identity },
        player: LivePlayer {
            slot,
            controller_handle: 100 + slot,
            pawn_handle,
        },
        kind: GrenadeKind::He,
        tick,
        team: 2,
        random_grenade_fuse: None,
    }
}

#[test]
fn guidance_pairs_spawn_and_throw_in_either_order_and_keeps_complete_signed_handles() {
    let round = test_round();
    for (throw_tick, spawn_tick) in [(10, 11), (11, 10)] {
        let source = GuidanceThrow {
            source: test_source(round, 2, -200, throw_tick),
            epoch: 7,
        };
        let spawn = GuidanceSpawn {
            handle: -800,
            class: "hegrenade_projectile",
            tick: spawn_tick,
            epoch: 7,
            game_time: spawn_tick as f32,
        };
        let owners = HashMap::from([(0, source.source.player.pawn_handle)]);
        let candidates = guidance_candidate_pairs(&[source], &[spawn], &owners, round, 7);
        assert_eq!(candidates, [(0, 0)]);
        assert!(resolve_guidance_candidates(&candidates, &[source], &[spawn], 12).pairs.is_empty());
        assert_eq!(resolve_guidance_candidates(&candidates, &[source], &[spawn], 13).pairs, [(0, 0)]);
    }
    assert!(guidance_tick_pair(10, 9));
    assert_eq!(
        resolve_guidance_candidates(
            &[(0, 0)],
            &[GuidanceThrow {
                source: test_source(round, 2, -200, 10),
                epoch: 7
            }],
            &[GuidanceSpawn {
                handle: -800,
                class: "hegrenade_projectile",
                tick: 9,
                epoch: 7,
                game_time: 9.0,
            }],
            12,
        )
        .pairs,
        [(0, 0)],
        "a valid adjacent-tick pair resolves only after the window closes"
    );
}

#[test]
fn different_throwables_from_the_same_player_pair_by_native_class() {
    let round = test_round();
    let source = test_source(round, 2, -200, 10);
    let throws = [
        GuidanceThrow { source, epoch: 7 },
        GuidanceThrow {
            source: Source {
                kind: GrenadeKind::Decoy,
                ..source
            },
            epoch: 7,
        },
    ];
    let spawns = [
        GuidanceSpawn {
            handle: -801,
            class: classname(GrenadeKind::Decoy),
            tick: 10,
            epoch: 7,
            game_time: 4.0,
        },
        GuidanceSpawn {
            handle: -800,
            class: classname(GrenadeKind::He),
            tick: 10,
            epoch: 7,
            game_time: 4.0,
        },
    ];
    assert_eq!(
        guidance_candidate_pairs(&throws, &spawns, &HashMap::from([(0, -200), (1, -200)]), round, 7),
        [(0, 1), (1, 0)]
    );
}

#[test]
fn guidance_pairs_concurrent_different_owners_but_never_guesses_ambiguous_same_owner_throws() {
    let round = test_round();
    let first = test_source(round, 0, -200, 10);
    let second = test_source(round, 1, 300, 10);
    let throws = [GuidanceThrow { source: first, epoch: 3 }, GuidanceThrow { source: second, epoch: 3 }];
    let spawns = [
        GuidanceSpawn {
            handle: -800,
            class: "hegrenade_projectile",
            tick: 10,
            epoch: 3,
            game_time: 10.0,
        },
        GuidanceSpawn {
            handle: 900,
            class: "hegrenade_projectile",
            tick: 11,
            epoch: 3,
            game_time: 11.0,
        },
    ];
    let owners = HashMap::from([(0, -200), (1, 300)]);
    let candidates = guidance_candidate_pairs(&throws, &spawns, &owners, round, 3);
    assert_eq!(candidates, [(0, 0), (1, 1)]);

    let duplicated_event = [GuidanceThrow { source: first, epoch: 3 }, GuidanceThrow { source: first, epoch: 3 }];
    let same_owner_spawns = [
        GuidanceSpawn {
            handle: -801,
            class: "hegrenade_projectile",
            tick: 10,
            epoch: 3,
            game_time: 10.0,
        },
        GuidanceSpawn {
            handle: -802,
            class: "hegrenade_projectile",
            tick: 10,
            epoch: 3,
            game_time: 10.0,
        },
    ];
    let same_owner_map = HashMap::from([(0, -200), (1, -200)]);
    let ambiguous = guidance_candidate_pairs(&duplicated_event, &same_owner_spawns, &same_owner_map, round, 3);
    assert_eq!(ambiguous.len(), 4);
    let resolution = resolve_guidance_candidates(&ambiguous, &duplicated_event, &same_owner_spawns, 12);
    assert!(resolution.pairs.is_empty());
    assert_eq!(resolution.ambiguous_components, [(2, 2)]);

    let one_throw = [GuidanceThrow { source: first, epoch: 3 }];
    let one_throw_two_spawns = guidance_candidate_pairs(&one_throw, &same_owner_spawns, &same_owner_map, round, 3);
    assert_eq!(
        resolve_guidance_candidates(&one_throw_two_spawns, &one_throw, &same_owner_spawns, 12).ambiguous_components,
        [(1, 2)]
    );
}

#[test]
fn guidance_pairing_waits_for_adjacent_events_before_committing_or_discarding() {
    let round = test_round();
    let first_throw = GuidanceThrow {
        source: test_source(round, 2, -200, 10),
        epoch: 4,
    };
    let first_spawn = GuidanceSpawn {
        handle: -800,
        class: "hegrenade_projectile",
        tick: 10,
        epoch: 4,
        game_time: 10.0,
    };
    let first_owner = HashMap::from([(0, -200)]);
    let first_candidates = guidance_candidate_pairs(&[first_throw], &[first_spawn], &first_owner, round, 4);
    let early = resolve_guidance_candidates(&first_candidates, &[first_throw], &[first_spawn], 11);
    assert!(early.pairs.is_empty());
    assert!(early.discard_throws.is_empty() && early.discard_spawns.is_empty());

    let second_throw = GuidanceThrow {
        source: test_source(round, 2, -200, 11),
        epoch: 4,
    };
    let second_spawn = GuidanceSpawn {
        handle: -801,
        class: "hegrenade_projectile",
        tick: 11,
        epoch: 4,
        game_time: 11.0,
    };
    let throws = [first_throw, second_throw];
    let spawns = [first_spawn, second_spawn];
    let owners = HashMap::from([(0, -200), (1, -200)]);
    let candidates = guidance_candidate_pairs(&throws, &spawns, &owners, round, 4);
    assert_eq!(candidates.len(), 4);
    let waiting = resolve_guidance_candidates(&candidates, &throws, &spawns, 12);
    assert!(waiting.pairs.is_empty());
    assert!(waiting.discard_throws.is_empty() && waiting.discard_spawns.is_empty());
    let closed = resolve_guidance_candidates(&candidates, &throws, &spawns, 13);
    assert!(closed.pairs.is_empty(), "late adjacent observations reveal the full ambiguity");
    assert_eq!(closed.ambiguous_components, [(2, 2)]);
}

#[test]
fn guidance_spawn_epoch_rejects_handles_observed_before_round_or_activation_boundary() {
    let round = test_round();
    let throw = GuidanceThrow {
        source: test_source(round, 2, -200, 20),
        epoch: 9,
    };
    let old_epoch_spawn = GuidanceSpawn {
        handle: -800,
        class: "hegrenade_projectile",
        tick: 20,
        epoch: 8,
        game_time: 20.0,
    };
    let owners = HashMap::from([(0, -200)]);
    assert!(guidance_candidate_pairs(&[throw], &[old_epoch_spawn], &owners, round, 9).is_empty());
}

#[test]
fn queued_spawn_keeps_its_callback_tick_instead_of_update_tick() {
    let observed = SpawnObservation {
        handle: -800,
        tick: 24,
        epoch: 6,
        game_time: 24.5,
    };
    assert_eq!(
        GuidanceSpawn::from_observation(observed, "hegrenade_projectile"),
        GuidanceSpawn {
            handle: -800,
            class: "hegrenade_projectile",
            tick: 24,
            epoch: 6,
            game_time: 24.5,
        }
    );
}

#[test]
fn delayed_proximity_match_merges_with_guidance_for_the_same_spawned_he() {
    let round = test_round();
    let source = test_source(round, 2, -200, 10);
    let mut grenades = HashMap::new();
    assert!(merge_guidance_association(&mut grenades, -800, source, 3.5, 4.0,));

    // The older proximity pending path can match this entity later in the same update.
    assert!(merge_proximity_grenade(&mut grenades, -800, source));
    let grenade = &grenades[&-800];
    assert_eq!(grenade.source, source);
    assert_eq!(
        grenade.guidance,
        Some(Guidance {
            seeker: Seeker::Searching,
            spawned_at: 3.5,
            last_game_time: 4.0,
            force_retarget: false,
        })
    );
}

#[test]
fn stale_proximity_source_retains_paused_he_fuse_recovery() {
    let round = test_round();
    let source = test_source(round, 1, 100, 10);
    let target = test_source(round, 2, 200, 10);
    let mut fuse_pause = guidance_fuse_pause(12.0, 10.0, 4.0).unwrap();
    fuse_pause.confirmed = true;
    let mut grenade = Grenade {
        source,
        waiting: None,
        claimed: false,
        guidance: Some(Guidance {
            seeker: Seeker::Tracking(target.player, target.task),
            spawned_at: 9.0,
            last_game_time: 10.0,
            force_retarget: false,
        }),
        guidance_fuse: Some(fuse_pause),
        random_fuse: None,
    };

    assert_eq!(relinquish_stale_proximity_ownership(&mut grenade), Some(fuse_pause));
    assert!(grenade.guidance.is_none());
    assert_eq!(grenade.guidance_fuse, Some(fuse_pause));
}

#[test]
fn guidance_target_order_prefers_nearest_then_stable_complete_identity() {
    assert_eq!(guidance_target_order((4.0, 8, -20), (9.0, 2, 10)), std::cmp::Ordering::Less);
    assert_eq!(guidance_target_order((4.0, 2, -20), (4.0, 8, 10)), std::cmp::Ordering::Less);
    assert_eq!(guidance_target_order((4.0, 2, -20), (4.0, 2, 10)), std::cmp::Ordering::Less);
}

#[test]
fn guidance_budget_starts_at_projectile_spawn_and_retargeting_keeps_it() {
    let round = test_round();
    let first_source = test_source(round, 1, 100, 10);
    let second_source = test_source(round, 2, 200, 10);
    let mut guidance = Guidance {
        seeker: Seeker::Tracking(first_source.player, first_source.task),
        spawned_at: 3.0,
        last_game_time: 6.0,
        force_retarget: false,
    };
    guidance.seeker = Seeker::Tracking(second_source.player, second_source.task);

    assert_eq!(guidance.seeker, Seeker::Tracking(second_source.player, second_source.task));
    assert_eq!(guidance.spawned_at, 3.0);
    assert_eq!(guidance.last_game_time, 6.0);
    assert_eq!(remaining_guidance_budget(guidance.spawned_at, 7.0, 8.0), Some(4.0));
    assert_eq!(remaining_guidance_budget(guidance.spawned_at, 11.0, 8.0), None);
    assert_eq!(remaining_guidance_budget(guidance.spawned_at, 2.9, 8.0), None);
    assert_eq!(remaining_guidance_budget(guidance.spawned_at, 7.0, f32::INFINITY), None);
}

#[test]
fn guidance_fuse_restore_resumes_remaining_time_and_yields_to_native_deadlines() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _imports = Imports;
    crate::test_support::init_plugify_strings();
    unsafe {
        s2sdk::__s2sdk_IsValidEntHandle = Some(valid);
        s2sdk::__s2sdk_GetEntityClassname = Some(guidance_class);
        s2sdk::__s2sdk_EntHandleToEntPointer = Some(guidance_pointer);
        s2sdk::__s2sdk_GetEntSchemaEnt2 = Some(guidance_thrower);
        s2sdk::__s2sdk_GetEntSchemaFloat2 = Some(guidance_fuse_deadline);
        s2sdk::__s2sdk_SetEntSchemaFloat2 = Some(guidance_set_fuse_deadline);
        s2sdk::__s2sdk_GetGameTime = Some(guidance_game_time);
    }
    let source = test_source(test_round(), 1, 100, 10);
    let mut fuse_pause = guidance_fuse_pause(12.0, 10.0, 4.0).unwrap();
    fuse_pause.confirmed = true;
    let mut action = GuidanceFuseRestoreAction {
        source,
        handle: -800,
        fuse_pause,
        restore_deadline: None,
    };
    GUIDANCE_GAME_TIME.store(12.0f32.to_bits(), Ordering::Relaxed);
    *GUIDANCE_FUSE_DEADLINE.lock().unwrap() = f64::NAN;
    let error = execute_guidance_fuse_restore(&mut action, |_| true).unwrap_err();
    assert_eq!(error.scope, crate::fault::Scope::Operation("grenade_guidance.restore"));
    GUIDANCE_GAME_TIME.store(12.5f32.to_bits(), Ordering::Relaxed);
    *GUIDANCE_FUSE_DEADLINE.lock().unwrap() = fuse_pause.held_deadline;
    execute_guidance_fuse_restore(&mut action, |_| true).unwrap();
    assert!(same_fuse_deadline(*GUIDANCE_FUSE_DEADLINE.lock().unwrap(), 14.0));

    // A deadline changed by proximity or native fuse logic is not overwritten.
    *GUIDANCE_FUSE_DEADLINE.lock().unwrap() = 12.0;
    execute_guidance_fuse_restore(&mut action, |_| true).unwrap();
    assert!(same_fuse_deadline(*GUIDANCE_FUSE_DEADLINE.lock().unwrap(), 12.0));

    // A randomized fuse restores its current effective deadline (which may
    // be due already), not the captured stock deadline or guidance budget.
    let mut randomized = GuidanceFuseRestoreAction {
        restore_deadline: Some(8.0),
        ..action
    };
    *GUIDANCE_FUSE_DEADLINE.lock().unwrap() = fuse_pause.held_deadline;
    execute_guidance_fuse_restore(&mut randomized, |_| true).unwrap();
    assert!(same_fuse_deadline(*GUIDANCE_FUSE_DEADLINE.lock().unwrap(), 8.0));
}

#[test]
fn guidance_fuse_pause_captures_native_remaining_and_holds_only_through_budget() {
    let pause = guidance_fuse_pause(22.0, 20.0, 4.0).unwrap();
    assert_eq!(pause.native_deadline, 22.0);
    assert_eq!(pause.remaining_seconds, 2.0);
    assert_eq!(pause.held_deadline, 26.5);
    assert!(!pause.confirmed);
    assert!(guidance_deadline_owned(pause, pause.native_deadline, 20.0, true));
    let mut confirmed = pause;
    confirmed.confirmed = true;
    assert!(guidance_deadline_owned(confirmed, confirmed.held_deadline, 21.0, false));
    assert!(
        !guidance_deadline_owned(confirmed, confirmed.native_deadline, 21.0, false),
        "an external write back to the original deadline permanently relinquishes the lease"
    );
    assert!(guidance_fuse_pause(20.0, 20.0, 4.0).is_none(), "an already due native fuse wins");
    assert!(
        guidance_fuse_pause(22.0, 20.0, 0.0).is_none(),
        "an expired guidance budget cannot acquire the fuse"
    );
    assert!(guidance_fuse_pause(f64::NAN, 20.0, 4.0).is_none());
}

unsafe extern "C" fn trace(
    _: &Vec3,
    end: &Vec3,
    _: i32,
    _: i32,
    pos: &mut Vec3,
    fraction: &mut f64,
    hit: &mut bool,
    entity: &mut i32,
    solid: &mut bool,
) -> bool {
    let mode = TRACE.load(Ordering::Relaxed);
    if mode == 4 {
        return false;
    }
    *pos = *end;
    *fraction = if mode == 0 { 1.0 } else { 0.5 };
    *hit = mode != 0;
    *entity = if mode == 2 { 700 } else { 500 };
    if mode == 3 {
        *solid = true;
    }
    // The provider's boolean is false for a completed unobstructed trace.
    *hit
}
struct Imports;
impl Drop for Imports {
    fn drop(&mut self) {
        unsafe {
            s2sdk::__s2sdk_TraceLine = None;
            s2sdk::__s2sdk_GetEntityAbsVelocity = None;
            s2sdk::__s2sdk_SetEntityAbsVelocity = None;
            s2sdk::__s2sdk_GetEntityAbsOrigin = None;
            s2sdk::__s2sdk_GetClientAbsOrigin = None;
            s2sdk::__s2sdk_GetClientEyePosition = None;
            s2sdk::__s2sdk_GetEntityClassname = None;
            s2sdk::__s2sdk_IsValidEntHandle = None;
            s2sdk::__s2sdk_EntHandleToEntPointer = None;
            s2sdk::__s2sdk_GetEntSchemaEnt2 = None;
            s2sdk::__s2sdk_GetEntSchemaFloat2 = None;
            s2sdk::__s2sdk_SetEntSchemaFloat2 = None;
            s2sdk::__s2sdk_GetGameTime = None;
            crate::imomoe_native_base::__imomoe_native_base_GetGrenadeDetonationState = None;
        }
    }
}
#[test]
fn flash_facing_uses_full_eye_angles_and_rejects_invalid_geometry() {
    let eyes = Vec3 { x: 0.0, y: 0.0, z: 64.0 };
    let point = |x, y, z| Vec3 { x, y, z };
    let angles = |pitch, yaw| Vec3 { x: pitch, y: yaw, z: 0.0 };

    assert!(faces_point(eyes, angles(0.0, 0.0), point(100.0, 0.0, 64.0)));
    assert!(!faces_point(eyes, angles(0.0, 0.0), point(-100.0, 0.0, 64.0)));
    // In Source's angle convention positive pitch looks down.
    assert!(faces_point(eyes, angles(45.0, 0.0), point(100.0, 0.0, -36.0)));
    assert!(!faces_point(eyes, angles(45.0, 0.0), point(100.0, 0.0, 164.0)));
    assert!(!faces_point(eyes, angles(f32::NAN, 0.0), point(100.0, 0.0, 64.0)));
    assert!(!faces_point(eyes, angles(0.0, f32::INFINITY), point(100.0, 0.0, 64.0)));
    assert!(!faces_point(eyes, angles(0.0, 0.0), point(f32::INFINITY, 0.0, 64.0)));
}

#[test]
fn fuse_delay_uses_game_time_and_keeps_zero_immediate() {
    assert!(elapsed(10.0, 10.0, 0.0));
    assert!(!elapsed(10.05, 10.0, 0.1));
    assert!(elapsed(10.1, 10.0, 0.1));
    assert!(!elapsed(10.0, 10.0, 0.0001));
    assert!(!elapsed(f32::NAN, 10.0, 0.1));
    assert!(!elapsed(10.0, f32::NAN, 0.1));
}

#[test]
fn only_flash_proximity_requires_a_facing_angle() {
    assert!(needs_facing(GrenadeKind::Flash));
    for kind in [GrenadeKind::He, GrenadeKind::Smoke, GrenadeKind::Molotov, GrenadeKind::Incendiary] {
        assert!(!needs_facing(kind), "{kind:?}");
    }
}

#[test]
fn only_real_native_blast_damage_marks_he_detonation() {
    assert!(!he_damage_is_detonation(0, false), "direct projectile contact is not detonation");
    assert!(he_damage_is_detonation(crate::damage::DMG_BLAST, false));
    assert!(
        !he_damage_is_detonation(crate::damage::DMG_BLAST, true),
        "plugin replay damage is not a native detonation signal"
    );
}

#[test]
fn proximity_requires_real_trace_outputs_and_rejects_walls_or_startsolid() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _imports = Imports;
    unsafe {
        s2sdk::__s2sdk_TraceLine = Some(trace);
    }
    let start = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    let end = Vec3 { x: 100.0, y: 0.0, z: 32.0 };
    for (mode, expected) in [(0, true), (1, true), (2, false), (3, false), (4, false)] {
        TRACE.store(mode, Ordering::Relaxed);
        assert_eq!(clear_line(start, end, 800, Some(500)), expected, "trace mode={mode}");
    }
}
static VELOCITY: Mutex<Vec3> = Mutex::new(Vec3 { x: 75.0, y: -22.0, z: 300.0 });
static GUIDANCE_VELOCITY: Mutex<Vec3> = Mutex::new(Vec3 { x: 100.0, y: 0.0, z: 0.0 });
static GUIDANCE_FUSE_DEADLINE: Mutex<f64> = Mutex::new(5.0);
static GUIDANCE_GAME_TIME: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static DETONATION_STATE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
static WRITES: AtomicUsize = AtomicUsize::new(0);
static GUIDANCE_WRITES: AtomicUsize = AtomicUsize::new(0);
static NATIVE_KIND: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
unsafe extern "C" fn state(handle: i32, kind: i32) -> i32 {
    assert_eq!(handle, 800);
    NATIVE_KIND.store(kind, Ordering::Relaxed);
    DETONATION_STATE.load(Ordering::Relaxed)
}
unsafe extern "C" fn velocity(handle: i32) -> Vec3 {
    assert_eq!(handle, 800);
    *VELOCITY.lock().unwrap()
}
unsafe extern "C" fn set_velocity(handle: i32, value: &Vec3) {
    assert_eq!(handle, 800);
    WRITES.fetch_add(1, Ordering::Relaxed);
    *VELOCITY.lock().unwrap() = *value;
}
unsafe extern "C" fn valid(_: i32) -> bool {
    true
}

unsafe extern "C" fn guidance_velocity(handle: i32) -> Vec3 {
    assert_eq!(handle, -800);
    *GUIDANCE_VELOCITY.lock().unwrap()
}

unsafe extern "C" fn guidance_set_velocity(handle: i32, value: &Vec3) {
    assert_eq!(handle, -800);
    GUIDANCE_WRITES.fetch_add(1, Ordering::Relaxed);
    *GUIDANCE_VELOCITY.lock().unwrap() = *value;
}

unsafe extern "C" fn guidance_origin(handle: i32) -> Vec3 {
    assert_eq!(handle, -800);
    Vec3 { x: 0.0, y: 0.0, z: 0.0 }
}

unsafe extern "C" fn guidance_feet(slot: i32) -> Vec3 {
    assert_eq!(slot, 2);
    Vec3 { x: 100.0, y: 0.0, z: 0.0 }
}

unsafe extern "C" fn guidance_eyes(slot: i32) -> Vec3 {
    assert_eq!(slot, 2);
    Vec3 { x: 100.0, y: 0.0, z: 64.0 }
}

unsafe extern "C" fn guidance_class(handle: i32) -> plugify::Str {
    assert_eq!(handle, -800);
    plugify::Str::from_str("hegrenade_projectile")
}

unsafe extern "C" fn guidance_pointer(handle: i32) -> usize {
    assert_eq!(handle, -800);
    900
}

unsafe extern "C" fn guidance_thrower(entity: usize, class: &Str, member: &Str, _: i32) -> i32 {
    assert_eq!(entity, 900);
    assert_eq!(class.as_str(), "CBaseGrenade");
    assert_eq!(member.as_str(), "m_hThrower");
    100
}

unsafe extern "C" fn guidance_fuse_deadline(entity: usize, class: &Str, member: &Str, _: i32) -> f64 {
    assert_eq!(entity, 900);
    assert_eq!(class.as_str(), PROJECTILE_CLASS);
    assert_eq!(member.as_str(), "m_flDetonateTime");
    *GUIDANCE_FUSE_DEADLINE.lock().unwrap()
}

unsafe extern "C" fn guidance_set_fuse_deadline(entity: usize, class: &Str, member: &Str, value: f64, _: bool, _: i32) {
    assert_eq!(entity, 900);
    assert_eq!(class.as_str(), PROJECTILE_CLASS);
    assert_eq!(member.as_str(), "m_flDetonateTime");
    *GUIDANCE_FUSE_DEADLINE.lock().unwrap() = f64::from(value as f32);
}

unsafe extern "C" fn guidance_game_time() -> f32 {
    f32::from_bits(GUIDANCE_GAME_TIME.load(Ordering::Relaxed))
}

#[test]
fn guidance_steers_from_current_motion_and_skips_stale_actions() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _imports = Imports;
    crate::test_support::init_plugify_strings();
    unsafe {
        s2sdk::__s2sdk_GetEntityAbsVelocity = Some(guidance_velocity);
        s2sdk::__s2sdk_SetEntityAbsVelocity = Some(guidance_set_velocity);
        s2sdk::__s2sdk_GetEntityAbsOrigin = Some(guidance_origin);
        s2sdk::__s2sdk_GetClientAbsOrigin = Some(guidance_feet);
        s2sdk::__s2sdk_GetClientEyePosition = Some(guidance_eyes);
        s2sdk::__s2sdk_GetEntityClassname = Some(guidance_class);
        s2sdk::__s2sdk_IsValidEntHandle = Some(valid);
        s2sdk::__s2sdk_EntHandleToEntPointer = Some(guidance_pointer);
        s2sdk::__s2sdk_GetEntSchemaEnt2 = Some(guidance_thrower);
        s2sdk::__s2sdk_GetEntSchemaFloat2 = Some(guidance_fuse_deadline);
        s2sdk::__s2sdk_SetEntSchemaFloat2 = Some(guidance_set_fuse_deadline);
        s2sdk::__s2sdk_GetGameTime = Some(guidance_game_time);
    }
    let round = test_round();
    let mut tracker = PlayerTracker::default();
    tracker.connect(1);
    tracker.connect(2);
    let source_identity = tracker.spawn(1, 1, 100).unwrap();
    let target_identity = tracker.spawn(2, 2, 200).unwrap();
    let source = Source {
        task: PlayerTask {
            round,
            player: source_identity,
        },
        player: LivePlayer {
            slot: 1,
            controller_handle: 101,
            pawn_handle: 100,
        },
        kind: GrenadeKind::He,
        tick: 1,
        team: 2,
        random_grenade_fuse: None,
    };
    let target = LivePlayer {
        slot: 2,
        controller_handle: 102,
        pawn_handle: 200,
    };
    let action = GuidanceAction {
        source,
        handle: -800,
        target,
        target_task: PlayerTask {
            round,
            player: target_identity,
        },
        settings: funrounds_core::GrenadeGuidanceSettings {
            grenades: Default::default(),
            range: 500.0,
            turn_rate_degrees_per_second: 90.0,
            max_speed: 150.0,
            max_guidance_seconds: 8.0,
        },
        delta_seconds: 0.1,
        game_time: 3.1,
        fuse_pause: Some(guidance_fuse_pause(5.0, 3.1, 7.8).unwrap()),
        pause_fuse: true,
        random_hold_deadline: None,
    };
    *GUIDANCE_FUSE_DEADLINE.lock().unwrap() = 5.0;
    GUIDANCE_GAME_TIME.store(3.1f32.to_bits(), Ordering::Relaxed);
    *GUIDANCE_VELOCITY.lock().unwrap() = Vec3 { x: 100.0, y: 0.0, z: 0.0 };
    GUIDANCE_WRITES.store(0, Ordering::Relaxed);
    let expected = funrounds_core::turn_projectile_velocity([100.0, 0.0, 0.0], [100.0, 0.0, 32.0], action.delta_seconds, action.settings).unwrap();
    execute_guidance(action, |_| true, || true).unwrap();
    let actual = *GUIDANCE_VELOCITY.lock().unwrap();
    assert!((actual.x - expected[0]).abs() < 0.001);
    assert!((actual.y - expected[1]).abs() < 0.001);
    assert!((actual.z - expected[2]).abs() < 0.001);
    assert_eq!(GUIDANCE_WRITES.load(Ordering::Relaxed), 1);
    assert!(same_fuse_deadline(
        *GUIDANCE_FUSE_DEADLINE.lock().unwrap(),
        action.fuse_pause.unwrap().held_deadline
    ));

    let mut first_action = action;
    first_action.delta_seconds = 0.0;
    first_action.game_time = 3.1;
    first_action.fuse_pause = Some(guidance_fuse_pause(5.0, 3.1, 7.8).unwrap());
    first_action.pause_fuse = true;
    *GUIDANCE_FUSE_DEADLINE.lock().unwrap() = 5.0;
    *GUIDANCE_VELOCITY.lock().unwrap() = Vec3 { x: 100.0, y: 0.0, z: 0.0 };
    GUIDANCE_WRITES.store(0, Ordering::Relaxed);
    execute_guidance(first_action, |_| true, || true).unwrap();
    assert_eq!(
        GUIDANCE_WRITES.load(Ordering::Relaxed),
        0,
        "the association update may have zero elapsed time, so it pauses the fuse but does not turn velocity"
    );
    assert!(same_fuse_deadline(
        *GUIDANCE_FUSE_DEADLINE.lock().unwrap(),
        first_action.fuse_pause.unwrap().held_deadline
    ));

    execute_guidance(action, |_| false, || true).unwrap();
    assert_eq!(GUIDANCE_WRITES.load(Ordering::Relaxed), 0, "stale actions must not write velocity");
}

#[test]
fn rejected_guidance_target_is_reselected_without_clearing_a_newer_action() {
    let round = test_round();
    let source = test_source(round, 1, 100, 10);
    let mut tracker = PlayerTracker::default();
    tracker.connect(2);
    let target_identity = tracker.spawn(2, 1, 200).unwrap();
    let target = LivePlayer {
        slot: 2,
        controller_handle: 102,
        pawn_handle: 200,
    };
    let target_task = PlayerTask {
        round,
        player: target_identity,
    };
    let action = GuidanceAction {
        source,
        handle: -800,
        target,
        target_task,
        settings: funrounds_core::GrenadeGuidanceSettings {
            grenades: Default::default(),
            range: 500.0,
            turn_rate_degrees_per_second: 90.0,
            max_speed: 150.0,
            max_guidance_seconds: 8.0,
        },
        delta_seconds: 0.1,
        game_time: 4.0,
        fuse_pause: Some(guidance_fuse_pause(5.0, 4.0, 7.0).unwrap()),
        pause_fuse: true,
        random_hold_deadline: None,
    };
    let mut grenades = HashMap::from([(
        action.handle,
        Grenade {
            source,
            waiting: None,
            claimed: false,
            guidance: Some(Guidance {
                seeker: Seeker::Tracking(target, target_task),
                spawned_at: 3.5,
                last_game_time: action.game_time,
                force_retarget: false,
            }),
            guidance_fuse: action.fuse_pause,
            random_fuse: None,
        },
    )]);

    // A queued target loses eligibility before its write (for example, LOS is blocked).
    assert!(request_guidance_retarget(&mut grenades, action));
    assert!(grenades[&action.handle].guidance.unwrap().force_retarget);
    assert_eq!(grenades[&action.handle].guidance.unwrap().spawned_at, 3.5);

    grenades.get_mut(&action.handle).unwrap().guidance = Some(Guidance {
        seeker: Seeker::Tracking(target, target_task),
        spawned_at: 3.5,
        last_game_time: 4.1,
        force_retarget: false,
    });
    assert!(!request_guidance_retarget(&mut grenades, action));
    assert_eq!(
        grenades[&action.handle].guidance.unwrap().last_game_time,
        4.1,
        "stale actions cannot clear a newer action"
    );
}

#[test]
fn fire_proximity_descends_without_teleport_or_detonate_and_yields_to_natural_start() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _imports = Imports;
    unsafe {
        crate::imomoe_native_base::__imomoe_native_base_GetGrenadeDetonationState = Some(state);
        s2sdk::__s2sdk_GetEntityAbsVelocity = Some(velocity);
        s2sdk::__s2sdk_SetEntityAbsVelocity = Some(set_velocity);
        s2sdk::__s2sdk_IsValidEntHandle = Some(valid);
    }
    let round = RoundController::new(None, funrounds_core::Capabilities::default()).unwrap().generation();
    let mut players = PlayerTracker::default();
    players.connect(2);
    let task = PlayerTask {
        round,
        player: players.spawn(2, 1, 200).unwrap(),
    };
    let player = LivePlayer {
        slot: 2,
        controller_handle: 100,
        pawn_handle: 200,
    };
    let action = |kind| Action {
        source: Source {
            task,
            player,
            kind,
            tick: 1,
            team: 2,
            random_grenade_fuse: None,
        },
        handle: 800,
        target: player,
        target_task: task,
        radius: 200.0,
    };
    for (kind, native) in [(GrenadeKind::Molotov, 2), (GrenadeKind::Incendiary, 3)] {
        for initial_z in [300.0, -1600.0] {
            *VELOCITY.lock().unwrap() = Vec3 {
                x: 75.0,
                y: -22.0,
                z: initial_z,
            };
            WRITES.store(0, Ordering::Relaxed);
            DETONATION_STATE.store(0, Ordering::Relaxed);
            execute(action(kind)).unwrap();
            let actual = *VELOCITY.lock().unwrap();
            assert_eq!((actual.x, actual.y, actual.z), (75.0, -22.0, initial_z.min(-1200.0)));
            assert_eq!(WRITES.load(Ordering::Relaxed), 1);
            assert_eq!(NATIVE_KIND.load(Ordering::Relaxed), native);
        }
        WRITES.store(0, Ordering::Relaxed);
        DETONATION_STATE.store(1, Ordering::Relaxed);
        execute(action(kind)).unwrap();
        assert_eq!(WRITES.load(Ordering::Relaxed), 0);
        DETONATION_STATE.store(-1, Ordering::Relaxed);
        assert!(execute(action(kind)).is_err());
        assert_eq!(WRITES.load(Ordering::Relaxed), 0);
    }
}
#[test]
fn shockwave_adds_to_current_velocity_each_time_instead_of_replaying_a_snapshot() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _imports = Imports;
    unsafe {
        s2sdk::__s2sdk_GetEntityAbsVelocity = Some(velocity);
        s2sdk::__s2sdk_SetEntityAbsVelocity = Some(set_velocity);
        s2sdk::__s2sdk_IsValidEntHandle = Some(valid);
    }
    let round = RoundController::new(None, funrounds_core::Capabilities::default()).unwrap().generation();
    let mut tracker = PlayerTracker::default();
    tracker.connect(2);
    let task = PlayerTask {
        round,
        player: tracker.spawn(2, 1, 800).unwrap(),
    };
    let action = ShockwaveAction {
        task,
        player: LivePlayer {
            slot: 2,
            controller_handle: 100,
            pawn_handle: 800,
        },
        delta: Vec3 { x: 100.0, y: 0.0, z: -10.0 },
    };
    *VELOCITY.lock().unwrap() = Vec3 { x: 75.0, y: -22.0, z: 300.0 };
    WRITES.store(0, Ordering::Relaxed);
    execute_shockwave(action).unwrap();
    execute_shockwave(action).unwrap();
    let actual = *VELOCITY.lock().unwrap();
    assert_eq!((actual.x, actual.y, actual.z), (275.0, -22.0, 280.0));
    assert_eq!(WRITES.load(Ordering::Relaxed), 2);
    VELOCITY.lock().unwrap().x = f32::NAN;
    assert!(execute_shockwave(action).is_err());
    assert_eq!(WRITES.load(Ordering::Relaxed), 2, "invalid velocity must not be overwritten");
}

#[test]
fn unusable_shockwave_velocity_is_local_to_the_victim() {
    unsafe extern "C" fn velocity(_: i32) -> Vec3 {
        [f32::NAN, 0.0, 0.0].into()
    }
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let previous = unsafe {
        let previous = s2sdk::__s2sdk_GetEntityAbsVelocity;
        s2sdk::__s2sdk_GetEntityAbsVelocity = Some(velocity);
        previous
    };
    let source = test_source(test_round(), 1, 100, 10);
    let result = execute_shockwave(ShockwaveAction {
        task: source.task,
        player: source.player,
        delta: [0.0, 0.0, 20.0].into(),
    });
    unsafe {
        s2sdk::__s2sdk_GetEntityAbsVelocity = previous;
    }
    let error = result.unwrap_err();
    assert_eq!(error.scope, crate::fault::Scope::Operation("he_shockwave.velocity"));
    assert_eq!(error.slot, Some(source.player.slot));
}
