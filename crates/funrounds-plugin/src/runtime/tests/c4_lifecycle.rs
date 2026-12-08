// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;

static DEFUSE_RELEASE_ALLOWED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
static DEFUSE_CALLS: std::sync::Mutex<Vec<bool>> = std::sync::Mutex::new(Vec::new());
static PLANT_CALLS: std::sync::Mutex<Vec<bool>> = std::sync::Mutex::new(Vec::new());

unsafe extern "C" fn set_defuse_access(enabled: bool) -> bool {
    DEFUSE_CALLS.lock().unwrap().push(enabled);
    enabled || DEFUSE_RELEASE_ALLOWED.load(std::sync::atomic::Ordering::Relaxed)
}

unsafe extern "C" fn set_plant_blocked(blocked: bool) -> bool {
    PLANT_CALLS.lock().unwrap().push(blocked);
    true
}

#[test]
fn c4_policy_lifetimes_and_disable_recovery() {
    use crate::commands::Command;
    use funrounds_core::{Capabilities, Phase};
    use std::sync::atomic::Ordering::Relaxed;

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    let _base = install_deferred_equipment_imports();
    let _c4 = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetMaxClients = lifecycle_empty_clients;
            s2sdk::__s2sdk_GetEntSchema2 = lifecycle_entity_schema;
            s2sdk::__s2sdk_FindConVar = lifecycle_find_convar;
            imomoe_native_base::__imomoe_native_base_SetC4DefuseAccess = set_defuse_access;
            imomoe_native_base::__imomoe_native_base_SetC4PlantBlocked = set_plant_blocked;
        }
    };
    let mut runtime = running_chicken_runtime_with_capabilities(
        r#"{"modes":[{"id":"no-plant","enabled":true,"name":"No plant","description":"C4 policy lifetimes","rules":{"block_c4_plant":true}}]}"#,
        "no-plant",
        Capabilities {
            c4_defuse_access: true,
            block_c4_plant: true,
            bomb_tracking: true,
            health: true,
            armor: true,
            helmet: true,
            gravity: true,
            speed: true,
            ..Capabilities::default()
        },
    );
    runtime.players.clear();
    runtime.controllers.clear();
    runtime.prestarted_round = None;
    DEFUSE_RELEASE_ALLOWED.store(true, Relaxed);
    DEFUSE_CALLS.lock().unwrap().clear();
    PLANT_CALLS.lock().unwrap().clear();

    runtime.update();
    assert_eq!(*DEFUSE_CALLS.lock().unwrap(), [true]);
    assert_eq!(*PLANT_CALLS.lock().unwrap(), [true]);
    runtime.event("round_end", 0);
    assert_eq!(*DEFUSE_CALLS.lock().unwrap(), [true]);
    assert_eq!(*PLANT_CALLS.lock().unwrap(), [true, false]);

    DEFERRED_TEST_TICK.store(102, Relaxed);
    runtime.event("round_prestart", 0);
    let context = runtime.take_prestart_context().unwrap();
    runtime.finish_round_prestart(context);
    runtime.event("round_start", 0);
    assert_eq!(runtime.controller.phase(), Phase::Preparing);
    assert_eq!(runtime.controller.current_mode().unwrap().id, "no-plant");
    assert_eq!(*DEFUSE_CALLS.lock().unwrap(), [true]);
    assert_eq!(*PLANT_CALLS.lock().unwrap(), [true, false, true]);

    runtime.command(Command::Enable(false), -1).unwrap();
    assert_eq!(
        *DEFUSE_CALLS.lock().unwrap(),
        [true, false],
        "successful disable releases before returning"
    );
    assert_eq!(*PLANT_CALLS.lock().unwrap(), [true, false, true, false]);
    let status = runtime.command(Command::Status, -1).unwrap();
    assert!(status.contains("recovery=Ready") && status.contains("cleanup_pending=false"), "{status}");

    runtime.command(Command::Enable(true), -1).unwrap();
    runtime.update();
    assert_eq!(*DEFUSE_CALLS.lock().unwrap(), [true, false, true]);
    DEFUSE_RELEASE_ALLOWED.store(false, Relaxed);
    runtime.command(Command::Enable(false), -1).unwrap();
    assert_eq!(
        *DEFUSE_CALLS.lock().unwrap(),
        [true, false, true, false],
        "disable must attempt even a refused release"
    );
    let status = runtime.command(Command::Status, -1).unwrap();
    assert!(
        status.contains("recovery=Recovering") && status.contains("cleanup_pending=true"),
        "{status}"
    );

    runtime.update();
    assert_eq!(*DEFUSE_CALLS.lock().unwrap(), [true, false, true, false, false]);
    let status = runtime.command(Command::Status, -1).unwrap();
    assert!(
        status.contains("recovery=Recovering") && status.contains("cleanup_pending=true"),
        "{status}"
    );

    runtime.command(Command::Enable(true), -1).unwrap();
    let status = runtime.command(Command::Status, -1).unwrap();
    assert!(
        status.contains("recovery=Recovering") && status.contains("cleanup_pending=true"),
        "{status}"
    );

    DEFUSE_RELEASE_ALLOWED.store(true, Relaxed);
    runtime.update();
    assert_eq!(*DEFUSE_CALLS.lock().unwrap(), [true, false, true, false, false, false]);
    let status = runtime.command(Command::Status, -1).unwrap();
    assert!(status.contains("recovery=Ready") && status.contains("cleanup_pending=false"), "{status}");
}

