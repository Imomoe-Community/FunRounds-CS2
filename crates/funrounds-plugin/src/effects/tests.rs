// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use funrounds_core::v2;

fn resolved(mode: &v2::Mode) -> v2::ResolvedPlayerState {
    let mut rng = <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(0);
    v2::OverlayStack::team_base(mode, false).resolve(&mut rng)
}

use std::sync::atomic::{AtomicI32, AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering};

static OWNED_TEST_MAX_HEALTH: AtomicI64 = AtomicI64::new(100);
static OWNED_TEST_PAWN: AtomicI32 = AtomicI32::new(20);
static OWNED_TEST_CONTROLLER: AtomicI32 = AtomicI32::new(10);
static OWNED_TEST_BUTTONS: AtomicU64 = AtomicU64::new(0);
static OWNED_TEST_MOVE_TYPE: AtomicI64 = AtomicI64::new(2);
static OWNED_TEST_JUMP_DOWN: AtomicI64 = AtomicI64::new(0);
static OWNED_TEST_QUEUED_BUTTON_DOWN: AtomicI64 = AtomicI64::new(0);
static OWNED_TEST_QUEUED_BUTTON_CHANGE: AtomicI64 = AtomicI64::new(0);
static OWNED_TEST_SPEED: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());
static OWNED_TEST_SPEED_WRITES: AtomicUsize = AtomicUsize::new(0);
static OWNED_TEST_GRAVITY: AtomicU32 = AtomicU32::new(0.8_f32.to_bits());
static OWNED_TEST_GRAVITY_WRITES: AtomicUsize = AtomicUsize::new(0);
static OWNED_TEST_COLOR: [AtomicU32; 4] = [
    AtomicU32::new(10.0_f32.to_bits()),
    AtomicU32::new(20.0_f32.to_bits()),
    AtomicU32::new(30.0_f32.to_bits()),
    AtomicU32::new(0.6_f32.to_bits()),
];

fn owned_test_color() -> [f32; 4] {
    [
        f32::from_bits(OWNED_TEST_COLOR[0].load(Ordering::Relaxed)),
        f32::from_bits(OWNED_TEST_COLOR[1].load(Ordering::Relaxed)),
        f32::from_bits(OWNED_TEST_COLOR[2].load(Ordering::Relaxed)),
        f32::from_bits(OWNED_TEST_COLOR[3].load(Ordering::Relaxed)),
    ]
}

unsafe extern "C" fn owned_test_max_clients() -> i32 {
    1
}

unsafe extern "C" fn owned_test_in_game(slot: i32) -> bool {
    slot == 0
}

unsafe extern "C" fn owned_test_controller(slot: i32) -> i32 {
    if slot == 0 { OWNED_TEST_CONTROLLER.load(Ordering::Relaxed) } else { -1 }
}

unsafe extern "C" fn owned_test_pawn(slot: i32) -> usize {
    if slot == 0 {
        OWNED_TEST_PAWN.load(Ordering::Relaxed) as usize
    } else {
        0
    }
}

unsafe extern "C" fn owned_test_valid(handle: i32) -> bool {
    matches!(handle, 10 | 11 | 20 | 21)
}

unsafe extern "C" fn owned_test_alive(slot: i32) -> bool {
    slot == 0
}

unsafe extern "C" fn owned_test_dead(_: i32) -> bool {
    false
}

unsafe extern "C" fn owned_test_dead_health(_: i32) -> i32 {
    0
}

unsafe extern "C" fn owned_test_health(slot: i32) -> i32 {
    if slot == 0 { 100 } else { 0 }
}

unsafe extern "C" fn owned_test_get_speed(_: i32) -> f32 {
    f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed))
}

unsafe extern "C" fn owned_test_set_speed(_: i32, speed: f32) {
    OWNED_TEST_SPEED_WRITES.fetch_add(1, Ordering::Relaxed);
    OWNED_TEST_SPEED.store(speed.to_bits(), Ordering::Relaxed);
}

unsafe extern "C" fn owned_test_pointer_to_handle(pointer: usize) -> i32 {
    pointer as i32
}

unsafe extern "C" fn owned_test_handle_to_pointer(handle: i32) -> usize {
    handle as usize
}

unsafe extern "C" fn owned_test_schema_offset(_: &plugify::Str, _: &plugify::Str) -> i32 {
    0
}

unsafe extern "C" fn owned_test_get_schema(_: usize, class: &plugify::Str, field: &plugify::Str, index: i32) -> i64 {
    match (class.as_str(), field.as_str(), index) {
        ("CBaseEntity", "m_iMaxHealth", _) => OWNED_TEST_MAX_HEALTH.load(Ordering::Relaxed),
        ("CBaseEntity", "m_MoveType", _) => OWNED_TEST_MOVE_TYPE.load(Ordering::Relaxed),
        ("CBasePlayerPawn", "m_pMovementServices", _) => 30,
        ("CPlayer_MovementServices", "m_nButtons", _) => 40,
        ("CPlayer_MovementServices", "m_nQueuedButtonDownMask", _) => OWNED_TEST_QUEUED_BUTTON_DOWN.load(Ordering::Relaxed),
        ("CPlayer_MovementServices", "m_nQueuedButtonChangeMask", _) => OWNED_TEST_QUEUED_BUTTON_CHANGE.load(Ordering::Relaxed),
        ("CInButtonState", "m_pButtonStates", 0) => OWNED_TEST_JUMP_DOWN.load(Ordering::Relaxed),
        _ => -1,
    }
}

unsafe extern "C" fn owned_test_set_max_health(_: usize, _: &plugify::Str, _: &plugify::Str, value: i64, _: bool, _: i32) {
    OWNED_TEST_MAX_HEALTH.store(value, Ordering::Relaxed);
}

unsafe extern "C" fn owned_test_get_gravity(_: i32) -> f32 {
    f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed))
}

unsafe extern "C" fn owned_test_get_buttons(_: i32, _: i32) -> u64 {
    OWNED_TEST_BUTTONS.load(Ordering::Relaxed)
}

unsafe extern "C" fn owned_test_set_gravity(_: i32, value: f32) {
    OWNED_TEST_GRAVITY_WRITES.fetch_add(1, Ordering::Relaxed);
    OWNED_TEST_GRAVITY.store(value.to_bits(), Ordering::Relaxed);
}

unsafe extern "C" fn owned_test_get_color(_: i32) -> plugify::Vec4 {
    let values = owned_test_color();
    plugify::Vec4 {
        x: values[0],
        y: values[1],
        z: values[2],
        w: values[3],
    }
}

unsafe extern "C" fn owned_test_set_color(_: i32, value: &plugify::Vec4) {
    for (stored, next) in OWNED_TEST_COLOR.iter().zip([value.x, value.y, value.z, value.w]) {
        stored.store(next.to_bits(), Ordering::Relaxed);
    }
}

unsafe extern "C" fn owned_test_print(_: &plugify::Str) {}

struct ResetOwnedTestImports;

impl Drop for ResetOwnedTestImports {
    fn drop(&mut self) {
        OWNED_TEST_CONTROLLER.store(10, Ordering::Relaxed);
        OWNED_TEST_BUTTONS.store(0, Ordering::Relaxed);
        unsafe {
            crate::s2sdk::__s2sdk_GetMaxClients = None;
            crate::s2sdk::__s2sdk_IsClientInGame = None;
            crate::s2sdk::__s2sdk_PlayerSlotToEntHandle = None;
            crate::s2sdk::__s2sdk_GetClientPawn = None;
            crate::s2sdk::__s2sdk_IsClientAlive = None;
            crate::s2sdk::__s2sdk_GetClientHealth = None;
            crate::s2sdk::__s2sdk_SetClientHealth = None;
            crate::s2sdk::__s2sdk_GetClientSpeed = None;
            crate::s2sdk::__s2sdk_GetClientTeam = None;
            crate::s2sdk::__s2sdk_GetGameTime = None;
            crate::s2sdk::__s2sdk_SetClientSpeed = None;
            crate::s2sdk::__s2sdk_IsValidEntHandle = None;
            crate::s2sdk::__s2sdk_EntPointerToEntHandle = None;
            crate::s2sdk::__s2sdk_EntHandleToEntPointer = None;
            crate::s2sdk::__s2sdk_GetSchemaOffset = None;
            crate::s2sdk::__s2sdk_GetEntSchema2 = None;
            crate::s2sdk::__s2sdk_SetEntSchema2 = None;
            crate::s2sdk::__s2sdk_GetClientGravity = None;
            crate::s2sdk::__s2sdk_SetClientGravity = None;
            crate::s2sdk::__s2sdk_GetClientButtons = None;
            crate::s2sdk::__s2sdk_GetClientRenderColor = None;
            crate::s2sdk::__s2sdk_SetClientRenderColor = None;
            crate::s2sdk::__s2sdk_PrintToServer = None;
        }
    }
}

#[test]
fn reentrant_equipment_action_is_checked_before_and_after_the_native_call() {
    use std::cell::Cell;

    let current = Cell::new(true);
    let called = Cell::new(false);
    let result = super::run_equipment_action(&|| current.get(), || {
        called.set(true);
        current.set(false);
    });
    assert!(called.get());
    assert!(matches!(result, Err(super::PlayerFailure::Stale(_))));

    let called = Cell::new(false);
    let result = super::run_equipment_action(&|| false, || called.set(true));
    assert!(!called.get());
    assert!(matches!(result, Err(super::PlayerFailure::Stale(_))));
}

#[test]
fn stale_equipment_action_cannot_commit_its_rollback_receipt() {
    let mut receipt = Some("rollback".to_owned());
    let result = super::commit_equipment_receipt(&mut receipt, &|| false);
    assert!(matches!(result, Err(super::PlayerFailure::Stale(_))));
    assert_eq!(receipt.as_deref(), Some("rollback"));

    super::commit_equipment_receipt(&mut receipt, &|| true).unwrap();
    assert!(receipt.is_none());
}

