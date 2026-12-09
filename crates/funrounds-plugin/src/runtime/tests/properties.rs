// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;

#[test]
fn weapon_inventory_reads_follow_pickups_and_frames_not_combat_traffic() {
    use funrounds_core::v2::{DrawValue, WorldScaleV2};
    use std::sync::atomic::Ordering;

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_SECOND_PAWN.store(500, Ordering::Relaxed);
    TAKEOVER_TICK.store(1, Ordering::Relaxed);
    TAKEOVER_WEAPON_SERVICES.store(400, Ordering::Relaxed);
    DROP_IN_INVENTORY.store(true, Ordering::Relaxed);
    DROP_OWNER.store(200, Ordering::Relaxed);
    DROP_SCALE.store(1.25f32.to_bits(), Ordering::Relaxed);
    DROP_WEAPON_READS.store(0, Ordering::Relaxed);
    unsafe {
        install_takeover_imports();
        crate::s2sdk::__s2sdk_GetClientTeam = Some(takeover_team);
        crate::s2sdk::__s2sdk_GetClientWeapons = Some(drop_test_weapons);
        crate::s2sdk::__s2sdk_GetEventPlayerSlot = Some(composed_event_slot);
        crate::s2sdk::__s2sdk_GetEventString = Some(drop_test_event_string);
        crate::s2sdk::__s2sdk_GetEntityOwner = Some(drop_test_owner);
        crate::s2sdk::__s2sdk_GetEntityModelScale = Some(drop_test_scale);
        crate::s2sdk::__s2sdk_SetEntityModelScale = Some(drop_test_set_scale);
    }
    let mut runtime = running_chicken_runtime(include_str!("../../../../../tests/fixtures/configs/minimal.jsonc"), "synthetic");
    assert!(runtime.players.connect(5));
    assert!(runtime.players.spawn(5, 1, 500).is_some());
    runtime.controllers.insert(5, 105);
    runtime.public_properties.configure_world_scale(&WorldScaleV2 {
        dropped_weapon: Some(DrawValue::Fixed(0.75)),
        ..WorldScaleV2::default()
    });
    let frame = |runtime: &mut Runtime| {
        runtime.public_properties.update(
            runtime.controller.enabled(),
            &runtime.players,
            runtime.controller.generation(),
            &mut runtime.rng,
        );
        DROP_WEAPON_READS.swap(0, Ordering::Relaxed)
    };
    let first_frame = frame(&mut runtime);
    for name in ["weapon_fire", "player_blind", "weapon_fire"] {
        runtime.event(name, 0);
    }
    let combat_reads = DROP_WEAPON_READS.swap(0, Ordering::Relaxed);

    DROP_IN_INVENTORY.store(false, Ordering::Relaxed);
    DROP_OWNER.store(-1, Ordering::Relaxed);
    let drop_frame = frame(&mut runtime);
    assert_eq!(f32::from_bits(DROP_SCALE.load(Ordering::Relaxed)), 0.75);
    DROP_IN_INVENTORY.store(true, Ordering::Relaxed);
    DROP_OWNER.store(200, Ordering::Relaxed);
    runtime.event("item_pickup", 0);
    let pickup_reads = DROP_WEAPON_READS.swap(0, Ordering::Relaxed);
    assert_eq!(f32::from_bits(DROP_SCALE.load(Ordering::Relaxed)), 1.25);

    // Drop the just-picked weapon before another frame can observe it held.
    DROP_IN_INVENTORY.store(false, Ordering::Relaxed);
    DROP_OWNER.store(-1, Ordering::Relaxed);
    frame(&mut runtime);
    assert_eq!(f32::from_bits(DROP_SCALE.load(Ordering::Relaxed)), 0.75);

    runtime.public_properties.configure_world_scale(&WorldScaleV2 {
        dropped_weapon: None,
        ..WorldScaleV2::default()
    });
    assert_eq!(f32::from_bits(DROP_SCALE.load(Ordering::Relaxed)), 1.25);
    runtime.public_properties.seed_model_scale(501, 1.0, 0.8);
    runtime.event("player_blind", 0);
    let disabled_reads = frame(&mut runtime);
    assert_eq!(
        runtime.public_properties.model_scale_snapshot(501),
        None,
        "deleted chicken is still pruned"
    );

    unsafe {
        clear_takeover_imports();
        crate::s2sdk::__s2sdk_GetEventPlayerSlot = None;
        crate::s2sdk::__s2sdk_GetEventString = None;
        crate::s2sdk::__s2sdk_GetEntityModelScale = None;
        crate::s2sdk::__s2sdk_SetEntityModelScale = None;
    }
    TAKEOVER_SECOND_PAWN.store(0, Ordering::Relaxed);
    TAKEOVER_WEAPON_SERVICES.store(0, Ordering::Relaxed);
    assert_eq!([first_frame, combat_reads, drop_frame, pickup_reads, disabled_reads], [2, 0, 2, 1, 0]);
}