#[test]
fn warmup_c4_assignment_waits_for_a_valid_t_player_without_changing_formal_timing() {
    use funrounds_core::{Capabilities, Phase};

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    let _reset = install_c4_assignment_imports();
    C4_ASSIGNMENT_TEST_T_PRESENT.store(false, std::sync::atomic::Ordering::Relaxed);

    let source = r#"{
    "modes": [
        {
            "id": "base",
            "enabled": true,
            "name": "Base",
            "description": "C4 assignment lifecycle",
            "rules": {
                "c4_count": 1
            }
        }
    ],
    "warmup": {
        "loadout": {
            "weapons": [
                "ak47",
                "glock",
                "hegrenade"
            ]
        },
        "rules": {
            "c4_count": 1
        }
    }
}"#;
    let capabilities = Capabilities {
        bomb_tracking: true,
        equipment: true,
        health: true,
        armor: true,
        gravity: true,
        speed: true,
        helmet: true,
        clear_weapons: true,
        give_weapons: true,
        give_knife: true,
        ammo: true,
        fast_switch: true,
        self_push: true,
        respawn: true,
        c4_assignment: true,
        ..Capabilities::default()
    };
    let mut runtime = running_chicken_runtime_with_capabilities(source, "base", capabilities);
    runtime.players.clear();
    runtime.controllers.clear();
    runtime.engine_actions.clear();

    // Formal rounds still close assignment at round start, even with no T present.
    runtime.queue_c4_assignment();
    assert_eq!(runtime.controller.phase(), Phase::Running);
    assert!(runtime.suicides.c4_assigned);

    runtime.controller.reset();
    assert!(runtime.controller.start_warmup());
    runtime.suicides.c4_assigned = false;
    runtime.engine_actions.clear();
    runtime.queue_c4_assignment();
    assert_eq!(runtime.controller.phase(), Phase::Warmup);
    assert!(!runtime.suicides.c4_assigned);
    assert!(!runtime.engine_actions.iter().any(|action| matches!(
        action,
        crate::runtime::EngineAction::Suicide(crate::runtime::suicide::Action::GrantC4(..))
    )));

    // Once a real T life is registered, the next assignment pass grants one C4.
    C4_ASSIGNMENT_TEST_T_PRESENT.store(true, std::sync::atomic::Ordering::Relaxed);
    runtime.players.connect(1);
    let identity = runtime.players.spawn(1, 2, 201).expect("joined T gets a current life");
    runtime.controllers.insert(1, 101);
    runtime.queue_c4_assignment();
    assert!(runtime.suicides.c4_assigned);
    assert_eq!(
            runtime
                .engine_actions
                .iter()
                .filter(|action| matches!(action, crate::runtime::EngineAction::Suicide(crate::runtime::suicide::Action::GrantC4(task, player)) if task.player == identity && player.slot == 1))
                .count(),
            1
        );

    runtime.engine_actions.clear();
    runtime.queue_c4_assignment();
    assert!(!runtime.engine_actions.iter().any(|action| matches!(
        action,
        crate::runtime::EngineAction::Suicide(crate::runtime::suicide::Action::GrantC4(..))
    )));
}