#[test]
fn speed_comparison_skips_equal_values_but_detects_external_changes_and_nan() {
    assert!(super::speed_matches(1.0, 1.0));
    assert!(super::speed_matches(1.00001, 1.0));
    for actual in [0.8, 1.2, f32::NAN, f32::INFINITY] {
        assert!(!super::speed_matches(actual, 1.0));
    }
}

#[test]
fn owned_speed_restores_only_unchanged_plugin_values() {
    assert_eq!(super::owned_float_to_restore(0.8, Some(1.0), 1.0), Some(0.8));
    assert_eq!(super::owned_float_to_restore(0.8, Some(1.0), 1.5), None);
}

#[test]
fn rgb_ownership_restores_channels_independently_and_never_tracks_alpha() {
    let original = [10.0, 20.0, 30.0];
    let last_written = [Some(80.0), Some(90.0), Some(100.0)];
    let externally_changed = [80.0, 12.0, 100.0];
    assert_eq!(
        super::owned_rgb_to_restore(original, last_written, externally_changed),
        [Some(10.0), None, Some(30.0)],
    );
    assert_eq!(super::owned_rgb_to_restore(original, [None; 3], original), [None; 3]);
}

#[test]
fn restores_owned_attributes_without_overwriting_external_values() {
    use crate::s2sdk;

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    OWNED_TEST_MAX_HEALTH.store(100, Ordering::Relaxed);
    OWNED_TEST_PAWN.store(20, Ordering::Relaxed);
    OWNED_TEST_CONTROLLER.store(10, Ordering::Relaxed);
    OWNED_TEST_BUTTONS.store(0, Ordering::Relaxed);
    OWNED_TEST_MOVE_TYPE.store(2, Ordering::Relaxed);
    OWNED_TEST_GRAVITY.store(0.8_f32.to_bits(), Ordering::Relaxed);
    OWNED_TEST_GRAVITY_WRITES.store(0, Ordering::Relaxed);
    for (stored, value) in OWNED_TEST_COLOR.iter().zip([10.0_f32, 20.0, 30.0, 161.0]) {
        stored.store(value.to_bits(), Ordering::Relaxed);
    }
    unsafe {
        s2sdk::__s2sdk_GetMaxClients = Some(owned_test_max_clients);
        s2sdk::__s2sdk_IsClientInGame = Some(owned_test_in_game);
        s2sdk::__s2sdk_PlayerSlotToEntHandle = Some(owned_test_controller);
        s2sdk::__s2sdk_GetClientPawn = Some(owned_test_pawn);
        s2sdk::__s2sdk_IsClientAlive = Some(owned_test_alive);
        s2sdk::__s2sdk_GetClientHealth = Some(owned_test_health);
        s2sdk::__s2sdk_IsValidEntHandle = Some(owned_test_valid);
        s2sdk::__s2sdk_EntPointerToEntHandle = Some(owned_test_pointer_to_handle);
        s2sdk::__s2sdk_EntHandleToEntPointer = Some(owned_test_handle_to_pointer);
        s2sdk::__s2sdk_GetSchemaOffset = Some(owned_test_schema_offset);
        s2sdk::__s2sdk_GetEntSchema2 = Some(owned_test_get_schema);
        s2sdk::__s2sdk_SetEntSchema2 = Some(owned_test_set_max_health);
        s2sdk::__s2sdk_GetClientGravity = Some(owned_test_get_gravity);
        s2sdk::__s2sdk_SetClientGravity = Some(owned_test_set_gravity);
        s2sdk::__s2sdk_GetClientRenderColor = Some(owned_test_get_color);
        s2sdk::__s2sdk_SetClientRenderColor = Some(owned_test_set_color);
        s2sdk::__s2sdk_PrintToServer = Some(owned_test_print);
    }
    let _reset_imports = ResetOwnedTestImports;

    let mode = crate::runtime::parse_test_config(
        r#"{
    "modes": [
        {
            "id": "attribute-ownership",
            "enabled": true,
            "name": "Attribute ownership",
            "description": "Restore the player's owned attributes"
        }
    ]
}"#,
    )
    .unwrap()
    .modes
    .remove(0);
    let mut tracker = funrounds_core::PlayerTracker::default();
    assert!(tracker.connect(0));
    let identity = tracker.spawn(0, 1, 20).unwrap();
    let player = crate::game::LivePlayer {
        slot: 0,
        controller_handle: 10,
        pawn_handle: 20,
    };
    let round = v2::RoundController::new(None, funrounds_core::Capabilities::default())
        .unwrap()
        .generation();
    let view = super::view::ViewEffects::capture(player, identity, round, resolved(&mode).visual).unwrap();
    let mut effect = super::Effect {
        attributes: funrounds_core::LifeAttributes {
            health: 100,
            armor: 0,
            helmet: false,
        },
        mode_id: "test".into(),
        identity,
        round,
        state: crate::runtime::player_overlay::LifeLayers::empty_state(),
        layers: Default::default(),
        landed_grounded: None,
        footsteps_suppressed: false,
        player,

        health: 100,
        armor: 0,
        max_health: Some(100),
        max_health_restore: None,
        helmet: false,
        gravity: 0.8,
        gravity_written: None,
        gravity_relinquished: false,
        temporary_movement: None,
        movement_hold: None,
        ice_view: None,
        attack_hold_until: None,
        movement_wait_for_release: 0,
        was_on_ladder: false,
        speed: 1.0,
        base_speed: 1.0,
        speed_written: None,
        overlay_speed_sync: false,
        speed_relinquished: false,
        movement_scale: None,
        round_movement: Default::default(),
        blocks_move_input: false,
        devour_speed_scale: None,
        next_decay: 0.0,
        overlay_body_restore_pending: false,
        unfinished_recomposition: None,
        color: Some(super::OwnedRgb {
            original: [10.0, 20.0, 30.0],
            written: [None; 3],
        }),
        replacement: None,
        overlay_weapons: Vec::new(),
        overlay_ground_knives: Vec::new(),
        birth_ground_knives: 0,
        drawn_loadout_weapons: Vec::new(),
        vital_restores: None,
        retirement: Default::default(),
        pending_loadout: None,
        ground_knife_origin: None,
        upgraded_weapon: None,
        translucent: None,
        ghost: None,
        view,
        third_person: super::third_person::ThirdPerson::default(),
        leases: Default::default(),
        chicken_body: Default::default(),
        timed_chicken: None,
        potato_mine: None,
        mine_retiring: false,
        mine_inspect: Default::default(),
        mine_disguise: None,
        mine_movement: Default::default(),
        mine_scale: None,
        launcher: Default::default(),
        weapon_rules: super::weapon_rules::WeaponRules::default(),
    };

    effect.write_owned_max_health(250).unwrap();
    assert_eq!(OWNED_TEST_MAX_HEALTH.load(Ordering::Relaxed), 250);
    effect.restore_owned_max_health().unwrap();
    assert_eq!(OWNED_TEST_MAX_HEALTH.load(Ordering::Relaxed), 100);
    effect.write_owned_max_health(250).unwrap();
    OWNED_TEST_MAX_HEALTH.store(175, Ordering::Relaxed);
    effect.restore_owned_max_health().unwrap();
    assert_eq!(OWNED_TEST_MAX_HEALTH.load(Ordering::Relaxed), 175);

    effect.write_owned_rgb([80.0, 90.0, 100.0]);
    OWNED_TEST_COLOR[1].store(45.0_f32.to_bits(), Ordering::Relaxed);
    effect.restore_owned_color();
    assert_eq!(owned_test_color(), [10.0, 45.0, 30.0, 161.0]);
}

#[test]
fn wall_hang_jump_state_respects_queued_release_and_press_edges() {
    use crate::s2sdk;

    const IN_JUMP: i64 = 1 << 1;
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    OWNED_TEST_PAWN.store(20, Ordering::Relaxed);
    OWNED_TEST_JUMP_DOWN.store(IN_JUMP, Ordering::Relaxed);
    OWNED_TEST_QUEUED_BUTTON_DOWN.store(0, Ordering::Relaxed);
    OWNED_TEST_QUEUED_BUTTON_CHANGE.store(0, Ordering::Relaxed);
    unsafe {
        s2sdk::__s2sdk_GetMaxClients = Some(owned_test_max_clients);
        s2sdk::__s2sdk_IsClientInGame = Some(owned_test_in_game);
        s2sdk::__s2sdk_IsClientAlive = Some(owned_test_alive);
        s2sdk::__s2sdk_GetClientHealth = Some(owned_test_health);
        s2sdk::__s2sdk_PlayerSlotToEntHandle = Some(owned_test_controller);
        s2sdk::__s2sdk_GetClientPawn = Some(owned_test_pawn);
        s2sdk::__s2sdk_IsValidEntHandle = Some(owned_test_valid);
        s2sdk::__s2sdk_EntPointerToEntHandle = Some(owned_test_pointer_to_handle);
        s2sdk::__s2sdk_EntHandleToEntPointer = Some(owned_test_handle_to_pointer);
        s2sdk::__s2sdk_GetSchemaOffset = Some(owned_test_schema_offset);
        s2sdk::__s2sdk_GetEntSchema2 = Some(owned_test_get_schema);
    }
    let _reset_imports = ResetOwnedTestImports;
    let player = crate::game::LivePlayer {
        slot: 0,
        controller_handle: 10,
        pawn_handle: 20,
    };

    assert!(super::wall_hang_jump_held(player).unwrap());
    OWNED_TEST_QUEUED_BUTTON_CHANGE.store(IN_JUMP, Ordering::Relaxed);
    assert!(
        !super::wall_hang_jump_held(player).unwrap(),
        "queued jump release takes effect immediately"
    );
    OWNED_TEST_QUEUED_BUTTON_DOWN.store(IN_JUMP, Ordering::Relaxed);
    assert!(super::wall_hang_jump_held(player).unwrap(), "queued jump press takes effect immediately");
    OWNED_TEST_QUEUED_BUTTON_CHANGE.store(0, Ordering::Relaxed);
    OWNED_TEST_JUMP_DOWN.store(0, Ordering::Relaxed);
    assert!(!super::wall_hang_jump_held(player).unwrap());
}

