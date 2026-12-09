// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use crate::{commands::Command, fault::Fault, logging};
use funrounds_core::{Capabilities, LogLevel, LoggingConfig, Phase};
use std::sync::{Mutex, atomic::Ordering::Relaxed};

static LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());

unsafe extern "C" fn capture_log(text: &plugify::Str) {
    LOG.lock().unwrap().push(text.to_string());
}

#[test]
fn mode_is_logged_once_at_actual_start_and_player_repeats_are_summarized_at_round_end() {
    let _sdk = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    let _base = install_deferred_equipment_imports();
    let _logging = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetMaxClients = lifecycle_empty_clients;
            s2sdk::__s2sdk_GetEntSchema2 = lifecycle_entity_schema;
            s2sdk::__s2sdk_FindConVar = lifecycle_find_convar;
            s2sdk::__s2sdk_PrintToServer = capture_log;
        }
    };
    LOG.lock().unwrap().clear();
    let caps = Capabilities {
        bomb_tracking: true,
        health: true,
        armor: true,
        helmet: true,
        gravity: true,
        speed: true,
        ..Capabilities::default()
    };
    let mut runtime = running_chicken_runtime_with_capabilities(
        r#"{"modes":[{"id":"baseline","enabled":true,"name":"Public mode","description":"Default rules"}]}"#,
        "baseline",
        caps,
    );
    runtime.players.clear();
    runtime.controllers.clear();
    runtime.prestarted_round = None;
    logging::configure(LoggingConfig {
        console_level: LogLevel::Info,
        ..LoggingConfig::default()
    });

    DEFERRED_TEST_TICK.store(110, Relaxed);
    runtime.event("round_prestart", 0);
    let context = runtime.take_prestart_context().unwrap();
    runtime.finish_round_prestart(context);
    logging::poll();
    assert!(!LOG.lock().unwrap().iter().any(|line| line.contains("event=round_started")));

    DEFERRED_TEST_TICK.store(111, Relaxed);
    runtime.event("round_start", 0);
    runtime.event("round_start", 0);
    assert_eq!(runtime.controller.phase(), Phase::Preparing);
    assert!(!LOG.lock().unwrap().iter().any(|line| line.contains("event=round_started")));
    runtime.players.connect(2);
    runtime.players.connect(3);
    let fail = |slot, handle| {
        Fault::operation_for_slot("grenade_refill", slot, format!("Item grant returned an unusable handle={handle}")).with_reason("unusable_handle")
    };
    runtime.handle_fault(fail(2, 10));
    runtime.handle_fault(fail(2, 11));
    runtime.handle_fault(fail(3, 12));
    assert_eq!(runtime.controller.current_mode().unwrap().id, "baseline");

    logging::poll();
    let lines = LOG.lock().unwrap();
    let starts: Vec<_> = lines.iter().filter(|line| line.contains("event=round_started")).collect();
    assert_eq!(starts.len(), 1);
    assert!(starts[0].contains(r#"round=1 event=round_started mode_id=baseline mode_name="Public mode""#));
    let warnings: Vec<_> = lines.iter().filter(|line| line.contains("event=operation_failed")).collect();
    assert_eq!(warnings.len(), 2);
    assert!(warnings[0].contains("slot=2") && warnings[0].contains("round=1"));
    assert!(warnings[1].contains("slot=3") && warnings[1].contains("round=1"));
    assert!(!lines.iter().any(|line| line.contains("event=operation_failures_summary")));
    drop(lines);
    runtime.event("round_end", 0);
    logging::poll();

    let lines = LOG.lock().unwrap();
    let summaries: Vec<_> = lines.iter().filter(|line| line.contains("event=operation_failures_summary")).collect();
    assert_eq!(summaries.len(), 1);
    assert!(summaries[0].contains("round=1") && summaries[0].contains("occurrences=2") && summaries[0].contains("slot=2"));
    assert_eq!(runtime.faults.operation_warning_count(), 0);
    drop(lines);

    runtime.command(Command::Enable(false), -1).unwrap();
    DEFERRED_TEST_TICK.store(120, Relaxed);
    runtime.event("round_start", 0);
    logging::poll();
    assert!(
        LOG.lock()
            .unwrap()
            .iter()
            .any(|line| { line.contains("[INFO]") && line.contains("round=2 event=ordinary_round mode_id=ordinary reason=disabled") })
    );

    runtime.event("round_end", 0);
    runtime.command(Command::Enable(true), -1).unwrap();
    let unavailable = super::parse_test_config(
        r#"{"modes":[{"id":"site-a","enabled":true,"name":"Football","description":"A site required","abilities":{"football":{"auto":"a"}}}]}"#,
    )
    .unwrap();
    runtime.controller.queue_config(unavailable);
    runtime.pending_texts = Some(runtime.texts.clone());
    DEFERRED_TEST_TICK.store(130, Relaxed);
    runtime.event("round_prestart", 0);
    let context = runtime.take_prestart_context().unwrap();
    runtime.finish_round_prestart(context);
    assert!(runtime.controller.current_mode().is_none());

    // Readiness can appear after prestart. It did not make this round selectable.
    let mut now_ready = caps;
    now_ready.football = true;
    runtime.controller.set_capabilities(now_ready);
    runtime.controller.set_map_name("de_pitch");
    runtime.controller.set_football_sites([true, false, false]);
    let config = runtime.controller.config().unwrap();
    assert!(matches!(
        runtime.controller.mode_eligibility(&config.modes[0], config),
        funrounds_core::v2::ModeEligibility::Eligible
    ));
    DEFERRED_TEST_TICK.store(131, Relaxed);
    runtime.event("round_start", 0);
    logging::poll();
    assert!(LOG.lock().unwrap().iter().any(|line| {
        line.contains("[WARN]") && line.contains("round=3 event=ordinary_round mode_id=ordinary reason=no_eligible_modes excluded=site-a:[")
    }));
    assert!(runtime.controller.enabled());
    assert!(runtime.controller.current_mode().is_none());
}

#[test]
fn selected_mode_that_cannot_activate_reports_one_ordinary_round_with_the_cause() {
    unsafe extern "C" fn find(name: &plugify::Str) -> u64 {
        u64::from(name.as_str() == "weapon_accuracy_nospread")
    }
    unsafe extern "C" fn read(_: u64) -> plugify::Str {
        plugify::Str::from_str("0")
    }
    unsafe extern "C" fn refuse(_: u64, _: &plugify::Str, _: bool, _: bool) {}

    let _sdk = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    let _base = install_deferred_equipment_imports();
    let _logging = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetMaxClients = lifecycle_empty_clients;
            s2sdk::__s2sdk_GetEntSchema2 = lifecycle_entity_schema;
            s2sdk::__s2sdk_FindConVar = find;
            s2sdk::__s2sdk_GetConVarValue = read;
            s2sdk::__s2sdk_SetConVarValue = refuse;
            s2sdk::__s2sdk_PrintToServer = capture_log;
        }
    };
    LOG.lock().unwrap().clear();
    let mut runtime = running_chicken_runtime_with_capabilities(
        r#"{"modes":[{"id":"no-spread","enabled":true,"name":"No Spread","description":"No spread",
            "combat":{"recoil":{"no_spread":true}}}]}"#,
        "no-spread",
        Capabilities {
            bomb_tracking: true,
            health: true,
            armor: true,
            helmet: true,
            gravity: true,
            speed: true,
            no_spread: true,
            ..Capabilities::default()
        },
    );
    runtime.players.clear();
    runtime.controllers.clear();
    runtime.prestarted_round = None;
    DEFERRED_TEST_TICK.store(110, Relaxed);
    runtime.event("round_prestart", 0);
    let context = runtime.take_prestart_context().unwrap();
    runtime.finish_round_prestart(context);
    assert_eq!(runtime.controller.current_mode().unwrap().id, "no-spread");

    DEFERRED_TEST_TICK.store(111, Relaxed);
    runtime.event("round_start", 0);
    runtime.event("round_start", 0);
    assert!(runtime.controller.current_mode().is_none());
    assert!(!runtime.controller.capabilities().no_spread);
    logging::poll();

    let lines = LOG.lock().unwrap();
    assert!(!lines.iter().any(|line| line.contains("event=round_started")));
    assert!(lines.iter().any(|line| {
        line.contains("[ERROR]")
            && line.contains("round=1 event=runtime_fault")
            && line.contains("weapon_accuracy_nospread write verification failed")
    }));
    let outcomes: Vec<_> = lines.iter().filter(|line| line.contains("event=ordinary_round")).collect();
    assert_eq!(outcomes.len(), 1);
    assert!(outcomes[0].contains("round=1 event=ordinary_round mode_id=ordinary reason=activation_failed"));
    assert!(outcomes[0].contains("selected_mode_id=no-spread"));
    assert!(outcomes[0].contains("weapon_accuracy_nospread write verification failed"));
}
