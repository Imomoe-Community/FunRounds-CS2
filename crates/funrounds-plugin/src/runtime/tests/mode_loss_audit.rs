// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later
use super::*;
use crate::s2sdk;
use funrounds_core::{NextMode, Phase};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering::Relaxed};
const MODES: &str = r#"{"defaults":{"combat":{"spawn_protection":false}},"modes":[{"id":"composed","enabled":true,"name":"Fast","description":"Fast","movement":{"speed":1.5}},{"id":"ordinary","enabled":true,"name":"Ordinary","description":"Ordinary"}]}"#;
fn next_round(rt: &mut Runtime, seq: u64) -> Option<String> {
    let key = rt.controller.round_key(seq);
    assert!(rt.controller.start_round(key, false, &mut rt.rng));
    rt.controller.current_mode().map(|m| m.id.clone())
}
fn test_future(rt: &mut Runtime, kind: &str, expect_available: bool) {
    if !expect_available {
        rt.finish_recovery();
        let reported = rt.command(crate::commands::Command::Status, -1).unwrap();
        assert!(
            reported.contains("recovery=Ready") && reported.contains("effects_ready=true"),
            "status={reported}"
        );
    }
    let reported = rt.command(crate::commands::Command::Status, -1).unwrap();
    let missing = reported
        .lines()
        .find_map(|line| line.strip_prefix("capabilities="))
        .and_then(|rest| rest.split("missing=[").nth(1))
        .and_then(|list| list.strip_suffix(']'))
        .unwrap_or("");
    let is_missing = |field| missing.split(',').any(|item| item.trim() == field);
    assert_eq!(!is_missing("speed") && !is_missing("bomb_tracking"), expect_available);
    let ready = rt.faults.recovery;
    let selected = rt.command(crate::commands::Command::Next(NextMode::Id("ordinary".into())), -1);
    let first = next_round(rt, 51);
    rt.controller.queue_config(super::parse_test_config(MODES).unwrap());
    let second = next_round(rt, 52);
    println!(
        "{kind}: recovery={ready:?} next={selected:?} subsequent rounds={first:?},{second:?}, caps speed={} bomb_tracking={}",
        rt.controller.capabilities().speed,
        rt.controller.capabilities().bomb_tracking
    );
    assert_eq!(selected.is_ok(), expect_available);
    assert_eq!(first.is_some(), expect_available);
    assert_eq!(second.is_some(), expect_available);
}
#[test]
fn mode_audit_single_plant_and_unmatched_completion() {
    static PLANT_TICK: AtomicI32 = AtomicI32::new(20);
    static SLOT: AtomicI32 = AtomicI32::new(2);
    static BOMB: AtomicBool = AtomicBool::new(false);
    static AMBIGUOUS: AtomicBool = AtomicBool::new(false);
    static SCANS: AtomicI32 = AtomicI32::new(0);
    static WRITES: AtomicI32 = AtomicI32::new(0);
    static TIMER: AtomicU32 = AtomicU32::new(40f32.to_bits());
    static BLOW: AtomicU32 = AtomicU32::new(90f32.to_bits());
    fn field_value(field: &plugify::Str) -> &AtomicU32 {
        match field.as_str() {
            "m_flTimerLength" => &TIMER,
            "m_flC4Blow" => &BLOW,
            _ => unreachable!("unexpected C4 field"),
        }
    }
    unsafe extern "C" fn read_float(_: usize, _: &plugify::Str, field: &plugify::Str, _: i32) -> f64 {
        f64::from(f32::from_bits(field_value(field).load(Relaxed)))
    }
    unsafe extern "C" fn write_float(_: usize, _: &plugify::Str, field: &plugify::Str, value: f64, _: bool, _: i32) {
        WRITES.fetch_add(1, Relaxed);
        field_value(field).store((value as f32).to_bits(), Relaxed);
    }
    static SIDE: AtomicI32 = AtomicI32::new(2);
    unsafe extern "C" fn plant_tick() -> i32 {
        PLANT_TICK.load(Relaxed)
    }
    unsafe extern "C" fn plant_time() -> f32 {
        10.0
    }
    unsafe extern "C" fn team(_: i32) -> s2sdk::CSTeam {
        if SIDE.load(Relaxed) == 3 { s2sdk::CSTeam::CT } else { s2sdk::CSTeam::T }
    }
    unsafe extern "C" fn no_event_index(_: usize, _: &plugify::Str) -> i32 {
        0
    }
    unsafe extern "C" fn from_event(_: usize, _: &plugify::Str) -> i32 {
        SLOT.load(Relaxed)
    }
    unsafe extern "C" fn first() -> i32 {
        SCANS.fetch_add(1, Relaxed);
        if BOMB.load(Relaxed) { 888 } else { -1 }
    }
    unsafe extern "C" fn next(handle: i32) -> i32 {
        if handle == 888 && AMBIGUOUS.load(Relaxed) { 889 } else { -1 }
    }
    unsafe extern "C" fn valid(h: i32) -> bool {
        (h == 888 && BOMB.load(Relaxed)) || (h == 889 && AMBIGUOUS.load(Relaxed)) || unsafe { takeover_valid(h) }
    }
    unsafe extern "C" fn class(h: i32) -> plugify::Str {
        if matches!(h, 888 | 889) {
            plugify::Str::from_str("planted_c4")
        } else {
            unsafe { takeover_class(h) }
        }
    }
    unsafe extern "C" fn fake(_: i32) -> bool {
        true
    }
    unsafe extern "C" fn schema(entity: usize, class: &plugify::Str, field: &plugify::Str, i: i32) -> i64 {
        if matches!(entity, 888 | 889) && field.as_str() == "m_bBombTicking" {
            1
        } else {
            unsafe { takeover_get_schema(entity, class, field, i) }
        }
    }
    let _l = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for stage in [
        "map_without_event",
        "map_after_unresolved_event",
        "map_after_tick_jump",
        "map_existing_at_begin",
        "old_round_completion",
        "old_map_completion",
        "normal",
        "ambiguous",
        "no_begin",
        "early_entity_absent",
        "slot_unknown",
    ] {
        let (mut rt, _base) = composed_runtime(MODES);
        let _m = unsafe {
            mock_imports! {s2sdk::__s2sdk_GetEventPlayerSlot=from_event; s2sdk::__s2sdk_GetEventInt=no_event_index; s2sdk::__s2sdk_GetEntityAbsOrigin=takeover_entity_origin; s2sdk::__s2sdk_GetGameTickCount=plant_tick; s2sdk::__s2sdk_GetGameTime=plant_time;s2sdk::__s2sdk_GetFirstActiveEntity=first;s2sdk::__s2sdk_GetNextActiveEntity=next;s2sdk::__s2sdk_IsValidEntHandle=valid;s2sdk::__s2sdk_GetEntityClassname=class;s2sdk::__s2sdk_IsFakeClient=fake;s2sdk::__s2sdk_GetClientTeam=team;s2sdk::__s2sdk_GetEntSchema2=schema;
            s2sdk::__s2sdk_GetEntSchemaFloat2=read_float;s2sdk::__s2sdk_SetEntSchemaFloat2=write_float;}
        };
        SLOT.store(2, Relaxed);
        SIDE.store(2, Relaxed);
        use crate::bombs::WirePolicy;
        let settings = super::parse_test_config(r#"{"schema_version":2,"modes":[{"id":"audit","enabled":true,"name":"Audit","description":"Timer","world":{"bomb":{"kind":"native","explode_time":17}}}]}"#)
            .unwrap().modes.remove(0).world.bomb.unwrap();
        BOMB.store(stage == "map_existing_at_begin", Relaxed);
        AMBIGUOUS.store(false, Relaxed);
        WRITES.store(0, Relaxed);
        TIMER.store(40f32.to_bits(), Relaxed);
        BLOW.store(90f32.to_bits(), Relaxed);
        PLANT_TICK.store(20, Relaxed);
        let initial_round = rt.controller.generation();
        if !matches!(stage, "no_begin" | "map_without_event") {
            rt.event("bomb_beginplant", 1);
        }
        if stage == "slot_unknown" {
            SLOT.store(-1, Relaxed);
        }
        if stage != "map_without_event" {
            rt.event("bomb_planted", 2);
        }
        if stage == "old_map_completion" {
            rt.controller.reset();
            rt.bombs.discard_map_state().unwrap();
        }
        if matches!(stage, "old_map_completion" | "old_round_completion") {
            let key = rt.controller.round_key(30);
            assert!(rt.controller.start_round(key, false, &mut rt.rng));
            assert!(rt.controller.freeze_end(key));
        }

        let is_unrelated = stage.starts_with("map_") || matches!(stage, "old_map_completion" | "old_round_completion");
        if is_unrelated {
            let round = rt.controller.generation();
            SCANS.store(0, Relaxed);
            // Game updates can continue through the gap, or miss the whole window.
            if stage != "map_after_tick_jump" {
                for tick in 21..150 {
                    PLANT_TICK.store(tick, Relaxed);
                    if matches!(stage, "old_map_completion" | "old_round_completion") {
                        BOMB.store(true, Relaxed);
                    }
                    for error in rt.bombs.update(Some(&settings), false, round, &rt.players, &mut rt.rng).faults {
                        assert!(matches!(error.scope, crate::fault::Scope::Operation("bomb_tracking.installation")));
                        rt.handle_fault(error);
                    }
                }
            }
            BOMB.store(true, Relaxed);
            PLANT_TICK.store(150, Relaxed);
            for error in rt.bombs.update(Some(&settings), false, round, &rt.players, &mut rt.rng).faults {
                assert_eq!(stage, "map_after_tick_jump");
                assert!(matches!(error.scope, crate::fault::Scope::Operation("bomb_tracking.installation")));
                rt.handle_fault(error);
            }
            let searched = matches!(stage, "map_after_unresolved_event" | "map_existing_at_begin");
            let expired = searched || stage == "map_after_tick_jump";
            assert_eq!(SCANS.load(Relaxed), if searched { 2 } else { 0 }, "{stage}");
            assert_eq!(rt.faults.operation_warning_count(), usize::from(expired), "{stage}");
            assert_eq!(rt.bombs.wire_policy(round, 888), WirePolicy::Untracked, "{stage}");
            assert_eq!(rt.bombs.take_native_model_scale_candidate(), None, "{stage}");
            assert!(rt.bombs.take_actions().is_empty(), "{stage}");
            assert_eq!(WRITES.load(Relaxed), 0, "{stage}");
            assert_eq!(f32::from_bits(TIMER.load(Relaxed)), 40.0, "{stage}");
            assert_eq!(f32::from_bits(BLOW.load(Relaxed)), 90.0, "{stage}");
            assert_eq!(rt.controller.phase(), Phase::Running);
            assert_eq!(rt.controller.generation(), round);
        } else {
            BOMB.store(stage != "early_entity_absent", Relaxed);
            AMBIGUOUS.store(stage == "ambiguous", Relaxed);
            PLANT_TICK.store(21, Relaxed);
            let update = rt
                .bombs
                .update(Some(&settings), false, rt.controller.generation(), &rt.players, &mut rt.rng);
            assert!(update.faults.is_empty());
            if stage == "early_entity_absent" {
                assert_eq!(rt.bombs.wire_policy(initial_round, 888), WirePolicy::Unknown);
                assert_eq!(WRITES.load(Relaxed), 0);
            }
            BOMB.store(true, Relaxed);
            AMBIGUOUS.store(false, Relaxed);
            PLANT_TICK.store(22, Relaxed);
            let update = rt.bombs.update(Some(&settings), false, initial_round, &rt.players, &mut rt.rng);
            assert_eq!(update.faults.len(), usize::from(matches!(stage, "no_begin" | "ambiguous")));
            for error in update.faults {
                assert!(matches!(error.scope, crate::fault::Scope::Operation("bomb_tracking.installation")));
                rt.handle_fault(error);
            }
            assert_eq!(rt.controller.phase(), Phase::Running);
            assert_eq!(rt.controller.generation(), initial_round);
            if matches!(stage, "normal" | "early_entity_absent") {
                assert_eq!(rt.bombs.wire_policy(initial_round, 888), WirePolicy::Allowed);
                assert_eq!(rt.bombs.take_native_model_scale_candidate(), Some(888));
                assert_eq!(WRITES.load(Relaxed), 2);
                assert_eq!(f32::from_bits(TIMER.load(Relaxed)), 17.0);
                assert_eq!(f32::from_bits(BLOW.load(Relaxed)), 27.0);
            } else {
                let policy = if stage == "slot_unknown" {
                    WirePolicy::Unknown
                } else {
                    WirePolicy::Untracked
                };
                assert_eq!(rt.bombs.wire_policy(initial_round, 888), policy);
                assert_eq!(WRITES.load(Relaxed), 0);
                assert_eq!(rt.bombs.take_native_model_scale_candidate(), None);
            }
        }
        assert!(rt.controller.capabilities().bomb_tracking);
        test_future(&mut rt, stage, true);
        for side in [s2sdk::CSTeam::T, s2sdk::CSTeam::CT] {
            SIDE.store(side as i32, Relaxed);
            BOMB.store(false, Relaxed);
            // Drain the native C4 once the host removes it between rounds.
            rt.bombs.cleanup().unwrap();
            for action in rt.bombs.take_actions() {
                rt.bombs.action_finished(action, crate::bombs::execute(action), true).unwrap();
            }
            assert!(rt.bombs.is_clean());
            let key = rt.controller.round_key(51 + side as u64);
            assert!(rt.controller.start_round(key, false, &mut rt.rng));
            assert!(rt.controller.freeze_end(key));
            let round = rt.controller.generation();
            assert_eq!(rt.bombs.wire_policy(round, 888), WirePolicy::Untracked);
            PLANT_TICK.store(PLANT_TICK.load(Relaxed) + 1, Relaxed);
            SLOT.store(2, Relaxed);
            rt.event("bomb_beginplant", 1);
            rt.event("bomb_planted", 2);
            BOMB.store(true, Relaxed);
            PLANT_TICK.store(PLANT_TICK.load(Relaxed) + 1, Relaxed);
            assert!(rt.bombs.update(None, false, round, &rt.players, &mut rt.rng).faults.is_empty());
            assert_eq!(rt.bombs.wire_policy(round, 888), WirePolicy::Allowed);
        }
    }
}
#[test]
fn mode_audit_prestart_one_late_pawn() {
    unsafe extern "C" fn in_game(s: i32) -> bool {
        matches!(s, 2 | 5)
    }
    unsafe extern "C" fn console(_: i32, _: &plugify::Str) {}
    static SLOT: AtomicI32 = AtomicI32::new(2);
    unsafe extern "C" fn from_event(_: usize, _: &plugify::Str) -> i32 {
        SLOT.load(Relaxed)
    }
    unsafe extern "C" fn fake(_: i32) -> bool {
        true
    }
    let _l = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for stage in ["two_ready", "late_until_start", "late_resolved_by_start", "slot_reused"] {
        let (mut rt, _base) = composed_runtime(MODES);
        let _m = unsafe {
            mock_imports! {s2sdk::__s2sdk_IsClientInGame=in_game;s2sdk::__s2sdk_GetEventPlayerSlot=from_event; s2sdk::__s2sdk_GetEntityAbsOrigin=takeover_entity_origin;s2sdk::__s2sdk_GetClientTeam=takeover_team;s2sdk::__s2sdk_IsFakeClient=fake;s2sdk::__s2sdk_FindConVar=lifecycle_find_convar;s2sdk::__s2sdk_PrintToConsole=console;}
        };
        TAKEOVER_TICK.store(20, Relaxed);
        rt.controller.force_next(NextMode::Id("ordinary".into())).unwrap();
        rt.event("round_prestart", 1);
        let context = rt.take_prestart_context().unwrap();
        rt.finish_round_prestart(context);
        let before = rt.controller.generation();
        let selected = rt.controller.current_mode().map(|m| m.id.as_str());
        println!("prestart {stage}: selected={selected:?} phase={:?}", rt.controller.phase());
        assert_eq!(selected, Some("ordinary"));
        assert_eq!(rt.controller.phase(), Phase::Preparing);
        TAKEOVER_PAWN.store(if stage == "two_ready" { 200 } else { 0 }, Relaxed);
        TAKEOVER_SECOND_PAWN.store(500, Relaxed);
        for slot in [2, 5] {
            SLOT.store(slot, Relaxed);
            rt.event("player_spawn", 2);
        }
        if stage == "late_resolved_by_start" {
            TAKEOVER_PAWN.store(200, Relaxed);
        }
        let pre = rt.pending.len();
        assert_eq!(pre, 2);
        assert!(rt.players.identity(5).is_some());
        let birth = rt.players.identity(2).or_else(|| rt.players.pending_identity(2)).unwrap();
        assert!(rt.cleanup_complete_for_round_transition_except_pending_and_prestart_parameters_and_bombs() && rt.bombs.is_clean());
        assert!(rt.apply_pending(21).is_empty(), "the host has not confirmed the round reset yet");
        TAKEOVER_TICK.store(21, Relaxed);
        rt.event("round_start", 3);
        assert_eq!(rt.controller.current_mode().map(|m| m.id.as_str()), Some("ordinary"));
        assert_eq!(rt.controller.generation(), before);
        assert_eq!(rt.pending.len(), 2);
        assert_eq!(rt.players.identity(2).or_else(|| rt.players.pending_identity(2)), Some(birth));
        if stage == "slot_reused" {
            rt.forget_player(2);
            rt.connect(2);
        }
        let ready = rt.apply_pending(22);
        let slots = |actions: &[EngineAction]| {
            let mut slots = actions
                .iter()
                .map(|action| {
                    assert!(rt.action_valid(action));
                    let EngineAction::Loadout(task, player, _) = action else {
                        panic!("expected loadout")
                    };
                    if player.slot == 2 {
                        assert_eq!(rt.players.identity(2), Some(task.player));
                        assert!(task.player.same_connection(birth));
                    }
                    player.slot
                })
                .collect::<Vec<_>>();
            slots.sort_unstable();
            slots
        };
        assert_eq!(
            slots(&ready),
            if matches!(stage, "two_ready" | "late_resolved_by_start") {
                vec![2, 5]
            } else {
                vec![5]
            }
        );
        TAKEOVER_PAWN.store(200, Relaxed);
        let late = rt.apply_pending(23);
        assert_eq!(late.len(), usize::from(stage == "late_until_start"));
        if let [EngineAction::Loadout(task, player, _)] = late.as_slice() {
            assert!(rt.action_valid(&late[0]));
            assert_eq!(player.slot, 2);
            assert_eq!(rt.players.identity(2), Some(task.player));
            assert!(task.player.same_connection(birth));
        }
        assert!(rt.apply_pending(24).is_empty());
        rt.event("round_freeze_end", 4);
        assert_eq!(rt.controller.phase(), Phase::Running);
        test_future(&mut rt, stage, true);
    }
}
#[test]
fn mode_audit_missing_shared_probe_still_blocks_formal_modes() {
    let _l = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for speed in [true, false] {
        let (mut rt, _base) = composed_runtime(MODES);
        let mut caps = rt.faults.capabilities();
        caps.speed = speed;
        caps.bomb_tracking = !speed;
        rt.faults = crate::fault::Faults::new(caps);
        rt.publish_capabilities();
        test_future(&mut rt, "missing shared capability", false);
    }
}