#[test]
fn inventory_reconciliation_scales_world_drops_and_restores_pickups_without_a_drop_event() {
    use std::sync::atomic::Ordering;
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_HEALTHSHOT_WEAPON.store(-1, Ordering::Relaxed);
    TAKEOVER_WEAPON_SERVICES.store(0, Ordering::Relaxed);
    DROP_IN_INVENTORY.store(true, Ordering::Relaxed);
    DROP_OWNER.store(200, Ordering::Relaxed);
    DROP_SCALE.store(1.25f32.to_bits(), Ordering::Relaxed);
    DROP_WEAPON_READS.store(0, Ordering::Relaxed);
    DROP_CLASSNAME_READS.store(0, Ordering::Relaxed);
    unsafe {
        install_takeover_imports();
        crate::s2sdk::__s2sdk_GetEntityClassname = Some(drop_test_classname);
        crate::s2sdk::__s2sdk_GetClientWeapons = Some(drop_test_weapons);
        crate::s2sdk::__s2sdk_GetEntityOwner = Some(drop_test_owner);
        crate::s2sdk::__s2sdk_GetEntityModelScale = Some(drop_test_scale);
        crate::s2sdk::__s2sdk_SetEntityModelScale = Some(drop_test_set_scale);
    }
    let mut runtime = running_chicken_runtime(
        r#"{
    "modes": [
        {
            "id": "drop-test",
            "enabled": true,
            "name": "Drop",
            "description": "Drop"
        }
    ]
}"#,
        "drop-test",
    );
    runtime.public_properties.configure_world_scale(&funrounds_core::v2::WorldScaleV2 {
        dropped_weapon: Some(funrounds_core::v2::DrawValue::Fixed(1.5)),
        ..Default::default()
    });

    // No model-scale import means there is no world-drop scaling to track.
    {
        struct RestoreScaleImports;
        impl Drop for RestoreScaleImports {
            fn drop(&mut self) {
                unsafe {
                    crate::s2sdk::__s2sdk_GetEntityModelScale = Some(drop_test_scale);
                    crate::s2sdk::__s2sdk_SetEntityModelScale = Some(drop_test_set_scale);
                }
            }
        }
        let _restore = RestoreScaleImports;
        unsafe {
            crate::s2sdk::__s2sdk_GetEntityModelScale = None;
            crate::s2sdk::__s2sdk_SetEntityModelScale = None;
        }
        runtime.public_properties.refresh_inventory(
            runtime.controller.enabled(),
            &runtime.players,
            runtime.controller.generation(),
            &mut runtime.rng,
        );
        assert_eq!(DROP_WEAPON_READS.load(Ordering::Relaxed), 0);
        assert!(runtime.public_properties.inventory_snapshot(2).is_none());
    }

    // Disabling FunRounds stops drop observation; scale recovery is independent.
    runtime.controller.set_enabled(false);
    runtime.public_properties.refresh_inventory(
        runtime.controller.enabled(),
        &runtime.players,
        runtime.controller.generation(),
        &mut runtime.rng,
    );
    assert_eq!(DROP_WEAPON_READS.load(Ordering::Relaxed), 0);
    runtime.controller.set_enabled(true);

    // The client is present, but its current pawn has not received weapon
    // services yet. Repeated readiness scans and item_pickup must not ask
    // the SDK for an inventory it cannot read.
    for _ in 0..3 {
        runtime.public_properties.refresh_inventory(
            runtime.controller.enabled(),
            &runtime.players,
            runtime.controller.generation(),
            &mut runtime.rng,
        );
    }
    runtime.public_properties.observe_weapon_event(
        2,
        runtime.controller.enabled(),
        &runtime.players,
        runtime.controller.generation(),
        &mut runtime.rng,
    );
    assert_eq!(DROP_WEAPON_READS.load(Ordering::Relaxed), 0);
    assert!(!runtime.public_properties.inventory_snapshot(2).is_some());

    TAKEOVER_WEAPON_SERVICES.store(400, Ordering::Relaxed);
    DROP_IN_INVENTORY.store(false, Ordering::Relaxed);
    runtime.public_properties.refresh_inventory(
        runtime.controller.enabled(),
        &runtime.players,
        runtime.controller.generation(),
        &mut runtime.rng,
    );
    assert!(
        runtime.public_properties.inventory_snapshot(2).unwrap().1.is_empty(),
        "a ready empty inventory is a real observation"
    );
    assert_eq!(DROP_WEAPON_READS.load(Ordering::Relaxed), 1);

    DROP_IN_INVENTORY.store(true, Ordering::Relaxed);
    runtime.public_properties.refresh_inventory(
        runtime.controller.enabled(),
        &runtime.players,
        runtime.controller.generation(),
        &mut runtime.rng,
    );
    assert!(runtime.public_properties.is_restored());
    assert!(runtime.public_properties.inventory_snapshot(2).unwrap().1.contains_key(&123));

    // Death observers still use resolve_present; service readiness, not
    // alive state, determines whether their inventory can be read.
    TAKEOVER_PLAYER_ALIVE.store(false, Ordering::Relaxed);
    runtime.public_properties.refresh_inventory(
        runtime.controller.enabled(),
        &runtime.players,
        runtime.controller.generation(),
        &mut runtime.rng,
    );
    assert_eq!(DROP_WEAPON_READS.load(Ordering::Relaxed), 3);
    assert_eq!(
        DROP_CLASSNAME_READS.load(Ordering::Relaxed),
        1,
        "unchanged full handles reuse the observed classname"
    );
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);

    // An item can leave inventory before the same engine callback clears its owner.
    DROP_IN_INVENTORY.store(false, Ordering::Relaxed);
    runtime.public_properties.refresh_inventory(
        runtime.controller.enabled(),
        &runtime.players,
        runtime.controller.generation(),
        &mut runtime.rng,
    );
    assert!(runtime.public_properties.is_restored());
    DROP_OWNER.store(-1, Ordering::Relaxed);
    runtime.public_properties.refresh_inventory(
        runtime.controller.enabled(),
        &runtime.players,
        runtime.controller.generation(),
        &mut runtime.rng,
    );
    let installed = runtime.public_properties.model_scale_snapshot(123).unwrap().1;
    assert_eq!(runtime.public_properties.model_scale_snapshot(123).unwrap().0, 1.25);
    assert_eq!(f32::from_bits(DROP_SCALE.load(Ordering::Relaxed)), installed);
    runtime.public_properties.refresh_inventory(
        runtime.controller.enabled(),
        &runtime.players,
        runtime.controller.generation(),
        &mut runtime.rng,
    );
    assert_eq!(runtime.public_properties.model_scale_snapshot(123).unwrap().1, installed);

    DROP_OWNER.store(200, Ordering::Relaxed);
    DROP_IN_INVENTORY.store(true, Ordering::Relaxed);
    TAKEOVER_WEAPON_SERVICES.store(0, Ordering::Relaxed);
    let reads_before_unready_pickup = DROP_WEAPON_READS.load(Ordering::Relaxed);
    runtime.public_properties.observe_weapon_event(
        2,
        runtime.controller.enabled(),
        &runtime.players,
        runtime.controller.generation(),
        &mut runtime.rng,
    );
    assert_eq!(DROP_WEAPON_READS.load(Ordering::Relaxed), reads_before_unready_pickup);
    assert!(
        runtime.public_properties.model_scale_snapshot(123).is_some(),
        "unreadable inventory must not restore a world weapon scale"
    );

    // When the pickup callback was too early to observe the held weapon,
    // the next ready frame still restores it.
    TAKEOVER_WEAPON_SERVICES.store(400, Ordering::Relaxed);
    runtime.public_properties.refresh_inventory(
        runtime.controller.enabled(),
        &runtime.players,
        runtime.controller.generation(),
        &mut runtime.rng,
    );
    assert!(runtime.public_properties.is_restored());
    assert_eq!(f32::from_bits(DROP_SCALE.load(Ordering::Relaxed)), 1.25);
    assert!(runtime.public_properties.inventory_snapshot(2).unwrap().1.contains_key(&123));

    // Transfer to another owner is not a world drop.
    DROP_IN_INVENTORY.store(false, Ordering::Relaxed);
    DROP_OWNER.store(300, Ordering::Relaxed);
    runtime.public_properties.refresh_inventory(
        runtime.controller.enabled(),
        &runtime.players,
        runtime.controller.generation(),
        &mut runtime.rng,
    );
    assert!(runtime.public_properties.is_restored());
    assert_eq!(f32::from_bits(DROP_SCALE.load(Ordering::Relaxed)), 1.25);

    // A later missing service pointer is an unreadable observation, not a
    // real empty inventory. Preserve the matching snapshot until a ready
    // scan can confirm that the weapon left the player's inventory.
    DROP_OWNER.store(200, Ordering::Relaxed);
    DROP_IN_INVENTORY.store(true, Ordering::Relaxed);
    runtime.public_properties.refresh_inventory(
        runtime.controller.enabled(),
        &runtime.players,
        runtime.controller.generation(),
        &mut runtime.rng,
    );
    assert!(runtime.public_properties.inventory_snapshot(2).unwrap().1.contains_key(&123));
    let reads_before_unready_scan = DROP_WEAPON_READS.load(Ordering::Relaxed);
    TAKEOVER_WEAPON_SERVICES.store(0, Ordering::Relaxed);
    DROP_IN_INVENTORY.store(false, Ordering::Relaxed);
    DROP_OWNER.store(-1, Ordering::Relaxed);
    for _ in 0..3 {
        runtime.public_properties.refresh_inventory(
            runtime.controller.enabled(),
            &runtime.players,
            runtime.controller.generation(),
            &mut runtime.rng,
        );
    }
    assert_eq!(DROP_WEAPON_READS.load(Ordering::Relaxed), reads_before_unready_scan);
    assert!(runtime.public_properties.inventory_snapshot(2).unwrap().1.contains_key(&123));
    assert!(runtime.public_properties.is_restored());

    TAKEOVER_WEAPON_SERVICES.store(400, Ordering::Relaxed);
    runtime.public_properties.refresh_inventory(
        runtime.controller.enabled(),
        &runtime.players,
        runtime.controller.generation(),
        &mut runtime.rng,
    );
    assert_eq!(DROP_WEAPON_READS.load(Ordering::Relaxed), reads_before_unready_scan + 1);
    assert!(runtime.public_properties.model_scale_snapshot(123).is_some());
    unsafe {
        clear_takeover_imports();
        crate::s2sdk::__s2sdk_GetEntityModelScale = None;
        crate::s2sdk::__s2sdk_SetEntityModelScale = None;
    }
    TAKEOVER_WEAPON_SERVICES.store(0, Ordering::Relaxed);
}