#[test]
fn fixed_gravity_is_reapplied_once_after_ladder_exit_without_overriding_external_changes() {
    use crate::s2sdk;

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    OWNED_TEST_PAWN.store(20, Ordering::Relaxed);
    OWNED_TEST_CONTROLLER.store(10, Ordering::Relaxed);
    OWNED_TEST_BUTTONS.store(0, Ordering::Relaxed);
    OWNED_TEST_MOVE_TYPE.store(2, Ordering::Relaxed);
    OWNED_TEST_GRAVITY.store(0.8_f32.to_bits(), Ordering::Relaxed);
    OWNED_TEST_GRAVITY_WRITES.store(0, Ordering::Relaxed);
    unsafe {
        s2sdk::__s2sdk_GetMaxClients = Some(owned_test_max_clients);
        s2sdk::__s2sdk_IsClientInGame = Some(owned_test_in_game);
        s2sdk::__s2sdk_IsClientAlive = Some(owned_test_alive);
        s2sdk::__s2sdk_GetClientHealth = Some(owned_test_health);
        s2sdk::__s2sdk_PlayerSlotToEntHandle = Some(owned_test_controller);
        s2sdk::__s2sdk_GetClientPawn = Some(owned_test_pawn);
        s2sdk::__s2sdk_IsValidEntHandle = Some(owned_test_valid);
        s2sdk::__s2sdk_EntPointerToEntHandle = Some(owned_test_pointer_to_handle);
        s2sdk::__s2sdk_EntHandleToEntPointer = Some(owned_test_handle_to_pointer);
        s2sdk::__s2sdk_GetSchemaOffset = Some(owned_test_schema_offset);
        s2sdk::__s2sdk_GetEntSchema2 = Some(owned_test_get_schema);
        s2sdk::__s2sdk_GetClientGravity = Some(owned_test_get_gravity);
        s2sdk::__s2sdk_SetClientGravity = Some(owned_test_set_gravity);
        s2sdk::__s2sdk_GetClientButtons = Some(owned_test_get_buttons);
    }
    let _reset_imports = ResetOwnedTestImports;

    let mode = crate::runtime::parse_test_config(
        r#"{
    "modes": [
        {
            "id": "fixed-gravity",
            "enabled": true,
            "name": "Fixed gravity",
            "description": "Synthetic ladder-reset case",
            "movement": {
                "gravity": 0.375
            }
        }
    ]
}"#,
    )
    .unwrap()
    .modes
    .remove(0);
    let mut tracker = funrounds_core::PlayerTracker::default();
    assert!(tracker.connect(0));
    let identity = tracker.spawn(0, 1, 20).unwrap();
    let player = crate::game::LivePlayer {
        slot: 0,
        controller_handle: 10,
        pawn_handle: 20,
    };
    let mut rounds = v2::RoundController::new(None, funrounds_core::Capabilities::default()).unwrap();
    let round = rounds.generation();
    let view = super::view::ViewEffects::capture(player, identity, round, resolved(&mode).visual).unwrap();
    let mut effect = super::Effect {
        attributes: funrounds_core::LifeAttributes {
            health: 100,
            armor: 0,
            helmet: false,
        },
        mode_id: "test".into(),
        identity,
        round,
        state: resolved(&mode),
        layers: Default::default(),
        landed_grounded: None,
        footsteps_suppressed: false,
        player,

        health: 100,
        armor: 0,
        max_health: None,
        max_health_restore: None,
        helmet: false,
        gravity: 0.8,
        gravity_written: None,
        gravity_relinquished: false,
        temporary_movement: None,
        movement_hold: None,
        ice_view: None,
        attack_hold_until: None,
        movement_wait_for_release: 0,
        was_on_ladder: false,
        speed: 1.0,
        base_speed: resolved(&mode).modifiers.speed,
        speed_written: None,
        overlay_speed_sync: false,
        speed_relinquished: false,
        round_movement: Default::default(),
        blocks_move_input: false,
        movement_scale: None,
        devour_speed_scale: None,
        next_decay: 0.0,
        overlay_body_restore_pending: false,
        unfinished_recomposition: None,
        color: None,
        replacement: None,
        overlay_weapons: Vec::new(),
        overlay_ground_knives: Vec::new(),
        birth_ground_knives: 0,
        drawn_loadout_weapons: Vec::new(),
        vital_restores: None,
        retirement: Default::default(),
        pending_loadout: None,
        ground_knife_origin: None,
        upgraded_weapon: None,
        translucent: None,
        ghost: None,
        view,
        third_person: super::third_person::ThirdPerson::default(),
        leases: Default::default(),
        chicken_body: Default::default(),
        timed_chicken: None,
        potato_mine: None,
        mine_retiring: false,
        mine_inspect: Default::default(),
        mine_disguise: None,
        mine_movement: Default::default(),
        mine_scale: None,
        launcher: Default::default(),
        weapon_rules: super::weapon_rules::WeaponRules::default(),
    };

    effect.write_owned_gravity(effect.state.modifiers.gravity);
    assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 1);
    OWNED_TEST_MOVE_TYPE.store(9, Ordering::Relaxed);
    effect.update_view(0.1, round).unwrap();
    assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 1);

    // The engine may reset gravity while the pawn is still on the ladder.
    // Keep the owned mode value so the normal exit transition can restore it.
    OWNED_TEST_GRAVITY.store(1.0_f32.to_bits(), Ordering::Relaxed);
    effect.update_view(0.15, round).unwrap();
    assert_eq!(effect.gravity_written, Some(effect.state.modifiers.gravity));
    assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 1);
    effect.update_view(0.16, round).unwrap();
    assert_eq!(effect.gravity_written, Some(effect.state.modifiers.gravity));
    assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 1);

    OWNED_TEST_MOVE_TYPE.store(2, Ordering::Relaxed);
    rounds.reset();
    let stale_round = rounds.generation();
    assert_ne!(stale_round, round);
    assert_eq!(effect.update_view(0.2, stale_round).unwrap_err().scope, crate::fault::Scope::Cancelled);
    assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 1);

    OWNED_TEST_PAWN.store(21, Ordering::Relaxed);
    assert_eq!(effect.update_view(0.3, round).unwrap_err().scope, crate::fault::Scope::Cancelled);
    assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 1);

    OWNED_TEST_PAWN.store(20, Ordering::Relaxed);
    effect.update_view(0.4, round).unwrap();
    assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), effect.state.modifiers.gravity);
    assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 2);
    effect.update_view(0.5, round).unwrap();
    assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 2);

    OWNED_TEST_GRAVITY.store(0.8_f32.to_bits(), Ordering::Relaxed);
    effect.update_view(0.6, round).unwrap();
    assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.8);
    assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 2);
    effect.restore_owned_gravity();
    assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.8);
    assert_eq!(effect.gravity_written, None);

    // Start a fresh synthetic ownership epoch for the separate ladder-reset case.
    effect.gravity_relinquished = false;
    OWNED_TEST_GRAVITY.store(0.8_f32.to_bits(), Ordering::Relaxed);
    effect.write_owned_gravity(effect.state.modifiers.gravity);
    OWNED_TEST_MOVE_TYPE.store(9, Ordering::Relaxed);
    effect.update_view(0.7, round).unwrap();
    OWNED_TEST_GRAVITY.store(0.65_f32.to_bits(), Ordering::Relaxed);
    effect.update_view(0.8, round).unwrap();
    OWNED_TEST_MOVE_TYPE.store(2, Ordering::Relaxed);
    effect.update_view(0.9, round).unwrap();
    assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.65);
    assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 3);
    assert!(effect.gravity_relinquished);
    effect.restore_owned_gravity();
    assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.65);

    // The following direct-write checks represent a new life, not a reclaim of
    // the gravity value relinquished above.
    effect.gravity_relinquished = false;
    effect.gravity_written = None;
    OWNED_TEST_GRAVITY.store(0.8_f32.to_bits(), Ordering::Relaxed);
    effect.state.modifiers.gravity = 0.0;
    effect.write_owned_gravity(effect.state.modifiers.gravity);
    OWNED_TEST_MOVE_TYPE.store(9, Ordering::Relaxed);
    effect.update_view(1.0, round).unwrap();
    OWNED_TEST_GRAVITY.store(1.0_f32.to_bits(), Ordering::Relaxed);
    effect.update_view(1.1, round).unwrap();
    effect.update_view(1.2, round).unwrap();
    assert_eq!(effect.gravity_written, Some(0.0));
    assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 4);
    effect.restore_owned_gravity();
    assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.8);
    assert_eq!(effect.gravity_written, None);
    assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 5);

    effect.state.modifiers.gravity = 0.375;
    effect.write_owned_gravity(effect.state.modifiers.gravity);
    effect.acquire_temporary_movement(super::TemporaryMovementOwner::WallHang, 0.0).unwrap();
    effect.update_view(1.3, round).unwrap();
    effect.write_owned_gravity(0.5);
    assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.0);
    assert_eq!(effect.gravity_written, Some(0.375));

    effect.release_temporary_movement().unwrap();
    assert_eq!(effect.temporary_movement_owner(), None);
    assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.375);
    effect.restore_owned_gravity();
    assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.8);

    effect.acquire_temporary_movement(super::TemporaryMovementOwner::Grapple, 0.0).unwrap();
    OWNED_TEST_GRAVITY.store(0.65_f32.to_bits(), Ordering::Relaxed);
    effect.update_view(1.4, round).unwrap();
    assert_eq!(effect.temporary_movement_owner(), None);
    assert!(effect.gravity_relinquished);
    effect.write_owned_gravity(effect.state.modifiers.gravity);
    effect.restore_owned_gravity();
    assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.65);

    // A foreign baseline write before a new wall contact relinquishes the whole life.
    effect.gravity_relinquished = false;
    effect.gravity_written = None;
    OWNED_TEST_GRAVITY.store(0.8_f32.to_bits(), Ordering::Relaxed);
    effect.write_owned_gravity(effect.state.modifiers.gravity);
    OWNED_TEST_GRAVITY.store(0.65_f32.to_bits(), Ordering::Relaxed);
    effect.update_view(1.5, round).unwrap();
    assert!(effect.gravity_relinquished);
    assert!(effect.acquire_temporary_movement(super::TemporaryMovementOwner::WallHang, 0.0).is_err());
    assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.65);

    // If the slot moves to another pawn, retain the original lease snapshot; it is not permission to write the new pawn.
    effect.gravity_relinquished = false;
    effect.gravity_written = None;
    OWNED_TEST_GRAVITY.store(0.8_f32.to_bits(), Ordering::Relaxed);
    effect.write_owned_gravity(effect.state.modifiers.gravity);
    effect.acquire_temporary_movement(super::TemporaryMovementOwner::WallHang, 0.0).unwrap();
    OWNED_TEST_PAWN.store(21, Ordering::Relaxed);
    assert_eq!(effect.release_temporary_movement().unwrap_err().scope, crate::fault::Scope::Cancelled);
    assert_eq!(effect.temporary_movement_owner(), Some(super::TemporaryMovementOwner::WallHang));
    assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.0);
    OWNED_TEST_PAWN.store(20, Ordering::Relaxed);
    effect.release_temporary_movement().unwrap();
    assert_eq!(effect.temporary_movement_owner(), None);
    assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), effect.state.modifiers.gravity);

    // A changed controller can still own the same full pawn. Transfer the lease first,
    // then restore through the new current slot identity and require both inputs to lift.
    effect.gravity_relinquished = false;
    effect.gravity_written = None;
    OWNED_TEST_GRAVITY.store(0.8_f32.to_bits(), Ordering::Relaxed);
    effect.write_owned_gravity(effect.state.modifiers.gravity);
    effect.acquire_temporary_movement(super::TemporaryMovementOwner::WallHang, 0.0).unwrap();
    OWNED_TEST_BUTTONS.store((1 << 1) | (1 << 5), Ordering::Relaxed);
    OWNED_TEST_CONTROLLER.store(11, Ordering::Relaxed);
    let new_player = crate::game::LivePlayer {
        controller_handle: 11,
        ..player
    };
    effect.takeover(new_player, identity, round).unwrap();
    assert_eq!(effect.player, new_player);
    assert_eq!(effect.temporary_movement_owner(), None);
    assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), effect.state.modifiers.gravity);
    assert!(effect.movement_waits_for_release((1 << 1) | (1 << 5)));
    effect.observe_movement_buttons((1 << 1) | (1 << 5));
    assert!(effect.movement_waits_for_release((1 << 1) | (1 << 5)));
    effect.observe_movement_buttons(0);
    assert!(!effect.movement_waits_for_release((1 << 1) | (1 << 5)));

    // Releasing a normal grapple waits for E to lift but does not block a
    // jump-held wall contact from taking over on the next movement refresh.
    OWNED_TEST_BUTTONS.store((1 << 1) | (1 << 5), Ordering::Relaxed);
    effect.acquire_temporary_movement(super::TemporaryMovementOwner::Grapple, 0.001).unwrap();
    effect.stop_temporary_movement(1 << 5).unwrap();
    assert_eq!(effect.temporary_movement_owner(), None);
    assert!(effect.movement_waits_for_release(1 << 5));
    assert!(!effect.movement_waits_for_release(1 << 1));
    effect.observe_movement_buttons(1 << 1);
    assert!(!effect.movement_waits_for_release(1 << 5), "E released while jump remains held");
    effect.observe_movement_buttons(0);
    assert!(!effect.movement_waits_for_release(1 << 5));

    // Temporary movement and ladder resets compose with both gravity paths.
    // Exercise frame refresh and direct release, including a reset first seen
    // on exit after an earlier ladder sample.
    for periodic in [false, true] {
        for (owner, installed, button) in [
            (super::TemporaryMovementOwner::WallHang, 0.0, 1 << 1),
            (super::TemporaryMovementOwner::Grapple, 0.001, 1 << 5),
        ] {
            for release_first in [false, true] {
                for reset_on_exit in [false, true] {
                    effect.gravity_relinquished = false;
                    effect.gravity_written = None;
                    effect.was_on_ladder = false;
                    effect.movement_wait_for_release = 0;
                    OWNED_TEST_MOVE_TYPE.store(2, Ordering::Relaxed);
                    OWNED_TEST_GRAVITY.store(0.8_f32.to_bits(), Ordering::Relaxed);
                    OWNED_TEST_BUTTONS.store(button, Ordering::Relaxed);
                    effect.write_owned_gravity(effect.state.modifiers.gravity);
                    effect.acquire_temporary_movement(owner, installed).unwrap();
                    OWNED_TEST_MOVE_TYPE.store(9, Ordering::Relaxed);
                    if reset_on_exit {
                        effect.update_view(2.0, round).unwrap();
                        OWNED_TEST_MOVE_TYPE.store(2, Ordering::Relaxed);
                    }
                    OWNED_TEST_GRAVITY.store(1.0_f32.to_bits(), Ordering::Relaxed);
                    if release_first {
                        effect.release_temporary_movement().unwrap();
                    }
                    effect.update_view(2.1, round).unwrap();
                    assert_eq!(effect.temporary_movement_owner(), None);
                    assert!(!effect.gravity_relinquished);
                    assert_eq!(effect.gravity_written, Some(effect.state.modifiers.gravity));
                    assert!(effect.movement_waits_for_release(button));
                    OWNED_TEST_MOVE_TYPE.store(2, Ordering::Relaxed);
                    effect.update_view(2.2, round).unwrap();
                    if periodic {
                        let scale = funrounds_core::MovementScale {
                            speed: None,
                            gravity: Some(2.0),
                        };
                        effect.update_periodic_movement(scale).unwrap();
                    }
                    let expected = effect.state.modifiers.gravity * if periodic { 2.0 } else { 1.0 };
                    assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), expected);
                    OWNED_TEST_BUTTONS.store(0, Ordering::Relaxed);
                    effect.observe_movement_buttons(0);
                    assert!(!effect.movement_waits_for_release(button));
                    effect.acquire_temporary_movement(owner, installed).unwrap();
                    effect.release_temporary_movement().unwrap();
                    assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), expected);
                    effect.restore_owned_gravity();
                    assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.8);

                    // The same 1.0 write away from a ladder is external ownership.
                    effect.acquire_temporary_movement(owner, installed).unwrap();
                    OWNED_TEST_GRAVITY.store(1.0_f32.to_bits(), Ordering::Relaxed);
                    if release_first {
                        effect.release_temporary_movement().unwrap();
                    } else {
                        effect.update_view(2.3, round).unwrap();
                    }
                    assert!(effect.gravity_relinquished);
                    assert!(effect.acquire_temporary_movement(owner, installed).is_err());
                    assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 1.0);
                }
            }
        }
    }

    // A death can precede the first frame that observes the reset. Cleanup
    // still owns the present pawn, both on a ladder and after an external write.
    for on_ladder in [false, true] {
        effect.gravity_relinquished = false;
        effect.was_on_ladder = false;
        OWNED_TEST_MOVE_TYPE.store(if on_ladder { 9 } else { 2 }, Ordering::Relaxed);
        OWNED_TEST_GRAVITY.store(0.8_f32.to_bits(), Ordering::Relaxed);
        effect.acquire_temporary_movement(super::TemporaryMovementOwner::Grapple, 0.001).unwrap();
        OWNED_TEST_GRAVITY.store(1.0_f32.to_bits(), Ordering::Relaxed);
        unsafe {
            s2sdk::__s2sdk_IsClientAlive = Some(owned_test_dead);
            s2sdk::__s2sdk_GetClientHealth = Some(owned_test_dead_health);
        }
        assert_eq!(crate::game::LivePlayer::resolve(effect.player.slot), None);
        effect.release_temporary_movement().unwrap();
        assert_eq!(effect.temporary_movement_owner(), None);
        assert_eq!(effect.gravity_relinquished, !on_ladder);
        assert_eq!(
            f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)),
            if on_ladder { 0.8 } else { 1.0 }
        );
        unsafe {
            s2sdk::__s2sdk_IsClientAlive = Some(owned_test_alive);
            s2sdk::__s2sdk_GetClientHealth = Some(owned_test_health);
        }
    }

    unsafe {
        s2sdk::__s2sdk_GetClientButtons = None;
        s2sdk::__s2sdk_GetSchemaOffset = None;
    }
    effect.update_wall_hang(false).unwrap();
}