#[test]
fn warmup_deferred_grant_settles_after_runtime_update_without_gating_other_players() {
    use crate::runtime::EngineAction;
    use std::sync::atomic::Ordering;

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    let _reset = install_deferred_equipment_imports();

    let (mut runtime, saw_c4_action) = deferred_warmup_pair();
    assert!(saw_c4_action, "warmup C4 actions were part of the same update batch");
    assert_eq!(
        *DEFERRED_TEST_GIVE_NAMES.lock().unwrap(),
        vec![(2, "weapon_mp5sd".to_owned()), (3, "weapon_mp5sd".to_owned())],
        "canonical mp5sd loadout IDs reach GiveNamedItem as engine classnames"
    );
    assert!(
        runtime.suicides.c4_assigned,
        "the selected C4 recipient remains reserved until its deferred grant runs"
    );

    DEFERRED_TEST_INVENTORY_A.store(true, Ordering::Relaxed);
    DEFERRED_TEST_TICK.store(102, Ordering::Relaxed);
    DEFERRED_TEST_TIME.store(10.0f32.to_bits(), Ordering::Relaxed);
    let actions = runtime.update();
    for action in &actions {
        if let EngineAction::Suicide(suicide::Action::GrantC4(task, player)) = action {
            assert!(!runtime.action_valid(action), "the same-player C4 intent waits for its receipt");
            assert!(runtime.defer_pending_loadout_c4_grant(*task, *player));
        }
    }
    assert!(
        runtime.effects_ready,
        "equipment confirmation does not redefine global mechanism readiness"
    );
    assert_eq!(
        DEFERRED_TEST_HEALTH_WRITES_A.load(Ordering::Relaxed),
        0,
        "classic health decay must wait for this player's equipment receipt"
    );
    assert_eq!(DEFERRED_TEST_HEALTH_A.load(Ordering::Relaxed), 150);
    let settlement = actions
        .into_iter()
        .find(|action| matches!(action, EngineAction::SettleLoadout(..)))
        .expect("Runtime::update schedules the deferred loadout on a later tick");
    let EngineAction::SettleLoadout(_, _, handle) = &settlement else {
        unreachable!("filtered above")
    };
    let map_epoch = runtime.world_item_epoch();
    let mut effect = runtime
        .take_settle_loadout_effect(&settlement)
        .expect("later-tick action retains its exact player and loadout transaction");
    let result = effect.settle_pending_loadout(*handle, || runtime.action_valid(&settlement));
    assert!(result.is_ok(), "exact in-inventory readback should commit: {:?}", result.err());
    let _ = runtime.finish_equipment_effect(map_epoch, &settlement, effect, Ok(result));

    assert!(!runtime.effects[&2].has_pending_loadout());
    assert!(
        !runtime.effects[&3].has_pending_loadout(),
        "the same-update immediate grant remains committed"
    );
    assert_eq!(DEFERRED_TEST_HEALTH_A.load(Ordering::Relaxed), 100);
    assert!(DEFERRED_TEST_HEALTH_WRITES_A.load(Ordering::Relaxed) > 0);
    assert!(runtime.effects_ready);

    DEFERRED_TEST_TICK.store(103, Ordering::Relaxed);
    let actions = runtime.update();
    assert!(
        runtime.suicides.c4_assigned,
        "the selected assignment stays reserved through its continuation"
    );
    assert!(actions.iter().any(|action| {
        matches!(action, EngineAction::Suicide(suicide::Action::GrantC4(task, _)) if task.player.slot == 2) && runtime.action_valid(action)
    }));
}

#[test]
fn retiring_one_deferred_warmup_player_waits_for_delete_ack_without_clearing_other_effects() {
    use crate::effects::equipment::{Action, ActionResult};
    use crate::runtime::EngineAction;
    use std::sync::atomic::Ordering;

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    let _reset = install_deferred_equipment_imports();

    let (mut runtime, _) = deferred_warmup_pair();
    assert!(runtime.suicides.c4_assigned);
    assert!(
        runtime
            .engine_actions
            .iter()
            .any(|action| matches!(action, EngineAction::Suicide(suicide::Action::GrantC4(task, _)) if task.player.slot == 2))
    );
    DEFERRED_TEST_ALIVE_A.store(false, Ordering::Relaxed);
    DEFERRED_TEST_HEALTH_A.store(0, Ordering::Relaxed);
    runtime.event("player_death", 0);
    assert!(
        !runtime.suicides.c4_assigned,
        "death cancels the deferred recipient and reopens C4 assignment"
    );
    assert!(
        !runtime
            .engine_actions
            .iter()
            .any(|action| matches!(action, EngineAction::Suicide(suicide::Action::GrantC4(task, _)) if task.player.slot == 2))
    );
    assert!(!runtime.effects.contains_key(&2));
    assert!(runtime.effects.contains_key(&3), "the other player's committed effect remains active");
    assert_eq!(
        runtime.retired_effects.len(),
        1,
        "the unconfirmed item remains owned until native deletion ack"
    );

    DEFERRED_TEST_TICK.store(102, Ordering::Relaxed);
    let actions = runtime.update();
    assert!(runtime.effects_ready);
    assert!(
        runtime.effects.contains_key(&3),
        "per-player cancellation does not trigger round-wide cleanup"
    );
    let remove = actions
        .into_iter()
        .find_map(|action| match action {
            EngineAction::Equipment(action @ Action::Remove { handle: 302, .. }) => Some(action),
            _ => None,
        })
        .expect("deferred handle removal is handed to the engine");

    // The engine may reuse the same full pawn for the next life before deleting the old grant.
    DEFERRED_TEST_ALIVE_A.store(true, Ordering::Relaxed);
    DEFERRED_TEST_HEALTH_A.store(100, Ordering::Relaxed);
    runtime.event("player_spawn", 0);
    DEFERRED_TEST_TICK.store(103, Ordering::Relaxed);
    let loadout = runtime
        .apply_pending(103)
        .into_iter()
        .find(|action| matches!(action, EngineAction::Loadout(task, _, _) if task.player.slot == 2))
        .expect("the new life requests a loadout");
    assert!(runtime.take_equipment_effect(&loadout).unwrap().is_none());
    assert!(
        runtime
            .engine_actions
            .iter()
            .any(|action| matches!(action, EngineAction::Loadout(task, _, _) if task.player.slot == 2))
    );

    runtime.finish_equipment_action(remove, ActionResult::Removed(true));

    assert!(
        runtime.retired_effects.is_empty(),
        "delete acknowledgement completes retired receipt cleanup"
    );
    assert!(
        runtime.effects.contains_key(&3),
        "delete acknowledgement still leaves the other player's effect intact"
    );
    assert!(runtime.effects_ready);
}