#[test]
fn disabling_world_scale_releases_only_its_category() {
    use crate::s2sdk;
    use funrounds_core::v2::{DrawValue, WorldScaleV2};
    use rand::SeedableRng;
    use std::sync::atomic::Ordering;

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    DROP_SCALE.store(1.3_f32.to_bits(), Ordering::Relaxed);
    unsafe {
        install_takeover_imports();
        s2sdk::__s2sdk_GetEntityModelScale = Some(drop_test_scale);
        s2sdk::__s2sdk_SetEntityModelScale = Some(drop_test_set_scale);
    }
    let mut state = public_properties::State::default();
    let mut rng = rand::rngs::StdRng::seed_from_u64(7);
    state.seed_model_scale(500, 1.0, 0.8);
    state.configure_world_scale(&WorldScaleV2 {
        planted_c4: Some(DrawValue::Fixed(2.0)),
        ..WorldScaleV2::default()
    });
    state.scale_model(123, public_properties::ScaleKind::PlantedC4, Some(&DrawValue::Fixed(2.0)), &mut rng);
    assert_eq!(state.model_scale_snapshot(123), Some((1.3, 2.0)));
    assert_eq!(f32::from_bits(DROP_SCALE.load(Ordering::Relaxed)), 2.0);
    state.configure_world_scale(&WorldScaleV2 {
        planted_c4: None,
        ..WorldScaleV2::default()
    });
    assert_eq!(f32::from_bits(DROP_SCALE.load(Ordering::Relaxed)), 1.3);
    assert_eq!(state.model_scale_snapshot(123), None);
    assert_eq!(state.model_scale_snapshot(500), Some((1.0, 0.8)));
    unsafe {
        clear_takeover_imports();
        s2sdk::__s2sdk_GetEntityModelScale = None;
        s2sdk::__s2sdk_SetEntityModelScale = None;
    }
}