#[test]
fn periodic_movement_reapplies_current_snapshot_and_guards_gravity() {
    use crate::s2sdk;
    use rand::SeedableRng;

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    OWNED_TEST_PAWN.store(20, Ordering::Relaxed);
    OWNED_TEST_CONTROLLER.store(10, Ordering::Relaxed);
    OWNED_TEST_BUTTONS.store(0, Ordering::Relaxed);
    OWNED_TEST_MOVE_TYPE.store(2, Ordering::Relaxed);
    OWNED_TEST_GRAVITY.store(0.8_f32.to_bits(), Ordering::Relaxed);
    OWNED_TEST_GRAVITY_WRITES.store(0, Ordering::Relaxed);
    OWNED_TEST_SPEED.store(1.0_f32.to_bits(), Ordering::Relaxed);
    OWNED_TEST_SPEED_WRITES.store(0, Ordering::Relaxed);
    unsafe {
        s2sdk::__s2sdk_GetGameTime = Some(speed_test_clock);
        s2sdk::__s2sdk_GetMaxClients = Some(owned_test_max_clients);
        s2sdk::__s2sdk_IsClientInGame = Some(owned_test_in_game);
        s2sdk::__s2sdk_IsClientAlive = Some(owned_test_alive);
        s2sdk::__s2sdk_GetClientHealth = Some(owned_test_health);
        s2sdk::__s2sdk_PlayerSlotToEntHandle = Some(owned_test_controller);
        s2sdk::__s2sdk_GetClientPawn = Some(owned_test_pawn);
        s2sdk::__s2sdk_IsValidEntHandle = Some(owned_test_valid);
        s2sdk::__s2sdk_EntPointerToEntHandle = Some(owned_test_pointer_to_handle);
        s2sdk::__s2sdk_EntHandleToEntPointer = Some(owned_test_handle_to_pointer);
        s2sdk::__s2sdk_GetSchemaOffset = Some(owned_test_schema_offset);
        s2sdk::__s2sdk_GetEntSchema2 = Some(owned_test_get_schema);
        s2sdk::__s2sdk_GetClientGravity = Some(owned_test_get_gravity);
        s2sdk::__s2sdk_SetClientGravity = Some(owned_test_set_gravity);
        s2sdk::__s2sdk_GetClientSpeed = Some(owned_test_get_speed);
        s2sdk::__s2sdk_SetClientSpeed = Some(owned_test_set_speed);
    }
    let _reset_imports = ResetOwnedTestImports;

    let mode = crate::runtime::parse_test_config(
        r#"{
    "modes": [
        {
            "id": "periodic-gravity",
            "enabled": true,
            "name": "Periodic gravity",
            "description": "Synthetic periodic ladder-reset case",
            "movement": {
                "gravity": 2.0,
                "periodic_speed": {
                    "interval_seconds": 5.0,
                    "values": [
                        1.5
                    ]
                },
                "periodic_gravity": {
                    "interval_seconds": 10.0,
                    "values": [
                        2.0
                    ]
                }
            }
        }
    ]
}"#,
    )
    .unwrap()
    .modes
    .remove(0);
    let mut tracker = funrounds_core::PlayerTracker::default();
    assert!(tracker.connect(0));
    let identity = tracker.spawn(0, 1, 20).unwrap();
    let player = crate::game::LivePlayer {
        slot: 0,
        controller_handle: 10,
        pawn_handle: 20,
    };
    let round = v2::RoundController::new(None, funrounds_core::Capabilities::default())
        .unwrap()
        .generation();
    let view = super::view::ViewEffects::capture(player, identity, round, resolved(&mode).visual).unwrap();
    let mut effect = super::Effect {
        attributes: funrounds_core::LifeAttributes {
            health: 100,
            armor: 0,
            helmet: false,
        },
        mode_id: "test".into(),
        identity,
        round,
        state: resolved(&mode),
        layers: Default::default(),
        landed_grounded: None,
        footsteps_suppressed: false,
        player,

        health: 100,
        armor: 0,
        max_health: None,
        max_health_restore: None,
        helmet: false,
        gravity: 0.8,
        gravity_written: None,
        gravity_relinquished: false,
        temporary_movement: None,
        movement_hold: None,
        ice_view: None,
        attack_hold_until: None,
        movement_wait_for_release: 0,
        was_on_ladder: false,
        speed: 1.0,
        base_speed: resolved(&mode).modifiers.speed,
        speed_written: None,
        overlay_speed_sync: false,
        speed_relinquished: false,
        round_movement: Default::default(),
        blocks_move_input: false,
        movement_scale: None,
        devour_speed_scale: None,
        next_decay: 0.0,
        overlay_body_restore_pending: false,
        unfinished_recomposition: None,
        color: None,
        replacement: None,
        overlay_weapons: Vec::new(),
        overlay_ground_knives: Vec::new(),
        birth_ground_knives: 0,
        drawn_loadout_weapons: Vec::new(),
        vital_restores: None,
        retirement: Default::default(),
        pending_loadout: None,
        ground_knife_origin: None,
        upgraded_weapon: None,
        translucent: None,
        ghost: None,
        view,
        third_person: super::third_person::ThirdPerson::default(),
        leases: Default::default(),
        chicken_body: Default::default(),
        timed_chicken: None,
        potato_mine: None,
        mine_retiring: false,
        mine_inspect: Default::default(),
        mine_disguise: None,
        mine_movement: Default::default(),
        mine_scale: None,
        launcher: Default::default(),
        weapon_rules: super::weapon_rules::WeaponRules::default(),
    };

    effect.write_owned_gravity(effect.state.modifiers.gravity);
    OWNED_TEST_MOVE_TYPE.store(9, Ordering::Relaxed);
    effect.update_view(0.1, round).unwrap();
    OWNED_TEST_MOVE_TYPE.store(2, Ordering::Relaxed);
    OWNED_TEST_GRAVITY.store(1.0_f32.to_bits(), Ordering::Relaxed);
    effect.update_view(0.2, round).unwrap();
    assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 2);

    let movement = funrounds_core::MovementScale {
        speed: Some(1.0),
        gravity: Some(1.0),
    };
    effect.update_periodic_movement(movement).unwrap();
    assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), effect.state.modifiers.gravity);
    assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 2);
    effect.update_periodic_movement(movement).unwrap();
    assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 2);

    effect.acquire_temporary_movement(super::TemporaryMovementOwner::WallHang, 0.0).unwrap();
    let changed_scale = funrounds_core::MovementScale {
        speed: None,
        gravity: Some(2.0),
    };
    effect.update_periodic_movement(changed_scale).unwrap();
    assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.0);
    assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 3);
    effect.release_temporary_movement().unwrap();
    assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), effect.state.modifiers.gravity);
    effect.update_periodic_movement(changed_scale).unwrap();
    assert_eq!(
        f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)),
        effect.state.modifiers.gravity * changed_scale.gravity.unwrap()
    );
    assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 5);
    OWNED_TEST_GRAVITY.store(0.65_f32.to_bits(), Ordering::Relaxed);
    effect.update_periodic_movement(changed_scale).unwrap();
    assert!(effect.gravity_relinquished);
    assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), 0.65);
    assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), 5);

    // A newly eligible life gets the latest channel sample even between draws;
    // the normal refresh path continues reconciling that sample each frame.
    effect.gravity_relinquished = false;
    effect.gravity_written = Some(effect.state.modifiers.gravity);
    effect.movement_scale = None;
    effect.speed_written = None;
    OWNED_TEST_GRAVITY.store(effect.state.modifiers.gravity.to_bits(), Ordering::Relaxed);
    OWNED_TEST_SPEED.store(1.0_f32.to_bits(), Ordering::Relaxed);
    let mut periodic = crate::runtime::PeriodicMovement::start(0.0, mode.world.periodic_speed.clone(), mode.world.periodic_gravity.clone()).unwrap();
    let mut rng = rand::rngs::StdRng::seed_from_u64(7);
    periodic.update(5.0, &mut rng);
    let first_snapshot = periodic.current().unwrap();
    assert_eq!(first_snapshot.gravity, None);
    effect.update_periodic_movement(first_snapshot).unwrap();
    effect.update_classic_speed(None, false).unwrap();
    assert_eq!(f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)), 1.5);
    assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), effect.state.modifiers.gravity);

    periodic.update(5.1, &mut rng);
    let between_draws = periodic.current().unwrap();
    assert_eq!(between_draws.speed, Some(1.5));
    assert_eq!(between_draws.gravity, None);
    OWNED_TEST_SPEED.store(1.0_f32.to_bits(), Ordering::Relaxed);
    effect.update_periodic_movement(between_draws).unwrap();
    effect.update_classic_speed(None, false).unwrap();
    assert_eq!(f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)), 1.5);

    periodic.update(10.0, &mut rng);
    let newly_due = periodic.current().unwrap();
    assert_eq!(newly_due.speed, Some(1.5));
    assert_eq!(newly_due.gravity, Some(2.0));
    effect.update_periodic_movement(periodic.current().unwrap()).unwrap();
    assert_eq!(
        f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)),
        effect.state.modifiers.gravity * 2.0
    );

    effect.gravity_relinquished = false;
    effect.gravity_written = Some(effect.state.modifiers.gravity);
    OWNED_TEST_GRAVITY.store(effect.state.modifiers.gravity.to_bits(), Ordering::Relaxed);
    let writes_before_invalid = OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed);
    let invalid = funrounds_core::MovementScale {
        speed: None,
        gravity: Some(f32::MAX),
    };
    assert_eq!(
        effect.update_periodic_movement(invalid).unwrap_err().scope,
        crate::fault::Scope::Mechanism(crate::fault::Mechanism::PeriodicGravity)
    );
    assert_eq!(OWNED_TEST_GRAVITY_WRITES.load(Ordering::Relaxed), writes_before_invalid);
    assert_eq!(f32::from_bits(OWNED_TEST_GRAVITY.load(Ordering::Relaxed)), effect.state.modifiers.gravity);
}

