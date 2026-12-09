// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use crate::{commands::Command, s2sdk};
use funrounds_core::Capabilities;
use std::sync::{
    Mutex,
    atomic::{AtomicUsize, Ordering},
};

const PLAIN_HEALTHSHOT: &str = r#"{
    "schema_version":2,
    "defaults":{"base":{"mechanisms":{"healthshot":{"heal_base_fraction":0.5,"cap_base_multiple":5}}}},
    "modes": [{"id": "plain", "enabled": true, "name": "Plain", "description": "Healthshot fault isolation"}]
}"#;

static LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());

unsafe extern "C" fn capture_log(message: &plugify::Str) {
    LOG.lock().unwrap().push(message.to_string());
}

fn status(runtime: &mut Runtime, expected: Capabilities) -> String {
    let command = Command::Status;
    let reply = runtime.command(command, -1).unwrap();
    assert!(reply.contains("phase=Running current=plain"), "{reply}");
    assert_eq!(
        reply.lines().find(|line| line.starts_with("capabilities=")).unwrap(),
        format!("capabilities={}", super::super::format_capabilities(expected))
    );
    reply
}

#[test]
fn two_healthshot_users_both_receive_their_heals() {
    unsafe extern "C" fn classname(handle: i32) -> plugify::Str {
        if matches!(handle, 302 | 303) {
            plugify::Str::from_str("weapon_healthshot")
        } else {
            unsafe { deferred_test_class(handle) }
        }
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    let _equipment = install_deferred_equipment_imports();
    let _healthshot = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetEntityClassname = classname;
        }
    };
    DEFERRED_TEST_HEALTH_A.store(100, Ordering::Relaxed);
    DEFERRED_TEST_HEALTH_B.store(100, Ordering::Relaxed);
    DEFERRED_TEST_HEALTH_WRITES_A.store(0, Ordering::Relaxed);
    DEFERRED_TEST_HEALTH_WRITES_B.store(0, Ordering::Relaxed);
    DEFERRED_TEST_INVENTORY_A.store(true, Ordering::Relaxed);
    DEFERRED_TEST_INVENTORY_B.store(true, Ordering::Relaxed);
    let mut runtime = running_chicken_runtime(PLAIN_HEALTHSHOT, "plain");
    runtime.healthshot = healthshot::State::active_fixture();
    runtime.players.spawn(2, 2, 202).unwrap();
    runtime.players.connect(3);
    runtime.players.spawn(3, 2, 203).unwrap();
    runtime.controllers.insert(3, 103);
    let expected = runtime.controller.capabilities();
    let round = runtime.controller.generation();
    for slot in [2, 3] {
        let player = LivePlayer::resolve(slot).unwrap();
        let task = runtime.combat_task(player).unwrap();
        capture_test_life(&mut runtime, slot);
        runtime.chickens.observe_life(task, 100);
        runtime.queue_healthshot_use(player.pawn_handle, 300 + slot);
    }
    let actions = std::mem::take(&mut runtime.engine_actions);
    assert_eq!(actions.len(), 2);

    let prior_active = crate::ACTIVE.swap(true, Ordering::AcqRel);
    let prior_panic_pending = crate::PANIC_PENDING.swap(false, Ordering::AcqRel);
    *crate::RUNTIME.lock().unwrap() = Some(runtime);
    let result = actions.into_iter().try_for_each(|action| {
        let EngineAction::Healthshot(action) = action else { unreachable!() };
        healthshot::execute(action)
    });
    let mut runtime = crate::RUNTIME.lock().unwrap().take().unwrap();
    crate::PANIC_PENDING.store(prior_panic_pending, Ordering::Release);
    crate::ACTIVE.store(prior_active, Ordering::Release);

    result.unwrap();
    assert_eq!(s2sdk::GetClientHealth(2), 150);
    assert_eq!(DEFERRED_TEST_HEALTH_WRITES_A.load(Ordering::Relaxed), 1);
    assert!(runtime.engine_actions.is_empty());
    assert_eq!(s2sdk::GetClientHealth(3), 150);
    assert_eq!(DEFERRED_TEST_HEALTH_WRITES_B.load(Ordering::Relaxed), 1);
    assert_eq!(runtime.controller.generation(), round);
    assert!(runtime.healthshot_active());
    assert_eq!(runtime.faults.capabilities(), expected);
    let reply = status(&mut runtime, expected);
    assert!(reply.contains("recovery=Ready"));
    assert!(
        !reply.contains("operation_warnings="),
        "fr_status omits the warning count when it is zero"
    );
}