#[test]
fn chicken_bomb_scales_only_the_parent_and_restores_before_detach_with_retry() {
    use std::sync::atomic::Ordering;
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    unsafe {
        install_takeover_imports();
        crate::s2sdk::__s2sdk_GetEntityParent = Some(pair_test_parent);
        crate::s2sdk::__s2sdk_GetEntityModelScale = Some(pair_test_scale);
        crate::s2sdk::__s2sdk_SetEntityModelScale = Some(pair_test_set_scale);
    }
    DROP_SCALE.store(1.4_f32.to_bits(), Ordering::Relaxed);
    PAIR_RESTORE_FAIL.store(false, Ordering::Relaxed);
    PAIR_CHILD_WRITES.store(0, Ordering::Relaxed);
    let mut runtime = running_chicken_runtime(
        r#"{
    "modes": [
        {
            "id": "pair",
            "enabled": true,
            "name": "Pair",
            "description": "Pair"
        }
    ]
}"#,
        "pair",
    );
    runtime
        .public_properties
        .scale_chicken_bomb(123, 500, Some(&funrounds_core::v2::DrawValue::Fixed(0.5)), &mut runtime.rng)
        .unwrap();
    let owner = runtime.public_properties.model_scale_snapshot(500).unwrap();
    assert_eq!(owner.0, 1.4);
    assert!((0.5..=15.0).contains(&(owner.1 / owner.0)));
    runtime
        .public_properties
        .scale_chicken_bomb(123, 500, Some(&funrounds_core::v2::DrawValue::Fixed(0.5)), &mut runtime.rng)
        .unwrap();
    assert_eq!(
        runtime.public_properties.model_scale_snapshot(500).unwrap(),
        owner,
        "same group never draws twice"
    );
    assert_eq!(
        PAIR_CHILD_WRITES.load(Ordering::Relaxed),
        0,
        "inherited scale and offset need no child writes"
    );
    runtime.bombs.seed_round_end_display_fixture(runtime.controller.generation(), 123, 500);
    runtime.bombs.cleanup().unwrap();
    let cleanup = runtime.bombs.take_actions().pop().unwrap();
    PAIR_RESTORE_FAIL.store(true, Ordering::Relaxed);
    assert!(!runtime.prepare_bomb_action_scales(cleanup));
    let phase = runtime.controller.phase();
    runtime.finish_bomb_action(cleanup, Ok(crate::bombs::ActionResult::ScaleRestorePending));
    assert_eq!(runtime.controller.phase(), phase);
    assert_eq!(runtime.faults.recovery, crate::fault::Recovery::Ready);
    let cleanup = runtime.bombs.take_actions().pop().expect("same cleanup action must be retried");
    assert!(
        runtime.public_properties.model_scale_snapshot(500).is_some(),
        "failed restoration retains ownership and prevents detach"
    );
    PAIR_RESTORE_FAIL.store(false, Ordering::Relaxed);
    assert!(runtime.prepare_bomb_action_scales(cleanup));
    assert!(runtime.public_properties.is_restored());
    assert_eq!(f32::from_bits(DROP_SCALE.load(Ordering::Relaxed)), 1.4);
    runtime
        .public_properties
        .scale_chicken_bomb(123, 500, Some(&funrounds_core::v2::DrawValue::Fixed(0.5)), &mut runtime.rng)
        .unwrap();
    DROP_SCALE.store(22.0_f32.to_bits(), Ordering::Relaxed);
    assert!(runtime.prepare_bomb_action_scales(cleanup));
    assert_eq!(
        f32::from_bits(DROP_SCALE.load(Ordering::Relaxed)),
        22.0,
        "external scale takeover survives cleanup"
    );
    unsafe {
        clear_takeover_imports();
        crate::s2sdk::__s2sdk_GetEntityParent = None;
        crate::s2sdk::__s2sdk_GetEntityModelScale = None;
        crate::s2sdk::__s2sdk_SetEntityModelScale = None;
    }
}