#[test]
fn speed_composition_multiplies_base_health_and_periodic_scales() {
    assert!((super::composed_speed(1.5, 0.68, 1.4).unwrap() - 1.428).abs() < 0.0001);
    assert_eq!(super::composed_speed(1.5, 1.0, 1.0), Ok(1.5));
}

#[test]
fn gravity_composition_rejects_overflow_and_underflow() {
    assert_eq!(super::composed_gravity(0.375, 2.0), Ok(0.75));
    assert!(super::composed_gravity(2.0, f32::MAX).is_err());
    assert!(super::composed_gravity(f32::MIN_POSITIVE, f32::MIN_POSITIVE).is_err());
}

static SPEED_TEST_CT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
unsafe extern "C" fn speed_test_clock() -> f32 {
    0.0
}
unsafe extern "C" fn speed_test_team(_: i32) -> crate::s2sdk::CSTeam {
    if SPEED_TEST_CT.load(Ordering::Relaxed) {
        crate::s2sdk::CSTeam::CT
    } else {
        crate::s2sdk::CSTeam::T
    }
}

#[test]
fn update_classic_maintains_static_slow_speed_without_claiming_neutral_or_owned_speed() {
    use crate::s2sdk;
    use std::sync::atomic::{AtomicI32, AtomicUsize};

    static HEALTH: AtomicI32 = AtomicI32::new(100);
    static HEALTH_READS: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "C" fn get_health(_: i32) -> i32 {
        HEALTH_READS.fetch_add(1, Ordering::Relaxed);
        HEALTH.load(Ordering::Relaxed)
    }
    unsafe extern "C" fn set_health(_: i32, health: i32) {
        HEALTH.store(health, Ordering::Relaxed);
    }
    let take_reads = || HEALTH_READS.swap(0, Ordering::Relaxed);

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    OWNED_TEST_PAWN.store(20, Ordering::Relaxed);
    OWNED_TEST_SPEED.store(0.1198_f32.to_bits(), Ordering::Relaxed);
    OWNED_TEST_SPEED_WRITES.store(0, Ordering::Relaxed);
    unsafe {
        s2sdk::__s2sdk_GetGameTime = Some(speed_test_clock);
        s2sdk::__s2sdk_GetMaxClients = Some(owned_test_max_clients);
        s2sdk::__s2sdk_IsClientInGame = Some(owned_test_in_game);
        s2sdk::__s2sdk_PlayerSlotToEntHandle = Some(owned_test_controller);
        s2sdk::__s2sdk_GetClientPawn = Some(owned_test_pawn);
        s2sdk::__s2sdk_IsClientAlive = Some(owned_test_alive);
        s2sdk::__s2sdk_GetClientHealth = Some(get_health);
        s2sdk::__s2sdk_SetClientHealth = Some(set_health);
        s2sdk::__s2sdk_GetClientSpeed = Some(owned_test_get_speed);
        s2sdk::__s2sdk_SetClientSpeed = Some(owned_test_set_speed);
        s2sdk::__s2sdk_IsValidEntHandle = Some(owned_test_valid);
        s2sdk::__s2sdk_EntPointerToEntHandle = Some(owned_test_pointer_to_handle);
        s2sdk::__s2sdk_EntHandleToEntPointer = Some(owned_test_handle_to_pointer);
    }
    let _reset_imports = ResetOwnedTestImports;

    let config = crate::runtime::parse_test_config(
        r#"{
    "modes": [
        {
            "id": "static-slow",
            "enabled": true,
            "name": "Static slow",
            "description": "Static speed remains active independently from life scaling",
            "movement": {
                "speed": 0.7,
                "periodic_speed": false
            },
            "stats": {
                "health_speed": false
            }
        },
        {
            "id": "neutral",
            "enabled": true,
            "name": "Neutral",
            "description": "Neutral base speed does not take ownership",
            "movement": {
                "speed": 1.0,
                "periodic_speed": false
            },
            "stats": {
                "health_speed": false
            }
        },
        {
            "id": "combined-speed",
            "enabled": true,
            "name": "Combined speed",
            "description": "Life and periodic scaling remain composed",
            "movement": {
                "speed": 1.5,
                "periodic_speed": true
            },
            "stats": {
                "health_speed": true,
                "health_curve": {
                    "bands": [
                        {
                            "below_percent": 200,
                            "damage": 1.0,
                            "speed": 0.68
                        }
                    ]
                }
            }
        }
    ]
}"#,
    )
    .unwrap();
    let static_slow = &resolved(config.modes.iter().find(|mode| mode.id == "static-slow").unwrap());
    let neutral = &resolved(config.modes.iter().find(|mode| mode.id == "neutral").unwrap());
    let combined = &resolved(config.modes.iter().find(|mode| mode.id == "combined-speed").unwrap());
    let mut tracker = funrounds_core::PlayerTracker::default();
    assert!(tracker.connect(0));
    let identity = tracker.spawn(0, 1, 20).unwrap();
    let player = crate::game::LivePlayer {
        slot: 0,
        controller_handle: 10,
        pawn_handle: 20,
    };
    let round = v2::RoundController::new(None, funrounds_core::Capabilities::default())
        .unwrap()
        .generation();
    let make_effect = |mode: &v2::ResolvedPlayerState, speed_written: Option<f32>, movement_scale| {
        let view = super::view::ViewEffects::capture(player, identity, round, mode.visual).unwrap();
        super::Effect {
            attributes: funrounds_core::LifeAttributes {
                health: 100,
                armor: 0,
                helmet: false,
            },
            mode_id: "test".into(),
            identity,
            round,
            state: mode.clone(),
            layers: Default::default(),
            landed_grounded: None,
            footsteps_suppressed: false,
            player,

            health: 100,
            armor: 0,
            max_health: None,
            max_health_restore: None,
            helmet: false,
            gravity: 1.0,
            gravity_written: None,
            gravity_relinquished: false,
            temporary_movement: None,
            movement_hold: None,
            ice_view: None,
            attack_hold_until: None,
            movement_wait_for_release: 0,
            was_on_ladder: false,
            speed: 1.0,
            base_speed: mode.modifiers.speed,
            speed_written: speed_written.map(|value| crate::game::VelocityWrite { value, at: 0.0 }),
            overlay_speed_sync: false,
            speed_relinquished: false,
            movement_scale,
            devour_speed_scale: None,
            round_movement: Default::default(),
            blocks_move_input: false,
            next_decay: 0.0,
            overlay_body_restore_pending: false,
            unfinished_recomposition: None,
            color: None,
            replacement: None,
            overlay_weapons: Vec::new(),
            overlay_ground_knives: Vec::new(),
            birth_ground_knives: 0,
            drawn_loadout_weapons: Vec::new(),
            vital_restores: None,
            retirement: Default::default(),
            pending_loadout: None,
            ground_knife_origin: None,
            upgraded_weapon: None,
            translucent: None,
            ghost: None,
            view,
            third_person: super::third_person::ThirdPerson::default(),
            leases: Default::default(),
            chicken_body: Default::default(),
            timed_chicken: None,
            potato_mine: None,
            mine_retiring: false,
            mine_inspect: Default::default(),
            mine_disguise: None,
            mine_movement: Default::default(),
            mine_scale: None,
            launcher: Default::default(),
            weapon_rules: super::weapon_rules::WeaponRules::default(),
        }
    };

    let mut static_with_decay = static_slow.clone();
    static_with_decay.mechanisms.health_decay = Some(funrounds_core::HealthDecay::default());
    let mut static_effect = make_effect(&static_with_decay, Some(0.7), None);
    static_effect.next_decay = 2.0;
    HEALTH.store(100, Ordering::Relaxed);
    take_reads();
    static_effect.update_classic(player, 0.0, false).unwrap();
    assert_eq!(take_reads(), 0, "fixed speed before decay is due");
    assert!((f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)) - 0.7).abs() < 0.0001);
    assert_eq!(OWNED_TEST_SPEED_WRITES.load(Ordering::Relaxed), 1);
    assert_eq!(static_effect.speed_written.map(|w| w.value), Some(0.7));

    let mut overlay_effect = make_effect(static_slow, Some(0.7), None);
    for speed in [2.0, static_slow.modifiers.speed, 2.0] {
        overlay_effect.state.modifiers.speed = speed;
        overlay_effect.base_speed = speed;
        overlay_effect.overlay_speed_sync = true;
        overlay_effect.update_classic(player, 0.0, false).unwrap();
        assert_eq!(f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)), speed);
        assert_eq!(take_reads(), 0);
    }
    OWNED_TEST_SPEED.store(1.6_f32.to_bits(), Ordering::Relaxed);
    overlay_effect.state.modifiers.speed = static_slow.modifiers.speed;
    overlay_effect.base_speed = static_slow.modifiers.speed;
    overlay_effect.overlay_speed_sync = true;
    overlay_effect.update_classic(player, 0.0, false).unwrap();
    assert_eq!(f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)), 1.6);
    OWNED_TEST_SPEED_WRITES.store(1, Ordering::Relaxed);

    OWNED_TEST_SPEED.store(0.1198_f32.to_bits(), Ordering::Relaxed);
    let mut neutral_effect = make_effect(neutral, None, None);
    take_reads();
    neutral_effect.update_classic(player, 0.0, false).unwrap();
    assert_eq!(take_reads(), 0, "neutral speed without decay");
    assert!((f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)) - 0.1198).abs() < 0.0001);
    assert_eq!(OWNED_TEST_SPEED_WRITES.load(Ordering::Relaxed), 1);

    unsafe { s2sdk::__s2sdk_GetClientTeam = Some(speed_test_team) };
    let mut legacy_ghost = neutral.clone();
    legacy_ghost.visual.ghost = Some(v2::GhostSettings::default());
    let mut legacy_effect = make_effect(&legacy_ghost, None, None);
    legacy_effect.update_classic(player, 0.0, false).unwrap();
    assert_eq!(
        OWNED_TEST_SPEED_WRITES.load(Ordering::Relaxed),
        1,
        "default 1.0 preserves legacy neutral speed ownership"
    );

    let mut owned_effect = make_effect(static_slow, Some(0.7), None);
    owned_effect.update_classic(player, 0.0, true).unwrap();
    assert!((f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)) - 0.1198).abs() < 0.0001);
    assert_eq!(OWNED_TEST_SPEED_WRITES.load(Ordering::Relaxed), 1);

    let mut combined_effect = make_effect(
        combined,
        None,
        Some(funrounds_core::MovementScale {
            speed: Some(1.4),
            gravity: Some(1.0),
        }),
    );
    take_reads();
    combined_effect.update_classic(player, 0.0, false).unwrap();
    assert_eq!(take_reads(), 1, "health-based speed");
    assert!((f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)) - 1.428).abs() < 0.0001);
    assert_eq!(OWNED_TEST_SPEED_WRITES.load(Ordering::Relaxed), 2);

    let mut ghost_mode = combined.clone();
    ghost_mode.visual.ghost = Some(v2::GhostSettings {
        team_filter: v2::GhostTeamFilter::Terrorists,
        speed_multiplier: 1.2,
        ..Default::default()
    });
    unsafe {
        s2sdk::__s2sdk_GetClientTeam = Some(speed_test_team);
    }
    SPEED_TEST_CT.store(false, Ordering::Relaxed);
    let mut ghost_effect = make_effect(
        &ghost_mode,
        None,
        Some(funrounds_core::MovementScale {
            speed: Some(1.4),
            gravity: Some(1.0),
        }),
    );
    for time in [1.0, 2.0] {
        ghost_effect.update_classic(player, time, false).unwrap();
        assert!((f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)) - 1.7136).abs() < 0.0001);
    }
    let ghost_speed = OWNED_TEST_SPEED.load(Ordering::Relaxed);
    ghost_effect.update_classic(player, 3.0, true).unwrap();
    assert_eq!(
        OWNED_TEST_SPEED.load(Ordering::Relaxed),
        ghost_speed,
        "suicide retains exclusive speed ownership"
    );
    SPEED_TEST_CT.store(true, Ordering::Relaxed);
    ghost_effect.update_classic(player, 4.0, false).unwrap();
    assert!(
        (f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)) - 1.428).abs() < 0.0001,
        "non-ghost team loses only the ghost multiplier"
    );
    ghost_effect.restore_owned_speed();
    assert_eq!(f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)), 1.0);

    let mut round_ghost = neutral.clone();
    round_ghost.visual.ghost = Some(v2::GhostSettings {
        speed_multiplier: 1.5,
        ..Default::default()
    });
    SPEED_TEST_CT.store(false, Ordering::Relaxed);
    let mut ghost_effect = make_effect(&round_ghost, None, None);
    ghost_effect.update_classic(player, 0.0, false).unwrap();
    assert_eq!(f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)), 1.5);
    ghost_effect.state.visual.ghost = Some(v2::GhostSettings::default());
    ghost_effect.update_classic(player, 0.0, false).unwrap();
    assert_eq!(f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)), 1.0);
    ghost_effect.state.visual.ghost = round_ghost.visual.ghost;
    ghost_effect.update_classic(player, 0.0, false).unwrap();
    assert_eq!(f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)), 1.5);

    OWNED_TEST_SPEED.store(0.9_f32.to_bits(), Ordering::Relaxed);
    ghost_effect.restore_owned_speed();
    assert_eq!(
        f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)),
        0.9,
        "external takeover is not restored over"
    );

    let mut decay_mode = neutral.clone();
    decay_mode.mechanisms.health_decay = Some(funrounds_core::HealthDecay::default());
    decay_mode.mechanisms.health_curve = Some(v2::mechanisms::HealthCurvePolicy {
        damage: false,
        speed: true,
        curve: Default::default(),
    });
    // 56 HP is in the neutral speed band, but this decay tick crosses into the slow band.
    decay_mode.mechanisms.health_decay.as_mut().unwrap().floor_percent = 50;
    let mut decaying = make_effect(&decay_mode, None, None);
    HEALTH.store(56, Ordering::Relaxed);
    take_reads();
    decaying.update_classic(player, 2.0, false).unwrap();
    assert_eq!(take_reads(), 1, "decay and speed use the same read");
    assert_eq!(HEALTH.load(Ordering::Relaxed), 54);
    assert_eq!(f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)), 0.68);

    HEALTH.store(80, Ordering::Relaxed);
    decaying.update_classic(player, 3.0, false).unwrap();
    assert_eq!(take_reads(), 1, "next update reads the changed health");
    assert_eq!(f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)), 1.0);
    decaying.update_classic(player, 3.0, true).unwrap();
    assert_eq!(take_reads(), 0, "another effect owns speed and decay is not due");

    HEALTH.store(120, Ordering::Relaxed);
    static_effect.update_classic(player, 2.0, false).unwrap();
    assert_eq!(take_reads(), 1, "fixed speed with decay due");
    assert_eq!(HEALTH.load(Ordering::Relaxed), 114);
    static_effect
        .set_movement_mutators(
            funrounds_core::MovementScale {
                speed: Some(0.8),
                gravity: None,
            },
            false,
        )
        .unwrap();
    assert_eq!(take_reads(), 0, "round speed mutator without health-based speed");
    assert!((f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)) - 0.5).abs() < 0.0001);

    let mut ramp = make_effect(neutral, None, None);
    OWNED_TEST_SPEED.store(1.0_f32.to_bits(), Ordering::Relaxed);
    HEALTH.store(50, Ordering::Relaxed);
    ramp.state.mechanisms.low_hp_ramp = Some(funrounds_core::LowHpRampSettings {
        max_speed: 2.0,
        max_damage: 1.0,
    });
    ramp.update_classic(player, 0.0, false).unwrap();
    assert!(f32::from_bits(OWNED_TEST_SPEED.load(Ordering::Relaxed)) > 1.0);
    OWNED_TEST_SPEED.store(0.9_f32.to_bits(), Ordering::Relaxed);
    ramp.update_classic(player, 0.1, false).unwrap();
    assert!(ramp.speed_relinquished);
    assert_eq!(OWNED_TEST_SPEED.load(Ordering::Relaxed), 0.9_f32.to_bits());
    assert!(ramp.speed_written.is_none());
    take_reads();
    HEALTH.store(114, Ordering::Relaxed);

    // A BOT takeover can keep the pawn while changing its controller.
    let takeover = crate::game::LivePlayer {
        controller_handle: 11,
        ..player
    };
    assert!(decaying.update_classic(takeover, 4.0, false).is_err());
    assert_eq!(take_reads(), 0);
    assert_eq!(HEALTH.load(Ordering::Relaxed), 114);
}