#[test]
fn healthshot_registration_failure_is_visible_in_status_before_update() {
    use crate::imomoe_native_base as native;

    unsafe extern "C" fn supported() -> bool {
        true
    }
    unsafe extern "C" fn reject(_: native::HealthshotCanUseCallback, _: native::HealthshotEffectCallback) -> bool {
        false
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    let _equipment = install_deferred_equipment_imports();
    let _registration = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_FindConVar = takeover_find_convar;
            s2sdk::__s2sdk_GetConVarValue = takeover_get_convar;
            s2sdk::__s2sdk_SetConVarValue = takeover_set_convar;
            imomoe_native_base::__imomoe_native_base_HasHealthshotSupport = supported;
            imomoe_native_base::__imomoe_native_base_HookHealthshot = reject;
            imomoe_native_base::__imomoe_native_base_UnhookHealthshot = reject;
        }
    };
    let runtime = running_chicken_runtime(PLAIN_HEALTHSHOT, "plain");
    let mut expected = runtime.controller.capabilities();
    let round = runtime.controller.generation();
    let prior_hooked = crate::HEALTHSHOT_HOOKED.load(Ordering::Acquire);
    *crate::RUNTIME.lock().unwrap() = Some(runtime);
    crate::sync_interaction_hooks();
    let mut runtime = crate::RUNTIME.lock().unwrap().take().unwrap();
    crate::HEALTHSHOT_HOOKED.store(prior_hooked, Ordering::Release);

    expected.healthshot = false;
    assert!(!runtime.healthshot_active());
    assert_eq!(runtime.faults.capabilities(), expected);
    assert_eq!(runtime.controller.generation(), round);
    let reply = status(&mut runtime, expected);
    assert!(reply.contains("recovery=Ready"));
    assert!(reply.contains("registration failed"));
}