#[test]
fn inventory_scan_uses_the_current_takeover_pawn_owner_slot() {
    use std::sync::atomic::Ordering;

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(105, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_WEAPON_SERVICES.store(400, Ordering::Relaxed);
    TAKEOVER_WEAPON_READS.store(0, Ordering::Relaxed);
    TAKEOVER_LAST_WEAPON_SLOT.store(-1, Ordering::Relaxed);
    unsafe {
        install_takeover_imports();
        crate::s2sdk::__s2sdk_GetClientWeapons = Some(takeover_weapons);
        crate::s2sdk::__s2sdk_GetEntityModelScale = Some(drop_test_scale);
        crate::s2sdk::__s2sdk_SetEntityModelScale = Some(drop_test_set_scale);
    }

    let mut runtime = running_chicken_runtime(
        r#"{
    "modes": [
        {
            "id": "inventory-owner",
            "enabled": true,
            "name": "Owner",
            "description": "Owner"
        }
    ]
}"#,
        "inventory-owner",
    );
    runtime.public_properties.configure_world_scale(&funrounds_core::v2::WorldScaleV2 {
        dropped_weapon: Some(funrounds_core::v2::DrawValue::Fixed(1.5)),
        ..Default::default()
    });
    assert!(runtime.players.connect(5));
    runtime.players.spawn(5, 1, 200);
    let expected = runtime.players.connection_identity(5).unwrap();
    let owner = runtime.players.takeover(expected, 200).unwrap();
    assert_eq!(owner.slot, 5);
    runtime.controllers.remove(&2);
    runtime.controllers.insert(5, 105);

    runtime.public_properties.refresh_inventory(
        runtime.controller.enabled(),
        &runtime.players,
        runtime.controller.generation(),
        &mut runtime.rng,
    );
    assert_eq!(TAKEOVER_WEAPON_READS.load(Ordering::Relaxed), 1);
    assert_eq!(TAKEOVER_LAST_WEAPON_SLOT.load(Ordering::Relaxed), 5);
    assert!(!runtime.public_properties.inventory_snapshot(2).is_some());
    assert!(runtime.public_properties.inventory_snapshot(5).is_some());

    unsafe {
        clear_takeover_imports();
        crate::s2sdk::__s2sdk_GetEntityModelScale = None;
        crate::s2sdk::__s2sdk_SetEntityModelScale = None;
    }
    TAKEOVER_WEAPON_SERVICES.store(0, Ordering::Relaxed);
}