#[test]
fn health_speed_overflow_is_rejected_before_the_engine_write() {
    for (base, scale, periodic) in [(2.0, "3e38", 1.0), (10.0, "3e37", 10.0)] {
        let source = format!(
            r#"{{
    "modes": [
        {{
            "id": "large-speed",
            "enabled": true,
            "name": "Large speed",
            "description": "Finite inputs with an overflowing effective speed",
            "movement": {{
                "speed": {base}
            }},
            "stats": {{
                "health_speed": true,
                "health_curve": {{
                    "bands": [
                        {{
                            "below_percent": 200,
                            "damage": 1.0,
                            "speed": {scale}
                        }}
                    ]
                }}
            }}
        }}
    ]
}}"#
        );
        let config = crate::runtime::parse_test_config(&source).unwrap();
        let state = resolved(&config.modes[0]);
        let health_scale = state.mechanisms.health_curve.unwrap().curve.scaling(100, 100).1;
        assert!(super::composed_speed(state.modifiers.speed, health_scale, periodic).is_err());
    }
}

#[test]
fn self_push_preserves_the_legacy_velocity_and_input_rules() {
    use plugify::Vec3;
    assert!(!super::self_push_suppressed(1, 1));
    for (buttons, flags) in [(4, 0), (0x10000, 0), (0, 2), (5, 3)] {
        assert!(super::self_push_suppressed(buttons, flags));
    }
    let before = Vec3 {
        x: 100.0,
        y: 200.0,
        z: 300.0,
    };
    let forward = super::self_push_velocity(before, Vec3 { x: 0.0, y: 0.0, z: 90.0 }, 700.0, 0.3);
    assert!((forward.x + 670.0).abs() < 0.001 && (forward.y - 60.0).abs() < 0.001 && (forward.z - 90.0).abs() < 0.001);
    let up = super::self_push_velocity(before, Vec3 { x: 90.0, y: 90.0, z: 0.0 }, 700.0, 0.3);
    assert!((up.x - 30.0).abs() < 0.001 && (up.y - 60.0).abs() < 0.001 && (up.z - 790.0).abs() < 0.001);
}
#[test]
fn random_heal_writes_the_capped_health_and_rejects_invalid_players() {
    use crate::s2sdk;
    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    static HEALTH: AtomicI32 = AtomicI32::new(0);
    static ALIVE: AtomicBool = AtomicBool::new(true);
    unsafe extern "C" fn max_clients() -> i32 {
        1
    }
    unsafe extern "C" fn in_game(slot: i32) -> bool {
        slot == 0
    }
    unsafe extern "C" fn alive(_: i32) -> bool {
        ALIVE.load(Ordering::Relaxed)
    }
    unsafe extern "C" fn controller(_: i32) -> i32 {
        10
    }
    unsafe extern "C" fn pawn(_: i32) -> usize {
        20
    }
    unsafe extern "C" fn valid(handle: i32) -> bool {
        handle == 10 || handle == 20
    }
    unsafe extern "C" fn to_handle(pointer: usize) -> i32 {
        pointer as i32
    }
    unsafe extern "C" fn to_pointer(handle: i32) -> usize {
        handle as usize
    }
    unsafe extern "C" fn health(_: i32) -> i32 {
        HEALTH.load(Ordering::Relaxed)
    }
    unsafe extern "C" fn set_health(_: i32, value: i32) {
        HEALTH.store(value, Ordering::Relaxed);
    }
    unsafe {
        s2sdk::__s2sdk_GetMaxClients = Some(max_clients);
        s2sdk::__s2sdk_IsClientInGame = Some(in_game);
        s2sdk::__s2sdk_IsClientAlive = Some(alive);
        s2sdk::__s2sdk_PlayerSlotToEntHandle = Some(controller);
        s2sdk::__s2sdk_GetClientPawn = Some(pawn);
        s2sdk::__s2sdk_IsValidEntHandle = Some(valid);
        s2sdk::__s2sdk_EntPointerToEntHandle = Some(to_handle);
        s2sdk::__s2sdk_EntHandleToEntPointer = Some(to_pointer);
        s2sdk::__s2sdk_GetClientHealth = Some(health);
        s2sdk::__s2sdk_SetClientHealth = Some(set_health);
    }
    let player = crate::game::LivePlayer {
        slot: 0,
        controller_handle: 10,
        pawn_handle: 20,
    };
    let cap = funrounds_core::MAX_SETTLED_HEALTH;
    for (before, amount, expected) in [(50, 17, 67), (cap - 2, 10, cap), (cap + 10, 10, cap + 10), (100, i32::MAX, cap)] {
        HEALTH.store(before, Ordering::Relaxed);
        super::Effect::random_damage_heal(player, amount).unwrap();
        assert_eq!(HEALTH.load(Ordering::Relaxed), expected);
    }
    HEALTH.store(100, Ordering::Relaxed);
    assert!(super::Effect::random_damage_heal(crate::game::LivePlayer { pawn_handle: 21, ..player }, 17).is_err());
    assert_eq!(HEALTH.load(Ordering::Relaxed), 100);
    ALIVE.store(false, Ordering::Relaxed);
    HEALTH.store(0, Ordering::Relaxed);
    assert!(super::Effect::random_damage_heal(player, 17).is_err());
    assert_eq!(HEALTH.load(Ordering::Relaxed), 0);
    unsafe {
        s2sdk::__s2sdk_GetMaxClients = None;
        s2sdk::__s2sdk_IsClientInGame = None;
        s2sdk::__s2sdk_IsClientAlive = None;
        s2sdk::__s2sdk_PlayerSlotToEntHandle = None;
        s2sdk::__s2sdk_GetClientPawn = None;
        s2sdk::__s2sdk_IsValidEntHandle = None;
        s2sdk::__s2sdk_EntPointerToEntHandle = None;
        s2sdk::__s2sdk_EntHandleToEntPointer = None;
        s2sdk::__s2sdk_GetClientHealth = None;
        s2sdk::__s2sdk_SetClientHealth = None;
    }
}