#[test]
fn healthshot_parameter_failure_preserves_active_round_and_retries_restore() {
    static RESTORE_WRITES: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "C" fn fail_allow_at_full(handle: u64, value: &plugify::Str, replicate: bool, notify: bool) {
        if handle == 2 && value.as_str() == "100" {
            RESTORE_WRITES.fetch_add(1, Ordering::Relaxed);
        }
        if handle != 3 {
            unsafe { takeover_set_convar(handle, value, replicate, notify) };
        }
    }

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    LOG.lock().unwrap().clear();
    RESTORE_WRITES.store(0, Ordering::Relaxed);
    TAKEOVER_HEALTHSHOT_HEALTH.store(100.0f32.to_bits(), Ordering::Relaxed);
    TAKEOVER_HEALTHSHOT_ALLOW_AT_FULL.store(0, Ordering::Relaxed);
    TAKEOVER_FAIL_HEALTHSHOT_HEALTH_RESTORE.store(true, Ordering::Relaxed);
    let _parameters = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_FindConVar = takeover_find_convar;
            s2sdk::__s2sdk_GetConVarValue = takeover_get_convar;
            s2sdk::__s2sdk_SetConVarValue = fail_allow_at_full;
            s2sdk::__s2sdk_PrintToServer = capture_log;
        }
    };
    let mut runtime = running_chicken_runtime(PLAIN_HEALTHSHOT, "plain");
    let mut expected = runtime.controller.capabilities();
    expected.healthshot = false;
    let round = runtime.controller.generation();
    runtime.healthshot_hook_ready();
    runtime.update_healthshot();

    assert!(!runtime.healthshot_active());
    assert_eq!(runtime.faults.capabilities(), expected);
    assert_eq!(runtime.faults.recovery, crate::fault::Recovery::Ready);
    assert_eq!(runtime.controller.generation(), round);
    assert!(!runtime.healthshot.settled(false));
    assert_eq!(f32::from_bits(TAKEOVER_HEALTHSHOT_HEALTH.load(Ordering::Relaxed)), 0.0);
    let reply = status(&mut runtime, expected);
    assert!(reply.contains(r#"healthshot_allow_use_at_full write verification failed: requested "1", got "0""#));

    for _ in 0..8 {
        runtime.update_healthshot();
    }
    assert_eq!(RESTORE_WRITES.load(Ordering::Relaxed), 9, "initial rollback plus one attempt per update");
    assert!(!runtime.healthshot.settled(false));
    assert_eq!(f32::from_bits(TAKEOVER_HEALTHSHOT_HEALTH.load(Ordering::Relaxed)), 0.0);
    crate::logging::poll();
    {
        let entries = LOG.lock().unwrap();
        let reasons: Vec<_> = entries
            .iter()
            .filter_map(|line| {
                line.split_once("event=capability_unavailable capability=healthshot reason=")
                    .map(|(_, reason)| reason)
            })
            .collect();
        assert_eq!(reasons.len(), 2, "report each distinct error once: {reasons:?}");
        assert!(reasons[0].starts_with(r#"healthshot_allow_use_at_full write verification failed: requested "1", got "0""#));
        assert_eq!(reasons[1], "ConVar restoration failed: healthshot_health");
    }

    TAKEOVER_FAIL_HEALTHSHOT_HEALTH_RESTORE.store(false, Ordering::Relaxed);
    runtime.update_healthshot();
    assert_eq!(RESTORE_WRITES.load(Ordering::Relaxed), 10);
    assert!(runtime.healthshot.settled(false));
    assert_eq!(f32::from_bits(TAKEOVER_HEALTHSHOT_HEALTH.load(Ordering::Relaxed)), 100.0);
    assert_eq!(TAKEOVER_HEALTHSHOT_ALLOW_AT_FULL.load(Ordering::Relaxed), 0);
    assert_eq!(runtime.controller.generation(), round);
    assert!(!runtime.healthshot_active());
    assert!(status(&mut runtime, expected).contains("recovery=Ready"));
}

#[test]
fn forced_round_prestart_from_healthshot_mode_selects_queued_mode_immediately() {
    use funrounds_core::Phase;

    const MODES: &str = r#"{
        "schema_version": 2,
        "modes": [
            {
                "id": "hs_mode",
                "enabled": true,
                "name": "Healthshot",
                "description": "Active healthshot round",
                "base": {"mechanisms": {"healthshot": {"heal_base_fraction": 0.5, "cap_base_multiple": 5}}}
            },
            {
                "id": "plain_mode",
                "enabled": true,
                "name": "Plain",
                "description": "Plain follow-up round"
            }
        ]
    }"#;

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    TAKEOVER_TICK.store(100, Ordering::Relaxed);
    TAKEOVER_HEALTHSHOT_HEALTH.store(100.0f32.to_bits(), Ordering::Relaxed);
    TAKEOVER_HEALTHSHOT_ALLOW_AT_FULL.store(0, Ordering::Relaxed);
    TAKEOVER_FAIL_HEALTHSHOT_HEALTH_RESTORE.store(false, Ordering::Relaxed);
    unsafe { install_takeover_imports() };
    let _takeover_cleanup = RestoreImports(|| unsafe { clear_takeover_imports() });
    let _parameters = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_FindConVar = takeover_find_convar;
            s2sdk::__s2sdk_GetConVarValue = takeover_get_convar;
            s2sdk::__s2sdk_SetConVarValue = takeover_set_convar;
        }
    };

    let mut runtime = running_chicken_runtime(MODES, "hs_mode");
    runtime.players.clear();
    runtime.controllers.clear();
    runtime.prestarted_round = None;
    runtime.healthshot_hook_ready();
    runtime.update_healthshot();
    assert!(runtime.healthshot.settled(true));
    assert_eq!(f32::from_bits(TAKEOVER_HEALTHSHOT_HEALTH.load(Ordering::Relaxed)), 0.0);
    assert_eq!(TAKEOVER_HEALTHSHOT_ALLOW_AT_FULL.load(Ordering::Relaxed), 1);

    runtime
        .command(Command::Next(funrounds_core::NextMode::Id("plain_mode".into())), -1)
        .unwrap();
    TAKEOVER_TICK.store(101, Ordering::Relaxed);
    // Forced restarts omit round_end, so cleanup_before_new_round and prestart selection share one event.
    runtime.event("round_prestart", 0);
    let context = runtime.take_prestart_context().expect("round_prestart captures selection context");
    runtime.finish_round_prestart(context);

    assert_eq!(runtime.controller.phase(), Phase::Preparing);
    assert_eq!(runtime.controller.current_mode().map(|mode| mode.id.as_str()), Some("plain_mode"));
    assert!(runtime.healthshot.settled(false));
    assert_eq!(f32::from_bits(TAKEOVER_HEALTHSHOT_HEALTH.load(Ordering::Relaxed)), 100.0);
    assert_eq!(TAKEOVER_HEALTHSHOT_ALLOW_AT_FULL.load(Ordering::Relaxed), 0);
}