#[test]
fn inventory_observation_survives_tracker_death_until_engine_releases_dropped_weapon() {
    use std::sync::atomic::Ordering;

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_WEAPON_SERVICES.store(400, Ordering::Relaxed);
    DROP_IN_INVENTORY.store(true, Ordering::Relaxed);
    DROP_OWNER.store(200, Ordering::Relaxed);
    DROP_SCALE.store(1.25f32.to_bits(), Ordering::Relaxed);
    DROP_WEAPON_READS.store(0, Ordering::Relaxed);
    unsafe {
        install_takeover_imports();
        crate::s2sdk::__s2sdk_GetClientWeapons = Some(drop_test_weapons);
        crate::s2sdk::__s2sdk_GetEntityOwner = Some(drop_test_owner);
        crate::s2sdk::__s2sdk_GetEntityModelScale = Some(drop_test_scale);
        crate::s2sdk::__s2sdk_SetEntityModelScale = Some(drop_test_set_scale);
    }
    let mut runtime = running_chicken_runtime(
        r#"{
    "modes": [
        {
            "id": "death-drop",
            "enabled": true,
            "name": "Drop",
            "description": "Death drop"
        }
    ]
}"#,
        "death-drop",
    );
    runtime.public_properties.configure_world_scale(&funrounds_core::v2::WorldScaleV2 {
        dropped_weapon: Some(funrounds_core::v2::DrawValue::Fixed(1.5)),
        ..Default::default()
    });

    runtime.public_properties.refresh_inventory(
        runtime.controller.enabled(),
        &runtime.players,
        runtime.controller.generation(),
        &mut runtime.rng,
    );
    let identity = runtime.players.identity(2).expect("live player has a tracked pawn identity");
    assert!(runtime.public_properties.inventory_snapshot(2).unwrap().1.contains_key(&123));
    assert!(runtime.players.death(2));
    TAKEOVER_PLAYER_ALIVE.store(false, Ordering::Relaxed);

    // The death event advances PlayerTracker before the engine has removed
    // the weapon from inventory or released its owner. Keep observing this
    // exact pawn and connection until the owner transition confirms a drop.
    DROP_IN_INVENTORY.store(false, Ordering::Relaxed);
    runtime.public_properties.refresh_inventory(
        runtime.controller.enabled(),
        &runtime.players,
        runtime.controller.generation(),
        &mut runtime.rng,
    );
    assert_eq!(DROP_WEAPON_READS.load(Ordering::Relaxed), 2);
    assert_eq!(runtime.public_properties.inventory_snapshot(2).unwrap().0, identity);
    assert!(runtime.public_properties.inventory_snapshot(2).unwrap().1.contains_key(&123));
    assert!(runtime.public_properties.is_restored());

    DROP_OWNER.store(-1, Ordering::Relaxed);
    runtime.public_properties.refresh_inventory(
        runtime.controller.enabled(),
        &runtime.players,
        runtime.controller.generation(),
        &mut runtime.rng,
    );
    assert_eq!(DROP_WEAPON_READS.load(Ordering::Relaxed), 3);
    assert!(
        runtime.public_properties.model_scale_snapshot(123).is_some(),
        "a confirmed corpse drop is still reconciled after PlayerTracker::death"
    );

    unsafe {
        clear_takeover_imports();
        crate::s2sdk::__s2sdk_GetEntityModelScale = None;
        crate::s2sdk::__s2sdk_SetEntityModelScale = None;
    }
    TAKEOVER_WEAPON_SERVICES.store(0, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(false, Ordering::Relaxed);
}