#[test]
fn owned_properties_restore_only_to_the_original_present_player() {
    let original = crate::game::LivePlayer {
        slot: 2,
        controller_handle: 10,
        pawn_handle: 20,
    };
    assert_eq!(super::owned_value_to_restore(Some(100), original, Some(original)), Some(100));
    assert_eq!(super::owned_value_to_restore::<i32>(None, original, Some(original)), None);
    for current in [
        None,
        Some(crate::game::LivePlayer { slot: 3, ..original }),
        Some(crate::game::LivePlayer { pawn_handle: 21, ..original }),
        Some(crate::game::LivePlayer {
            controller_handle: 11,
            ..original
        }),
    ] {
        assert_eq!(super::owned_value_to_restore(Some(100), original, current), None);
    }
}

#[test]
fn devour_leases_enable_rolling_attack_gate_protect_camera_lease_and_restore_weapon_ticks() {
    use crate::s2sdk;
    use std::sync::Mutex;

    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();

    static PRIMARY_TICK: AtomicI64 = AtomicI64::new(500);
    static SECONDARY_TICK: AtomicI64 = AtomicI64::new(500);
    static LAST_CALLED: Mutex<()> = Mutex::new(());
    let _guard = LAST_CALLED.lock().unwrap();
    PRIMARY_TICK.store(500, Ordering::Relaxed);
    SECONDARY_TICK.store(500, Ordering::Relaxed);

    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            unsafe {
                s2sdk::__s2sdk_GetClientActiveWeapon = None;
                s2sdk::__s2sdk_IsValidEntHandle = None;
                s2sdk::__s2sdk_EntHandleToEntPointer = None;
                s2sdk::__s2sdk_EntPointerToEntHandle = None;
                s2sdk::__s2sdk_GetEntityOwner = None;
                s2sdk::__s2sdk_GetEntityClassname = None;
                s2sdk::__s2sdk_GetGameTickCount = None;
                s2sdk::__s2sdk_GetClientButtons = None;
                s2sdk::__s2sdk_GetEntSchema2 = None;
                s2sdk::__s2sdk_SetEntSchema2 = None;
            }
        }
    }
    let _reset = Reset;

    unsafe extern "C" fn active_weapon(_: i32) -> i32 {
        30
    }
    unsafe extern "C" fn valid(h: i32) -> bool {
        h == 30
    }
    unsafe extern "C" fn to_ptr(h: i32) -> usize {
        h as usize
    }
    unsafe extern "C" fn to_handle(p: usize) -> i32 {
        p as i32
    }
    unsafe extern "C" fn owner(_: i32) -> i32 {
        20
    }
    unsafe extern "C" fn classname(_: i32) -> plugify::Str {
        plugify::Str::from_str("weapon_glock")
    }
    unsafe extern "C" fn tick_count() -> i32 {
        1000
    }
    unsafe extern "C" fn buttons(_: i32, _: i32) -> u64 {
        0
    }
    unsafe extern "C" fn get_schema(_: usize, _class: &plugify::Str, field: &plugify::Str, _: i32) -> i64 {
        match field.as_str() {
            "m_iClip1" => 20,
            "m_bInReload" => 0,
            "m_nNextPrimaryAttackTick" => PRIMARY_TICK.load(Ordering::Relaxed),
            "m_nNextSecondaryAttackTick" => SECONDARY_TICK.load(Ordering::Relaxed),
            _ => 0,
        }
    }
    unsafe extern "C" fn set_schema(_: usize, _class: &plugify::Str, field: &plugify::Str, value: i64, _: bool, _: i32) {
        match field.as_str() {
            "m_nNextPrimaryAttackTick" => PRIMARY_TICK.store(value, Ordering::Relaxed),
            "m_nNextSecondaryAttackTick" => SECONDARY_TICK.store(value, Ordering::Relaxed),
            _ => {}
        }
    }

    unsafe {
        s2sdk::__s2sdk_GetClientActiveWeapon = Some(active_weapon);
        s2sdk::__s2sdk_IsValidEntHandle = Some(valid);
        s2sdk::__s2sdk_EntHandleToEntPointer = Some(to_ptr);
        s2sdk::__s2sdk_EntPointerToEntHandle = Some(to_handle);
        s2sdk::__s2sdk_GetEntityOwner = Some(owner);
        s2sdk::__s2sdk_GetEntityClassname = Some(classname);
        s2sdk::__s2sdk_GetGameTickCount = Some(tick_count);
        s2sdk::__s2sdk_GetClientButtons = Some(buttons);
        s2sdk::__s2sdk_GetEntSchema2 = Some(get_schema);
        s2sdk::__s2sdk_SetEntSchema2 = Some(set_schema);
    }

    let mut tracker = funrounds_core::PlayerTracker::default();
    let _ = tracker.connect(0);
    let identity = tracker.spawn(0, 1, 20).unwrap();
    let player = crate::game::LivePlayer {
        slot: 0,
        controller_handle: 10,
        pawn_handle: 20,
    };
    let round = v2::RoundController::new(None, funrounds_core::Capabilities::default())
        .unwrap()
        .generation();
    let mode =
        crate::runtime::parse_test_config(r#"{"modes":[{"id":"devour-test","enabled":true,"name":"Devour Test","description":"Devour gate test"}]}"#)
            .unwrap()
            .modes
            .remove(0);
    let state = resolved(&mode);
    let view = super::view::ViewEffects::capture(player, identity, round, state.visual).unwrap();
    let mut effect = super::Effect {
        attributes: funrounds_core::LifeAttributes {
            health: 100,
            armor: 0,
            helmet: false,
        },
        mode_id: "test".into(),
        identity,
        round,
        state,
        layers: Default::default(),
        landed_grounded: None,
        footsteps_suppressed: false,
        player,
        health: 100,
        armor: 0,
        max_health: None,
        max_health_restore: None,
        helmet: false,
        gravity: 1.0,
        gravity_written: None,
        gravity_relinquished: false,
        temporary_movement: None,
        movement_hold: None,
        ice_view: None,
        attack_hold_until: None,
        movement_wait_for_release: 0,
        was_on_ladder: false,
        speed: 1.0,
        base_speed: 1.0,
        speed_written: None,
        overlay_speed_sync: false,
        speed_relinquished: false,
        movement_scale: None,
        devour_speed_scale: None,
        round_movement: Default::default(),
        blocks_move_input: false,
        next_decay: 0.0,
        overlay_body_restore_pending: false,
        unfinished_recomposition: None,
        color: None,
        replacement: None,
        overlay_weapons: Vec::new(),
        overlay_ground_knives: Vec::new(),
        birth_ground_knives: 0,
        drawn_loadout_weapons: Vec::new(),
        vital_restores: None,
        retirement: Default::default(),
        pending_loadout: None,
        ground_knife_origin: None,
        upgraded_weapon: None,
        translucent: None,
        ghost: None,
        view,
        third_person: super::third_person::ThirdPerson::default(),
        leases: Default::default(),
        chicken_body: Default::default(),
        timed_chicken: None,
        potato_mine: None,
        mine_retiring: false,
        mine_inspect: Default::default(),
        mine_disguise: None,
        mine_movement: Default::default(),
        mine_scale: None,
        launcher: Default::default(),
        weapon_rules: super::weapon_rules::WeaponRules::default(),
    };

    assert!(effect.full_attack_gate(10.0).is_none());
    assert!(effect.acquire_devour_leases());
    assert!(matches!(
        effect.full_attack_gate(10.0),
        Some(super::weapon_rules::FullAttackGate::Rolling(crate::fault::Mechanism::Devour))
    ));
    assert_eq!(PRIMARY_TICK.load(Ordering::Relaxed), 1256);
    assert_eq!(SECONDARY_TICK.load(Ordering::Relaxed), 1256);

    // restore_camera must not release Devour's Camera lease when Effect.third_person is clean.
    effect.restore_camera().unwrap();
    assert_eq!(
        effect.leases.held(effect.lease_task(), super::Resource::Camera).map(|l| l.owner),
        Some(crate::fault::Mechanism::Devour)
    );

    effect.release_devour_leases();
    assert!(effect.full_attack_gate(10.0).is_none());
    assert_eq!(PRIMARY_TICK.load(Ordering::Relaxed), 500);
    assert_eq!(SECONDARY_TICK.load(Ordering::Relaxed), 500);
    assert!(effect.leases.held(effect.lease_task(), super::Resource::Camera).is_none());
}