#[test]
fn help_rows_filter_healthshot_by_current_round_demand() {
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    TAKEOVER_TICK.store(100, Ordering::Relaxed);
    TAKEOVER_HEALTHSHOT_HEALTH.store(100.0f32.to_bits(), Ordering::Relaxed);
    TAKEOVER_HEALTHSHOT_ALLOW_AT_FULL.store(0, Ordering::Relaxed);
    TAKEOVER_FAIL_HEALTHSHOT_HEALTH_RESTORE.store(false, Ordering::Relaxed);
    unsafe { install_takeover_imports() };
    let _takeover_cleanup = RestoreImports(|| unsafe { clear_takeover_imports() });
    let _parameters = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_FindConVar = takeover_find_convar;
            s2sdk::__s2sdk_GetConVarValue = takeover_get_convar;
            s2sdk::__s2sdk_SetConVarValue = takeover_set_convar;
        }
    };

    const MODES: &str = r#"{
        "schema_version": 2,
        "modes": [
            {
                "id": "hs_mode",
                "enabled": true,
                "name": "Healthshot",
                "description": "Active healthshot round",
                "base": {"mechanisms": {"healthshot": {"heal_base_fraction": 0.5, "cap_base_multiple": 5}}}
            },
            {
                "id": "plain_mode",
                "enabled": true,
                "name": "Plain",
                "description": "Plain follow-up round"
            }
        ]
    }"#;

    let mut runtime = running_chicken_runtime(MODES, "hs_mode");
    runtime.texts = funrounds_core::TextBundle::embedded("en").unwrap();
    runtime.healthshot_hook_ready();
    runtime.update_healthshot();
    let hs_help = runtime.menu_snapshot(2, None, false, false).help_rows;
    assert!(hs_help.iter().any(|row| row.contains("!healthshot")), "{hs_help:?}");

    runtime
        .command(Command::Next(funrounds_core::NextMode::Id("plain_mode".into())), -1)
        .unwrap();
    TAKEOVER_TICK.store(101, Ordering::Relaxed);
    runtime.event("round_prestart", 0);
    let context = runtime.take_prestart_context().expect("round_prestart captures selection context");
    runtime.finish_round_prestart(context);

    let plain_help = runtime.menu_snapshot(2, None, false, false).help_rows;
    assert!(!plain_help.iter().any(|row| row.contains("!healthshot")), "{plain_help:?}");
}
