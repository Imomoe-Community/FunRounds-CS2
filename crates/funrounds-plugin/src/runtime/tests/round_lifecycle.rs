// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;

#[test]
fn one_end_retires_nvg_and_unregisters_other_entries_without_a_frame() {
    use crate::s2sdk::{self, ConCommandCallback, EventCallback, EventHookError, HookMode};
    use std::sync::{Mutex, atomic::Ordering};

    static REMOVED: Mutex<Vec<(String, bool)>> = Mutex::new(Vec::new());
    unsafe extern "C" fn retire(handle: i32) {
        REMOVED.lock().unwrap().push((format!("volume:{handle}"), crate::callbacks_active()));
    }
    unsafe extern "C" fn valid(handle: i32) -> bool {
        handle == 42
    }
    unsafe extern "C" fn remove_command(name: &plugify::Str, _: ConCommandCallback) -> bool {
        REMOVED.lock().unwrap().push((name.to_string(), crate::callbacks_active()));
        true
    }
    unsafe extern "C" fn unhook(name: &plugify::Str, _: EventCallback, mode: HookMode) -> EventHookError {
        REMOVED.lock().unwrap().push((format!("{name}:{mode:?}"), crate::callbacks_active()));
        EventHookError::Okay
    }

    let _serial = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    let _sdk = install_deferred_equipment_imports();
    let _end_imports = unsafe {
        mock_imports! {
            imomoe_native_base::__imomoe_native_base_RetirePrivateVolume = retire;
            s2sdk::__s2sdk_IsValidEntHandle = valid;
            s2sdk::__s2sdk_RemoveCommand = remove_command;
            s2sdk::__s2sdk_UnhookEvent = unhook;
        }
    };
    let mut runtime = running_chicken_runtime(r#"{"modes":[{"id":"test","enabled":true,"name":"Test","description":"Test"}]}"#, "test");
    runtime.night_vision.track_active_volume(
        LivePlayer {
            slot: 2,
            controller_handle: 102,
            pawn_handle: 200,
        },
        42,
    );
    *crate::RUNTIME.lock().unwrap() = Some(runtime);
    crate::ACTIVE.store(true, Ordering::Release);
    let command = crate::commands::NAMES.iter().position(|name| *name == "fr_status").unwrap();
    let event = crate::EVENTS.iter().position(|name| *name == "round_prestart").unwrap();
    crate::COMMANDS.store(1 << command, Ordering::Release);
    crate::HOOKS.store(1 << event, Ordering::Release);

    crate::end().unwrap();
    assert!(s2sdk::IsValidEntHandle(42), "engine deletion is still deferred");
    assert!(crate::RUNTIME.lock().unwrap().is_none());
    assert!(!crate::callbacks_active());
    assert_eq!(crate::COMMANDS.load(Ordering::Acquire), 0);
    assert_eq!(crate::HOOKS.load(Ordering::Acquire), 0);
    assert_eq!(
        std::mem::take(&mut *REMOVED.lock().unwrap()),
        [
            ("volume:42".into(), false),
            ("fr_status".into(), false),
            ("round_prestart:Pre".into(), false)
        ]
    );
}

fn mine_runtime(trigger_teammates: bool) -> Runtime {
    let option = if trigger_teammates { r#","trigger_teammates":true"# } else { "" };
    running_chicken_runtime_with_capabilities(
        &format!(
            r#"{{"modes":[{{"id":"mine","enabled":true,"name":"Mine","description":"Potato mine lifecycle",
            "abilities":{{"potato_mine":{{"team":"all","arm_seconds":1,"radius":180,"damage":180{option}}}}}}}]}}"#
        ),
        "mine",
        funrounds_core::Capabilities {
            potato_mine: true,
            bomb_tracking: true,
            health: true,
            armor: true,
            helmet: true,
            gravity: true,
            speed: true,
            ..Default::default()
        },
    )
}

fn capture_mine_effect(runtime: &mut Runtime, slot: i32) -> crate::effects::Effect {
    let mode = runtime.controller.current_mode().unwrap().clone();
    let player = LivePlayer::resolve(slot).unwrap();
    let task = runtime.combat_task(player).unwrap();
    super::test_effect(player, task.player, task.round, &mode, super::test_attributes(&mode, &mut runtime.rng)).unwrap()
}

#[test]
fn potato_mine_uses_fresh_knife_inspect_and_releases_movement_and_weapon_on_exit() {
    use crate::s2sdk;
    use std::sync::{
        Mutex,
        atomic::{AtomicBool, AtomicI32, Ordering::Relaxed},
    };

    static INSPECT: AtomicI32 = AtomicI32::new(0);
    static KNIFE: AtomicBool = AtomicBool::new(false);
    static WEAPON: AtomicI32 = AtomicI32::new(123);
    static DEADLINES: Mutex<[[i64; 2]; 2]> = Mutex::new([[90, 92], [100, 104]]);
    static FROZEN: AtomicBool = AtomicBool::new(false);
    static ACCEPT_VELOCITY: AtomicBool = AtomicBool::new(true);
    static VELOCITY: Mutex<plugify::Vec3> = Mutex::new(plugify::Vec3 { x: 10.0, y: 20.0, z: 30.0 });

    unsafe extern "C" fn inspect(_: i32) -> i32 {
        INSPECT.load(Relaxed)
    }
    unsafe extern "C" fn class(handle: i32) -> plugify::Str {
        if handle == 123 && KNIFE.load(Relaxed) {
            plugify::Str::from_str("weapon_knife")
        } else {
            unsafe { takeover_class(handle) }
        }
    }
    unsafe extern "C" fn active_weapon(slot: i32) -> i32 {
        if slot == 2 { WEAPON.load(Relaxed) } else { -1 }
    }
    unsafe extern "C" fn owner(handle: i32) -> i32 {
        if handle == 124 { 200 } else { unsafe { takeover_entity_owner(handle) } }
    }
    unsafe extern "C" fn valid(handle: i32) -> bool {
        handle == 124 || unsafe { takeover_valid(handle) }
    }
    unsafe extern "C" fn buttons(_: i32, _: i32) -> u64 {
        0
    }
    fn deadline(entity: usize, class: &plugify::Str, field: &plugify::Str) -> Option<(usize, usize)> {
        if !(123..=124).contains(&entity) || class.as_str() != "CBasePlayerWeapon" {
            return None;
        }
        let axis = match field.as_str() {
            "m_nNextPrimaryAttackTick" => 0,
            "m_nNextSecondaryAttackTick" => 1,
            _ => return None,
        };
        Some((entity - 123, axis))
    }
    unsafe extern "C" fn get(entity: usize, class: &plugify::Str, field: &plugify::Str, offset: i32) -> i64 {
        if let Some((weapon, axis)) = deadline(entity, class, field) {
            DEADLINES.lock().unwrap()[weapon][axis]
        } else if field.as_str() == "m_iClip1" && (123..=124).contains(&entity) {
            if entity == 123 { -1 } else { 7 }
        } else {
            unsafe { takeover_get_schema(entity, class, field, offset) }
        }
    }
    unsafe extern "C" fn set(entity: usize, class: &plugify::Str, field: &plugify::Str, value: i64, replicate: bool, offset: i32) {
        if let Some((weapon, axis)) = deadline(entity, class, field) {
            assert!(replicate);
            DEADLINES.lock().unwrap()[weapon][axis] = value;
        } else {
            unsafe { takeover_set_schema(entity, class, field, value, replicate, offset) };
        }
    }
    unsafe extern "C" fn movement(pawn: i32) -> s2sdk::MoveType {
        if pawn == 200 && FROZEN.load(Relaxed) {
            s2sdk::MoveType::None
        } else {
            s2sdk::MoveType::Walk
        }
    }
    unsafe extern "C" fn move_type(pawn: i32, value: s2sdk::MoveType) {
        assert_eq!(pawn, 200, "cleanup only writes the captured pawn");
        FROZEN.store(value == s2sdk::MoveType::None, Relaxed);
    }
    unsafe extern "C" fn velocity(_: i32) -> plugify::Vec3 {
        *VELOCITY.lock().unwrap()
    }
    unsafe extern "C" fn set_velocity(pawn: i32, value: &plugify::Vec3) {
        assert_eq!(pawn, 200);
        if ACCEPT_VELOCITY.load(Relaxed) {
            *VELOCITY.lock().unwrap() = *value;
        }
    }

    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _guard = TestImportsGuard;
    crate::test_support::init_plugify_strings();
    unsafe { install_takeover_imports() };
    let _mine_imports = unsafe {
        mock_imports! {
            imomoe_native_base::__imomoe_native_base_GetLookAtWeaponButtonState = inspect;
            s2sdk::__s2sdk_GetClientTeam = chicken_test_team;
            s2sdk::__s2sdk_GetEntityClassname = class;
            s2sdk::__s2sdk_GetClientActiveWeapon = active_weapon;
            s2sdk::__s2sdk_GetClientButtons = buttons;
            s2sdk::__s2sdk_GetEntityOwner = owner;
            s2sdk::__s2sdk_IsValidEntHandle = valid;
            s2sdk::__s2sdk_GetEntSchema2 = get;
            s2sdk::__s2sdk_SetEntSchema2 = set;
            s2sdk::__s2sdk_GetEntityAbsOrigin = takeover_entity_origin;
            s2sdk::__s2sdk_SetEntityMoveType = move_type;
            s2sdk::__s2sdk_GetEntityMoveType = movement;
            s2sdk::__s2sdk_SetEntityAbsVelocity = set_velocity;
            s2sdk::__s2sdk_GetEntityAbsVelocity = velocity;
        }
    };
    TAKEOVER_PAWN.store(200, Relaxed);
    TAKEOVER_SECOND_PAWN.store(0, Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Relaxed);

    for exit in ["death", "round end", "disconnect", "clear", "overlay revocation", "velocity refusal"] {
        TAKEOVER_PLAYER_ALIVE.store(true, Relaxed);
        TAKEOVER_LIFE_STATE.store(0, Relaxed);
        TAKEOVER_HEALTH.store(100, Relaxed);
        WEAPON.store(123, Relaxed);
        *DEADLINES.lock().unwrap() = [[90, 92], [100, 104]];
        *VELOCITY.lock().unwrap() = plugify::Vec3 { x: 10.0, y: 20.0, z: 30.0 };
        let mut runtime = mine_runtime(false);
        assert!(
            !super::test_mode_state(runtime.controller.current_mode().unwrap())
                .mechanisms
                .potato_mine
                .unwrap()
                .trigger_teammates
        );
        let key = runtime.controller.round_key(2);
        assert!(runtime.controller.start_round(key, false, &mut runtime.rng));
        let effect = capture_mine_effect(&mut runtime, 2);
        runtime.effects.insert(2, effect);

        KNIFE.store(true, Relaxed);
        INSPECT.store(0, Relaxed);
        assert!(runtime.update_potato_mines(2, 8.0).is_empty());
        INSPECT.store(1, Relaxed);
        assert!(runtime.update_potato_mines(3, 8.0).is_empty(), "cannot activate in freeze time");
        assert!(runtime.controller.freeze_end(key));
        assert!(
            runtime.update_potato_mines(4, 9.0).is_empty(),
            "holding F across freeze end is not a fresh press"
        );
        INSPECT.store(0, Relaxed);
        runtime.update_potato_mines(5, 9.0);
        KNIFE.store(false, Relaxed);
        INSPECT.store(1, Relaxed);
        assert!(runtime.update_potato_mines(6, 9.0).is_empty(), "firearm inspect does not root");
        KNIFE.store(true, Relaxed);
        assert!(
            runtime.update_potato_mines(7, 9.0).is_empty(),
            "switching weapons during the same press does not root"
        );
        assert!(runtime.effects[&2].potato_mine.is_none());
        assert!(!FROZEN.load(Relaxed));
        INSPECT.store(0, Relaxed);
        runtime.update_potato_mines(8, 9.0);
        INSPECT.store(1, Relaxed);
        assert!(matches!(runtime.update_potato_mines(9, 9.0).as_slice(), [EngineAction::Presentation(_, player)] if player.slot == 2));

        ACCEPT_VELOCITY.store(exit != "velocity refusal", Relaxed);
        runtime.effects.get_mut(&2).unwrap().root_mine_movement_fixture(9.0, 1.0).unwrap();
        assert!(FROZEN.load(Relaxed), "{exit}");
        let expected = if exit == "velocity refusal" { [10.0, 20.0, 30.0] } else { [0.0; 3] };
        assert_eq!(*VELOCITY.lock().unwrap(), plugify::Vec3::from(expected));
        assert!(runtime.blocks_target_attack(200));
        let round = runtime.controller.generation();
        let effect = runtime.effects.get_mut(&2).unwrap();
        effect.update_view(9.5, round).unwrap();
        let blocked = i64::from(unsafe { takeover_tick() }) + 256;
        assert_eq!(DEADLINES.lock().unwrap()[0], [blocked; 2]);
        WEAPON.store(124, Relaxed);
        effect.release_inactive_weapon_gates(round, 9.5).unwrap();
        effect.update_view(9.5, round).unwrap();
        assert_eq!(*DEADLINES.lock().unwrap(), [[90, 92], [blocked; 2]]);
        match exit {
            "death" => {
                TAKEOVER_PLAYER_ALIVE.store(false, Relaxed);
                TAKEOVER_LIFE_STATE.store(2, Relaxed);
                runtime.track_player_death(2);
                runtime.retire_effect(2);
            }
            "round end" => runtime.cleanup_round_effects(true),
            "disconnect" => runtime.forget_player(2),
            "clear" | "velocity refusal" => runtime.cleanup_effects(false),
            "overlay revocation" => {
                let player = LivePlayer::resolve(2).unwrap();
                let task = runtime.combat_task(player).unwrap();
                runtime.prepare_birth(task);
                let mut override_pack = v2::CapabilityPack::default();
                override_pack.mechanisms.potato_mine = v2::OptionalOverride::Clear;
                runtime
                    .set_player_pack(task, v2::OverlayPriority::TimedBuff, 0, Some(override_pack), 9.5)
                    .unwrap();
                let effect = runtime.effects.get_mut(&2).unwrap();
                assert!(effect.presentation_needs_update(9.5));
                effect.update_presentation(|| true).unwrap();
                assert!(effect.recipe_resource_free(super::super::leases::Resource::Movement));
                assert!(!effect.presentation_needs_update(9.5));
            }
            _ => unreachable!(),
        }
        assert!(!FROZEN.load(Relaxed), "{exit} must restore Walk");
        assert_eq!(*DEADLINES.lock().unwrap(), [[90, 92], [100, 104]], "{exit}");
        assert!(!runtime.blocks_target_attack(200));
    }
    ACCEPT_VELOCITY.store(true, Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Relaxed);
    TAKEOVER_LIFE_STATE.store(0, Relaxed);
    TAKEOVER_PAWN.store(0, Relaxed);
}

#[test]
fn potato_mine_contact_and_active_inspect_share_one_claim_and_use_live_rules() {
    exercise_potato_mine_contact(false);
}

#[test]
fn regranted_potato_mine_retires_its_old_fuse_and_invalidates_its_queued_blast() {
    exercise_potato_mine_contact(true);
}

fn exercise_potato_mine_contact(regrant_test: bool) {
    use crate::s2sdk;
    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
    static OPPOSITE_TEAM: AtomicBool = AtomicBool::new(false);
    static FREE_FOR_ALL: AtomicBool = AtomicBool::new(false);
    static FRIENDLY_FIRE: AtomicBool = AtomicBool::new(false);
    static OCCLUDED: AtomicBool = AtomicBool::new(false);
    static TARGET_ALIVE: AtomicBool = AtomicBool::new(true);
    static INSPECT: AtomicBool = AtomicBool::new(false);
    static ROOTED: AtomicBool = AtomicBool::new(false);
    static REFUSE_RESTORE: AtomicBool = AtomicBool::new(false);

    unsafe extern "C" fn movement(_: i32) -> s2sdk::MoveType {
        if ROOTED.load(Ordering::Relaxed) {
            s2sdk::MoveType::None
        } else {
            s2sdk::MoveType::Walk
        }
    }
    unsafe extern "C" fn set_movement(_: i32, movement: s2sdk::MoveType) {
        if movement != s2sdk::MoveType::Walk || !REFUSE_RESTORE.load(Ordering::Relaxed) {
            ROOTED.store(movement == s2sdk::MoveType::None, Ordering::Relaxed);
        }
    }
    unsafe extern "C" fn velocity(_: i32) -> plugify::Vec3 {
        plugify::Vec3::default()
    }
    unsafe extern "C" fn set_velocity(_: i32, _: &plugify::Vec3) {}
    static TARGET_DISTANCE: AtomicI32 = AtomicI32::new(0);

    unsafe extern "C" fn inspect(pawn: i32) -> i32 {
        i32::from(pawn == 200 && INSPECT.load(Ordering::Relaxed))
    }

    unsafe extern "C" fn alive(slot: i32) -> bool {
        if slot == 5 {
            TARGET_ALIVE.load(Ordering::Relaxed)
        } else {
            unsafe { takeover_alive(slot) }
        }
    }

    unsafe extern "C" fn health(slot: i32) -> i32 {
        if slot == 5 && !TARGET_ALIVE.load(Ordering::Relaxed) {
            0
        } else {
            unsafe { takeover_health(slot) }
        }
    }

    unsafe extern "C" fn origin(handle: i32) -> plugify::Vec3 {
        let x = if handle == 201 {
            TARGET_DISTANCE.load(Ordering::Relaxed) as f32
        } else {
            0.0
        };
        // Match the explosion height to exercise exact radius equality.
        plugify::Vec3 {
            x,
            y: 0.0,
            z: if x == 0.0 { 0.0 } else { 8.0 },
        }
    }

    unsafe extern "C" fn trace(
        _: &plugify::Vec3,
        end: &plugify::Vec3,
        _: i32,
        _: i32,
        at: &mut plugify::Vec3,
        fraction: &mut f64,
        hit: &mut bool,
        _: &mut i32,
        _: &mut bool,
    ) -> bool {
        *at = *end;
        *hit = OCCLUDED.load(Ordering::Relaxed);
        *fraction = if *hit { 0.5 } else { 1.0 };
        true
    }

    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == 5 && OPPOSITE_TEAM.load(Ordering::Relaxed) {
            s2sdk::CSTeam::CT
        } else {
            s2sdk::CSTeam::T
        }
    }

    unsafe extern "C" fn find(name: &plugify::Str) -> u64 {
        match name.as_str() {
            "mp_teammates_are_enemies" => 1,
            "mp_friendlyfire" => 2,
            _ => u16::MAX.into(),
        }
    }

    unsafe extern "C" fn get(handle: u64) -> plugify::Str {
        let enabled = match handle {
            1 => &FREE_FOR_ALL,
            2 => &FRIENDLY_FIRE,
            _ => unreachable!(),
        };
        plugify::Str::from_str(if enabled.load(Ordering::Relaxed) { "1" } else { "0" })
    }

    unsafe extern "C" fn valid(handle: i32) -> bool {
        handle == 201 || unsafe { takeover_valid(handle) }
    }

    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    let _guard = TestImportsGuard;
    unsafe { install_takeover_imports() };
    let _mine = unsafe {
        mock_imports! {
            imomoe_native_base::__imomoe_native_base_GetLookAtWeaponButtonState = inspect;
            s2sdk::__s2sdk_GetClientTeam = team;
            s2sdk::__s2sdk_GetEntityAbsOrigin = origin;
            s2sdk::__s2sdk_IsClientAlive = alive;
            s2sdk::__s2sdk_GetClientHealth = health;
            s2sdk::__s2sdk_TraceLine = trace;
            s2sdk::__s2sdk_IsValidEntHandle = valid;
            s2sdk::__s2sdk_FindConVar = find;
            s2sdk::__s2sdk_GetConVarValue = get;
            s2sdk::__s2sdk_GetEntityMoveType = movement; s2sdk::__s2sdk_SetEntityMoveType = set_movement;
            s2sdk::__s2sdk_GetEntityAbsVelocity = velocity; s2sdk::__s2sdk_SetEntityAbsVelocity = set_velocity;
        }
    };
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_SECOND_PAWN.store(201, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_HEALTH.store(100, Ordering::Relaxed);

    for (distance, press, trigger_teammates, enemy, ffa, ff, occluded, live, detonates) in [
        (0, false, false, false, false, false, false, true, false),
        (0, false, false, true, false, false, false, true, true),
        (0, false, false, false, true, false, false, true, true),
        (0, false, true, false, false, false, false, true, true),
        (0, true, false, false, false, false, false, true, false),
        (0, true, false, true, false, false, false, true, true),
        (179, true, false, true, false, false, false, true, true),
        (180, true, false, true, false, false, false, true, false),
        (181, true, false, true, false, false, false, true, false),
        (90, true, false, true, false, false, true, true, false),
        (90, true, false, true, false, false, false, false, false),
        (90, true, true, false, false, false, false, true, false),
        (90, true, false, false, true, false, false, true, true),
        (90, true, false, false, false, true, false, true, true),
        (90, false, false, false, false, true, false, true, false),
    ] {
        if regrant_test && !(distance == 0 && enemy && !press) {
            continue;
        }
        TARGET_DISTANCE.store(distance, Ordering::Relaxed);
        OPPOSITE_TEAM.store(enemy, Ordering::Relaxed);
        FREE_FOR_ALL.store(false, Ordering::Relaxed);
        FRIENDLY_FIRE.store(false, Ordering::Relaxed);
        OCCLUDED.store(occluded, Ordering::Relaxed);
        TARGET_ALIVE.store(true, Ordering::Relaxed);
        INSPECT.store(false, Ordering::Relaxed);
        TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
        TAKEOVER_LIFE_STATE.store(0, Ordering::Relaxed);
        let mut runtime = mine_runtime(trigger_teammates);
        runtime.players.connect(5);
        runtime.players.spawn(5, 1, 201).unwrap();
        runtime.controllers.insert(5, 105);
        for slot in [2, 5] {
            let mut effect = capture_mine_effect(&mut runtime, slot);
            effect.potato_mine = Some(crate::runtime::potato_mine::Fuse::rooted_at(0.0, 1.0));
            runtime.effects.insert(slot, effect);
        }
        if regrant_test {
            REFUSE_RESTORE.store(false, Ordering::Relaxed);
            runtime.effects.get_mut(&2).unwrap().root_mine_movement_fixture(0.0, 1.0).unwrap();
        }

        let source_actions = |actions: Vec<EngineAction>| {
            actions
                .into_iter()
                .filter(|action| matches!(action, EngineAction::PotatoMine(blast) if blast.source.slot == 2))
                .collect::<Vec<_>>()
        };
        assert!(source_actions(runtime.update_potato_mines(1, 0.5)).is_empty());
        TARGET_ALIVE.store(live, Ordering::Relaxed);
        if distance > 0 {
            INSPECT.store(true, Ordering::Relaxed);
            assert!(source_actions(runtime.update_potato_mines(2, 0.75)).is_empty(), "F while arming");
            assert!(
                source_actions(runtime.update_potato_mines(3, 1.0)).is_empty(),
                "held F is not queued when armed"
            );
            if ffa || ff {
                // Read the effective values, even when they change within the same round.
                TARGET_DISTANCE.store(200, Ordering::Relaxed);
                FREE_FOR_ALL.store(ffa, Ordering::Relaxed);
                FRIENDLY_FIRE.store(ff, Ordering::Relaxed);
                INSPECT.store(false, Ordering::Relaxed);
                runtime.update_potato_mines(4, 1.1);
                INSPECT.store(true, Ordering::Relaxed);
                assert!(source_actions(runtime.update_potato_mines(5, 1.2)).is_empty(), "no target in range");
                TARGET_DISTANCE.store(distance, Ordering::Relaxed);
                assert!(source_actions(runtime.update_potato_mines(6, 1.3)).is_empty(), "no retry while held");
                FREE_FOR_ALL.store(false, Ordering::Relaxed);
                FRIENDLY_FIRE.store(false, Ordering::Relaxed);
                INSPECT.store(false, Ordering::Relaxed);
                runtime.update_potato_mines(7, 1.4);
                INSPECT.store(true, Ordering::Relaxed);
                assert!(
                    source_actions(runtime.update_potato_mines(8, 1.5)).is_empty(),
                    "turning off FFA/FF excludes teammates again"
                );
            }
        }
        INSPECT.store(false, Ordering::Relaxed);
        runtime.update_potato_mines(9, if distance == 0 { 0.9 } else { 1.6 });
        FREE_FOR_ALL.store(ffa, Ordering::Relaxed);
        FRIENDLY_FIRE.store(ff, Ordering::Relaxed);
        INSPECT.store(press, Ordering::Relaxed);
        let before = source_actions(runtime.update_potato_mines(10, 1.7));
        if regrant_test {
            let [stale] = before.as_slice() else {
                panic!("mine must claim exactly one blast")
            };
            assert!(runtime.action_valid(stale));
            let task = runtime.combat_task(LivePlayer::resolve(2).unwrap()).unwrap();
            runtime.prepare_birth(task);
            let mut clear = v2::CapabilityPack::default();
            clear.mechanisms.potato_mine = v2::OptionalOverride::Clear;
            let layer = v2::OverlayPriority::TimedBuff;
            runtime.set_player_pack(task, layer, 0, Some(clear), 1.7).unwrap();
            assert!(!runtime.action_valid(stale));
            runtime.set_player_pack(task, layer, 0, None, 1.7).unwrap();
            assert!(!runtime.action_valid(stale), "a grant returning does not reauthorize an old blast");
            let effect = runtime.effects.get_mut(&2).unwrap();
            assert!(effect.state.mechanisms.potato_mine.is_some() && effect.presentation_needs_update(1.7));
            REFUSE_RESTORE.store(true, Ordering::Relaxed);
            assert!(effect.update_presentation(|| true).is_err());
            assert!(effect.mine_retiring() && effect.presentation_needs_update(1.7));
            assert!(!effect.recipe_resource_free(super::super::leases::Resource::Movement));
            REFUSE_RESTORE.store(false, Ordering::Relaxed);
            effect.update_presentation(|| true).unwrap();
            assert!(!effect.mine_retiring() && effect.potato_mine.is_none());
            assert!(effect.recipe_resource_free(super::super::leases::Resource::Movement));
            assert!(!ROOTED.load(Ordering::Relaxed));
            effect.root_mine_movement_fixture(1.8, 1.0).unwrap();
            let fresh = source_actions(runtime.update_potato_mines(11, 3.0));
            assert!(matches!(fresh.as_slice(), [new] if runtime.action_valid(new)));
            assert!(!runtime.action_valid(stale));
            continue;
        }
        TAKEOVER_PLAYER_ALIVE.store(false, Ordering::Relaxed);
        TAKEOVER_HEALTH.store(0, Ordering::Relaxed);
        TAKEOVER_LIFE_STATE.store(2, Ordering::Relaxed);
        runtime.track_player_death(2);

        assert_eq!(
            before.len(),
            usize::from(detonates),
            "distance={distance} F={press} touch_teammates={trigger_teammates} enemy={enemy} FFA={ffa} FF={ff} occluded={occluded} alive={live}"
        );
        if let Some(action) = before.first() {
            assert!(
                runtime.action_valid(action),
                "blast claimed by the same pawn survives death before dispatch"
            );
        }
        assert!(runtime.engine_actions.is_empty(), "external death must not enqueue another blast");
        assert!(source_actions(runtime.update_potato_mines(10, 1.7)).is_empty());
        assert!(source_actions(runtime.update_potato_mines(11, 1.8)).is_empty());
        TAKEOVER_HEALTH.store(100, Ordering::Relaxed);
    }

    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_LIFE_STATE.store(0, Ordering::Relaxed);
    TAKEOVER_SECOND_PAWN.store(0, Ordering::Relaxed);
}

#[test]
fn ice_freeze_owns_view_movement_and_fire_until_the_first_valid_exit() {
    use crate::{game::FROZEN_VIEW, runtime::leases::Resource, s2sdk};
    use std::sync::{
        Mutex,
        atomic::{AtomicBool, AtomicI32, AtomicI64, AtomicU64, Ordering::Relaxed},
    };

    static FLAGS: AtomicI64 = AtomicI64::new(1);
    static FROZEN: AtomicBool = AtomicBool::new(false);
    static TARGET_WEAPON: AtomicI32 = AtomicI32::new(123);
    static INSPECT: AtomicBool = AtomicBool::new(false);
    static TARGET_BUTTONS: AtomicU64 = AtomicU64::new(0);
    static CASTER_ATTACK: AtomicBool = AtomicBool::new(false);
    static GATE: AtomicBool = AtomicBool::new(false);
    static SPEED: AtomicU64 = AtomicU64::new(1.0f64.to_bits());
    static DEADLINES: Mutex<[[i64; 2]; 3]> = Mutex::new([[90, 92], [100, 104], [110, 112]]);

    unsafe extern "C" fn valid(handle: i32) -> bool {
        matches!(handle, 124 | 125) || unsafe { takeover_valid(handle) }
    }
    unsafe extern "C" fn owner(handle: i32) -> i32 {
        match handle {
            123 | 124 => 200,
            125 => 500,
            _ => -1,
        }
    }
    unsafe extern "C" fn weapon(slot: i32) -> i32 {
        match slot {
            2 => TARGET_WEAPON.load(Relaxed),
            5 => 125,
            _ => -1,
        }
    }
    unsafe extern "C" fn class(handle: i32) -> plugify::Str {
        match handle {
            124 => plugify::Str::from_str("weapon_ak47"),
            125 => plugify::Str::from_str("weapon_taser"),
            _ => unsafe { takeover_class(handle) },
        }
    }
    unsafe extern "C" fn definition(handle: i32) -> u16 {
        match handle {
            123 => 1, // Deagle, matching takeover_class.
            124 => 7,
            125 => 31,
            _ => 0,
        }
    }
    fn deadline(entity: usize, field: &str) -> Option<(usize, usize)> {
        if !(123..=125).contains(&entity) {
            return None;
        }
        let axis = match field {
            "m_nNextPrimaryAttackTick" => 0,
            "m_nNextSecondaryAttackTick" => 1,
            _ => return None,
        };
        Some((entity - 123, axis))
    }
    unsafe extern "C" fn get(entity: usize, class: &plugify::Str, field: &plugify::Str, offset: i32) -> i64 {
        match (entity, field.as_str()) {
            (200, "m_fFlags") => FLAGS.load(Relaxed),
            (200, "m_pCollision") => 700,
            (123..=125, "m_iClip1") => 10,
            (_, field_name) => match deadline(entity, field_name) {
                Some((weapon, axis)) => DEADLINES.lock().unwrap()[weapon][axis],
                None => unsafe { takeover_get_schema(entity, class, field, offset) },
            },
        }
    }
    unsafe extern "C" fn set(entity: usize, _: &plugify::Str, field: &plugify::Str, value: i64, replicate: bool, _: i32) {
        match (entity, field.as_str()) {
            (200, "m_fFlags") => {
                assert!(replicate);
                FLAGS.store(value, Relaxed);
            }
            (_, field) => {
                let Some((weapon, axis)) = deadline(entity, field) else { return };
                assert!(replicate);
                DEADLINES.lock().unwrap()[weapon][axis] = value;
            }
        }
    }
    unsafe extern "C" fn get_speed(_: usize, _: &plugify::Str, _: &plugify::Str, _: i32) -> f64 {
        f64::from_bits(SPEED.load(Relaxed))
    }
    unsafe extern "C" fn set_speed(_: usize, _: &plugify::Str, _: &plugify::Str, value: f64, _: bool, _: i32) {
        SPEED.store(value.to_bits(), Relaxed);
    }
    unsafe extern "C" fn movement(pawn: i32) -> s2sdk::MoveType {
        if pawn == 200 && FROZEN.load(Relaxed) {
            s2sdk::MoveType::None
        } else {
            s2sdk::MoveType::Walk
        }
    }
    unsafe extern "C" fn set_movement(pawn: i32, value: s2sdk::MoveType) {
        assert_eq!(pawn, 200);
        FROZEN.store(value == s2sdk::MoveType::None, Relaxed);
    }
    unsafe extern "C" fn inspect(pawn: i32) -> i32 {
        i32::from(pawn == 200 && INSPECT.load(Relaxed))
    }
    unsafe extern "C" fn buttons(slot: i32, _: i32) -> u64 {
        if slot == 5 {
            u64::from(CASTER_ATTACK.load(Relaxed))
        } else {
            TARGET_BUTTONS.load(Relaxed)
        }
    }
    unsafe extern "C" fn eye(_: i32) -> plugify::Vec3 {
        plugify::Vec3::default()
    }
    unsafe extern "C" fn origin(_: i32) -> plugify::Vec3 {
        plugify::Vec3::from([100.0, 0.0, 0.0])
    }
    unsafe extern "C" fn bounds(_: usize, _: &plugify::Str, field: &plugify::Str, _: i32) -> plugify::Vec3 {
        if field.as_str() == "m_vecMins" {
            [-16.0, -16.0, 0.0].into()
        } else {
            [16.0, 16.0, 72.0].into()
        }
    }
    unsafe extern "C" fn trace(
        _: i32,
        _: &plugify::Vec3,
        end: &plugify::Vec3,
        _: &plugify::Vec3,
        _: &plugify::Vec3,
        out: &mut plugify::Vec3,
        fraction: &mut f32,
        _: &mut bool,
        _: &mut i32,
        _: &mut bool,
        _: &mut plugify::Vec3,
    ) -> bool {
        *out = *end;
        *fraction = 1.0;
        true
    }
    unsafe extern "C" fn gate(enabled: bool, _: crate::imomoe_native_base::TargetAttackCallback) -> bool {
        GATE.store(enabled, Relaxed);
        true
    }

    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _guard = TestImportsGuard;
    crate::test_support::init_plugify_strings();
    unsafe { install_takeover_imports() };
    let _ice = unsafe {
        mock_imports! {
            imomoe_native_base::__imomoe_native_base_SetTargetAttackCallback = gate;
            imomoe_native_base::__imomoe_native_base_GetLookAtWeaponButtonState = inspect;
            imomoe_native_base::__imomoe_native_base_TracePlayerMovementHull = trace;
            s2sdk::__s2sdk_GetClientActiveWeapon = weapon;
            s2sdk::__s2sdk_GetEntityOwner = owner;
            s2sdk::__s2sdk_IsValidEntHandle = valid;
            s2sdk::__s2sdk_GetEntityClassname = class;
            s2sdk::__s2sdk_GetEntSchema2 = get;
            s2sdk::__s2sdk_SetEntSchema2 = set;
            s2sdk::__s2sdk_GetEntSchemaFloat2 = get_speed;
            s2sdk::__s2sdk_SetEntSchemaFloat2 = set_speed;
            s2sdk::__s2sdk_GetEntityMoveType = movement;
            s2sdk::__s2sdk_SetEntityMoveType = set_movement;
            s2sdk::__s2sdk_GetClientButtons = buttons;
            s2sdk::__s2sdk_GetClientEyePosition = eye;
            s2sdk::__s2sdk_GetClientEyeAngles = eye;
            s2sdk::__s2sdk_GetEntityAbsOrigin = origin;
            s2sdk::__s2sdk_GetEntSchemaVector3D2 = bounds;
            effects::__s2sdk_GetWeaponItemDefinition = definition;
        }
    };
    TAKEOVER_PAWN.store(200, Relaxed);
    TAKEOVER_SECOND_PAWN.store(500, Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Relaxed);
    TAKEOVER_TICK.store(100, Relaxed);
    let prior_time = TAKEOVER_GAME_TIME.swap(10.0f32.to_bits(), Relaxed);

    let scenario = r#"{"schema_version":2,"modes":[{"id":"ice","enabled":true,"name":"Ice","description":"Ice and Stasis",
        "base":{"loadout":{"weapons":{"give":["taser"]}},"mechanisms":{"chrono":{"stasis":{}},
            "grenade_launcher":{"shots_per_life":2,"cooldown_seconds":0,"payloads":[{"kind":"native_shot","weapon":"nova","weight":1}]}}}}]}"#;
    let caps = funrounds_core::Capabilities {
        health: true,
        armor: true,
        helmet: true,
        speed: true,
        gravity: true,
        temporal_stasis: true,
        equipment: true,
        give_weapons: true,
        grenade_launcher: true,
        native_weapon_shot: true,
        bomb_tracking: true,
        ..Default::default()
    };
    for exit in ["timeout", "death", "round", "takeover"] {
        FLAGS.store(1, Relaxed);
        FROZEN.store(false, Relaxed);
        INSPECT.store(false, Relaxed);
        TARGET_WEAPON.store(123, Relaxed);
        TARGET_BUTTONS.store(0, Relaxed);
        CASTER_ATTACK.store(false, Relaxed);
        TAKEOVER_PLAYER_ALIVE.store(true, Relaxed);
        TAKEOVER_LIFE_STATE.store(0, Relaxed);
        TAKEOVER_HEALTH.store(100, Relaxed);
        TAKEOVER_CONTROLLER_HANDLE.store(102, Relaxed);
        TAKEOVER_PAWN_CONTROLLER.store(102, Relaxed);
        *DEADLINES.lock().unwrap() = [[90, 92], [100, 104], [110, 112]];
        let mut rt = running_chicken_runtime_with_capabilities(scenario, "ice", caps);
        rt.players.connect(5);
        rt.players.spawn(5, 1, 500).unwrap();
        rt.controllers.insert(5, 105);
        capture_test_life(&mut rt, 5);
        let target = LivePlayer::resolve(2).unwrap();
        let task = rt.combat_task(target).unwrap();
        let effect = capture_mine_effect(&mut rt, 2);
        rt.effects.insert(2, effect);

        if exit == "timeout" {
            FLAGS.store(1 | FROZEN_VIEW, Relaxed);
            assert!(!rt.freeze_ice_target(target, 12.0).unwrap());
            assert_eq!(FLAGS.load(Relaxed), 1 | FROZEN_VIEW);
            FLAGS.store(1, Relaxed);

            CASTER_ATTACK.store(true, Relaxed);
            rt.update_stasis(10.0, &mut Vec::new()).unwrap();
            assert!(rt.stasis_targets(task, target));
            assert!(!rt.freeze_ice_target(target, 15.0).unwrap());
            assert_eq!(FLAGS.load(Relaxed), 1 | FROZEN_VIEW);
            rt.chrono.release_stasis_pawn(200).unwrap();
            CASTER_ATTACK.store(false, Relaxed);
        }

        rt.update_launcher(10.0, 98);
        INSPECT.store(true, Relaxed);
        rt.update_launcher(10.0, 99);
        assert_eq!(DEADLINES.lock().unwrap()[0], [i64::from(i32::MAX), 92]);
        TARGET_BUTTONS.store(1, Relaxed);
        rt.update_launcher(10.0, 100);

        assert!(rt.freeze_ice_target(target, 12.0).unwrap());
        assert!(GATE.load(Relaxed) && rt.blocks_target_attack(200));
        assert!(FROZEN.load(Relaxed));
        assert_eq!(FLAGS.load(Relaxed), 1 | FROZEN_VIEW);
        assert_eq!(DEADLINES.lock().unwrap()[0], [356, 356]);
        assert!(rt.take_launcher_command(2, 200, 100).is_none(), "queued native shot is canceled");
        assert!(!rt.freeze_ice_target(target, 15.0).unwrap(), "ice does not extend ice");
        CASTER_ATTACK.store(true, Relaxed);
        rt.update_stasis(11.0, &mut Vec::new()).unwrap();
        assert!(!rt.stasis_targets(task, target), "ice is already the target's freeze owner");

        FLAGS.fetch_or(1 << 6, Relaxed);
        TARGET_WEAPON.store(124, Relaxed);
        TARGET_BUTTONS.store((1 << 11) | 1, Relaxed);
        INSPECT.store(false, Relaxed);
        rt.update_launcher(11.0, 102);
        INSPECT.store(true, Relaxed);
        assert!(rt.update_launcher(11.0, 103).is_empty());
        assert!(rt.take_launcher_command(2, 200, 103).is_none());
        let effect = rt.effects.get_mut(&2).unwrap();
        effect.release_inactive_weapon_gates(task.round, 11.0).unwrap();
        effect.update_view(11.0, task.round).unwrap();
        assert_eq!(DEADLINES.lock().unwrap()[..2], [[90, 92], [356, 356]]);

        match exit {
            "timeout" => {
                let effect = rt.effects.get_mut(&2).unwrap();
                effect.expire_recipe_holds(11.99).unwrap();
                assert!(effect.ice_frozen());
                effect.expire_recipe_holds(12.0).unwrap();
            }
            "death" => {
                TAKEOVER_PLAYER_ALIVE.store(false, Relaxed);
                TAKEOVER_LIFE_STATE.store(2, Relaxed);
                rt.track_player_death(2);
                rt.retire_effect(2);
            }
            "round" => rt.cleanup_round_effects(true),
            "takeover" => {
                TAKEOVER_CONTROLLER_HANDLE.store(107, Relaxed);
                TAKEOVER_PAWN_CONTROLLER.store(107, Relaxed);
                let rebound = LivePlayer::resolve(2).unwrap();
                rt.effects.get_mut(&2).unwrap().takeover(rebound, task.player, task.round).unwrap();
                rt.controllers.insert(2, 107);
            }
            _ => unreachable!(),
        }
        assert!(!FROZEN.load(Relaxed), "{exit}");
        assert_eq!(FLAGS.load(Relaxed), 1 | (1 << 6), "{exit}");
        assert_eq!(DEADLINES.lock().unwrap()[..2], [[90, 92], [100, 104]], "{exit}");
        assert!(!rt.blocks_target_attack(200), "{exit}");
        if let Some(effect) = rt.effects.get(&2) {
            assert!(effect.recipe_resource_free(Resource::Movement) && effect.recipe_resource_free(Resource::FireGate));
        }
        if exit == "timeout" {
            // A release/new press after thaw can arm/fire again; old held buttons don't fire.
            assert!(rt.update_launcher(12.0, 110).is_empty());
            assert!(rt.take_launcher_command(2, 200, 110).is_none());
            TARGET_BUTTONS.store(0, Relaxed);
            INSPECT.store(false, Relaxed);
            rt.update_launcher(12.0, 111);
            INSPECT.store(true, Relaxed);
            rt.update_launcher(12.0, 112);
            TARGET_BUTTONS.store(1, Relaxed);
            rt.update_launcher(12.0, 113);
            assert!(rt.take_launcher_command(2, 200, 113).is_some());
        }
    }
    TAKEOVER_PAWN.store(0, Relaxed);
    TAKEOVER_SECOND_PAWN.store(0, Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Relaxed);
    TAKEOVER_LIFE_STATE.store(0, Relaxed);
    TAKEOVER_GAME_TIME.store(prior_time, Relaxed);
}

#[test]
fn warmup_charge_hands_off_to_launcher_and_restores_fast_deploy_on_exit() {
    use crate::imomoe_native_base;
    use std::sync::{
        Mutex,
        atomic::{AtomicBool, AtomicI32, AtomicI64, Ordering::Relaxed},
    };

    static INSPECT: AtomicBool = AtomicBool::new(false);
    static ATTACK: AtomicBool = AtomicBool::new(false);
    static KNIFE: AtomicBool = AtomicBool::new(false);
    static ACTIVE_GUN: AtomicI32 = AtomicI32::new(123);
    static CLIP: AtomicI64 = AtomicI64::new(25);
    static RELOAD: AtomicBool = AtomicBool::new(false);
    static REFUSE_BURST_WRITE: AtomicBool = AtomicBool::new(false);
    static CHARGE_FILTER_READY: AtomicBool = AtomicBool::new(false);
    static CHARGE_FILTER_ATTACHED: AtomicBool = AtomicBool::new(false);
    static CHARGE_FILTER_FAIL_DETACH: AtomicBool = AtomicBool::new(false);
    static FIELDS: Mutex<[i64; 3]> = Mutex::new([170, 172, 1]);
    static TIMES: Mutex<[f64; 3]> = Mutex::new([0.5, 0.25, 12.0]);
    fn field_index(field: &plugify::Str) -> Option<usize> {
        match field.as_str() {
            "m_nNextPrimaryAttackTick" => Some(0),
            "m_nNextSecondaryAttackTick" => Some(1),
            "m_bBurstMode" => Some(2),
            _ => None,
        }
    }
    fn time_index(field: &plugify::Str) -> usize {
        match field.as_str() {
            "m_flNextPrimaryAttackTickRatio" => 0,
            "m_flNextSecondaryAttackTickRatio" => 1,
            _ => 2,
        }
    }
    unsafe extern "C" fn get(entity: usize, class: &plugify::Str, field: &plugify::Str, offset: i32) -> i64 {
        match field.as_str() {
            "m_iClip1" => CLIP.load(Relaxed),
            "m_bInReload" => i64::from(RELOAD.load(Relaxed)),
            "m_pWeaponServices" => 300,
            _ => field_index(field).map_or_else(
                || unsafe { takeover_get_schema(entity, class, field, offset) },
                |i| FIELDS.lock().unwrap()[i],
            ),
        }
    }
    unsafe extern "C" fn set(_: usize, _: &plugify::Str, field: &plugify::Str, value: i64, _: bool, _: i32) {
        if let Some(i) = field_index(field)
            && (i != 2 || !REFUSE_BURST_WRITE.load(Relaxed))
        {
            FIELDS.lock().unwrap()[i] = value;
        }
    }
    unsafe extern "C" fn get_time(_: usize, _: &plugify::Str, field: &plugify::Str, _: i32) -> f64 {
        TIMES.lock().unwrap()[time_index(field)]
    }
    unsafe extern "C" fn set_time(_: usize, _: &plugify::Str, field: &plugify::Str, value: f64, _: bool, _: i32) {
        TIMES.lock().unwrap()[time_index(field)] = value;
    }
    unsafe extern "C" fn inspect(_: i32) -> i32 {
        i32::from(INSPECT.load(Relaxed))
    }
    unsafe extern "C" fn buttons(_: i32, _: i32) -> u64 {
        u64::from(ATTACK.load(Relaxed))
    }
    unsafe extern "C" fn charge_filter(enabled: bool, _: imomoe_native_base::AttackInputFilterCallback) -> bool {
        (enabled || !CHARGE_FILTER_FAIL_DETACH.load(Relaxed)) && CHARGE_FILTER_ATTACHED.swap(enabled, Relaxed) != enabled
    }
    unsafe extern "C" fn charge_filter_ready() -> bool {
        CHARGE_FILTER_READY.load(Relaxed)
    }
    unsafe extern "C" fn charge_schema_offset(_: &plugify::Str, _: &plugify::Str) -> i32 {
        0
    }
    unsafe extern "C" fn class(handle: i32) -> plugify::Str {
        plugify::Str::from_str(if handle == 124 {
            "weapon_ak47"
        } else if KNIFE.load(Relaxed) {
            "weapon_knife"
        } else {
            "weapon_famas"
        })
    }
    unsafe extern "C" fn definition(handle: i32) -> u16 {
        if handle == 124 { 7 } else { 10 }
    }
    unsafe extern "C" fn active_weapon(slot: i32) -> i32 {
        if slot == 2 { ACTIVE_GUN.load(Relaxed) } else { -1 }
    }
    unsafe extern "C" fn valid(handle: i32) -> bool {
        handle == 124 || unsafe { takeover_valid(handle) }
    }
    unsafe extern "C" fn owner(handle: i32) -> i32 {
        if handle == 124 { 200 } else { unsafe { takeover_entity_owner(handle) } }
    }
    unsafe extern "C" fn eye(_: i32) -> plugify::Vec3 {
        plugify::Vec3::default()
    }
    unsafe extern "C" fn weapons(_: i32) -> plugify::Arr<i32> {
        plugify::Arr::from(vec![123])
    }

    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _guard = TestImportsGuard;
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    unsafe { install_takeover_imports() };
    let _imports = unsafe {
        mock_imports! {
            imomoe_native_base::__imomoe_native_base_GetLookAtWeaponButtonState = inspect;
            imomoe_native_base::__imomoe_native_base_HasAttackInputFilterSupport = charge_filter_ready;
            imomoe_native_base::__imomoe_native_base_SetAttackInputFilterCallback = charge_filter;
            s2sdk::__s2sdk_GetSchemaOffset = charge_schema_offset;
            s2sdk::__s2sdk_GetEntSchema2 = get;
            s2sdk::__s2sdk_SetEntSchema2 = set;
            s2sdk::__s2sdk_GetEntSchemaFloat2 = get_time;
            s2sdk::__s2sdk_SetEntSchemaFloat2 = set_time;
            s2sdk::__s2sdk_GetEntityClassname = class;
            s2sdk::__s2sdk_GetClientActiveWeapon = active_weapon;
            s2sdk::__s2sdk_IsValidEntHandle = valid;
            s2sdk::__s2sdk_GetEntityOwner = owner;
            s2sdk::__s2sdk_GetClientButtons = buttons;
            s2sdk::__s2sdk_GetClientEyePosition = eye;
            s2sdk::__s2sdk_GetClientEyeAngles = eye;
            s2sdk::__s2sdk_GetClientWeapons = weapons;
            s2sdk::__s2sdk_GetClientTeam = takeover_team;
            effects::__s2sdk_GetWeaponItemDefinition = definition;
        }
    };
    TAKEOVER_PAWN.store(200, Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Relaxed);
    TAKEOVER_LIFE_STATE.store(0, Relaxed);
    TAKEOVER_HEALTH.store(100, Relaxed);

    let mut rt = running_chicken_runtime_with_capabilities(
        r#"{"warmup":{
            "loadout":{"clear_weapons":"none","give_weapons":"none","give_knife":"none","ammo":"inherit","fast_switch":true},
            "movement":{"self_push":false},"rules":{"respawn":false},
            "abilities":{"weapon_charge":{},
                "grenade_launcher":{"shots_per_life":2,"cooldown_seconds":0,"payloads":[{"kind":"native_shot","weapon":"nova","weight":1}]},
                "wood_build":{"placements_per_round":2},"grenade_rain":{"interval_seconds":1,"grenades":["hegrenade","molotov"]},
                "knife_bullet_parry":{"window_seconds":0.2,"half_angle_degrees":45,
                    "fumble":{"kind":"empty_swing_recovery","recovery_seconds":0.25}}}
            },
            "modes":[{"id":"plain","enabled":true,"name":"Plain","description":"Formal round"}]}"#,
        "plain",
        funrounds_core::Capabilities {
            health: true,
            armor: true,
            helmet: true,
            speed: true,
            gravity: true,
            bomb_tracking: true,
            fast_switch: true,
            grenade_launcher: true,
            native_weapon_shot: true,
            wood_build: true,
            grenade_rain: {
                let mut kinds = funrounds_core::GrenadeSet::MOLOTOV;
                kinds.insert(funrounds_core::GrenadeKind::He);
                kinds
            },
            knife_bullet_parry: true,
            ..Default::default()
        },
    );
    rt.weapon_charge = super::super::weapon_charge::State::new(true);
    rt.refresh_weapon_charge_capability();
    assert!(!rt.faults.capabilities().weapon_charge);
    CHARGE_FILTER_READY.store(true, Relaxed);
    rt.refresh_weapon_charge_capability();
    assert!(rt.faults.capabilities().weapon_charge);
    assert!(rt.controller.start_warmup());
    rt.warmup_active = true;
    rt.refresh_round_demands();
    let effect = capture_mine_effect(&mut rt, 2);
    rt.effects.insert(2, effect);
    rt.sync_weapon_charge_hook().unwrap();
    TAKEOVER_TICK.store(100, Relaxed);
    REFUSE_BURST_WRITE.store(true, Relaxed);
    let mask = rt.filter_charge_command(200, 1);
    REFUSE_BURST_WRITE.store(false, Relaxed);
    assert_eq!(mask, 1, "an unverified burst write cannot admit primary attack");
    assert_eq!(rt.filter_charge_command(404, 1), 0, "no charge target, no mask");
    assert!(rt.faults.capabilities().weapon_charge);
    let frame = |rt: &mut Runtime, tick, now, attack, f| {
        TAKEOVER_TICK.store(tick, Relaxed);
        TAKEOVER_GAME_TIME.store(f32::to_bits(now), Relaxed);
        INSPECT.store(f, Relaxed);
        let mask = rt.filter_charge_command(200, u64::from(attack));
        ATTACK.store(u64::from(attack) & !mask != 0, Relaxed);
        rt.refresh_view();
        rt.update_launcher(now, tick);
        rt.update_weapon_charge(now, tick).unwrap();
        mask
    };
    let blocked = i64::from(i32::MAX);
    assert_eq!(frame(&mut rt, 100, 10.0, false, false), 1);
    assert_eq!(*FIELDS.lock().unwrap(), [blocked, 356, 0]);
    assert_eq!(*TIMES.lock().unwrap(), [0.5, 0.25, 12.0], "deploy frame is untouched by fast switch");
    assert_eq!(frame(&mut rt, 101, 10.015625, true, false), 1);
    assert_eq!(
        *FIELDS.lock().unwrap(),
        [blocked, 356, 0],
        "fast switch preserves physical primary block while clearing its native baseline"
    );
    assert_eq!(*TIMES.lock().unwrap(), [0.0, 0.0, 10.015625]);
    frame(&mut rt, 133, 10.515625, true, false);
    assert_eq!(
        FIELDS.lock().unwrap()[0],
        101,
        "opening restores the fast-switched baseline, not the original deploy deadline"
    );
    assert_eq!(rt.filter_charge_command(200, 1), 0);
    rt.observe_charged_fire(2, "famas");
    assert_eq!(rt.filter_charge_command(200, 1), 1, "a second command cannot fire before post-sim");
    assert_eq!(FIELDS.lock().unwrap()[0], blocked, "post-fire command immediately re-blocks primary");
    frame(&mut rt, 134, 10.53125, false, false);
    frame(&mut rt, 135, 10.546875, true, false);
    let player = LivePlayer::resolve(2).unwrap();
    let task = rt.combat_task(player).unwrap();
    assert!(rt.hud_charge(player, task, 10.546875).is_some());
    frame(&mut rt, 136, 10.5625, true, true);
    assert!(rt.effects[&2].launcher.is_armed());
    assert_eq!(rt.filter_charge_command(200, 1), 0, "an armed launcher receives primary input");
    assert_eq!(
        *FIELDS.lock().unwrap(),
        [blocked, 101, 1],
        "launcher owns only primary; charge restored secondary and burst"
    );
    frame(&mut rt, 137, 10.578125, true, true);
    assert!(
        rt.take_launcher_command(2, 200, 137).is_none(),
        "holding through handoff is not a new launcher click"
    );
    frame(&mut rt, 138, 10.59375, false, false);
    frame(&mut rt, 139, 10.609375, true, false);
    let shot = rt.take_launcher_command(2, 200, 139).expect("launcher fires on first press");
    assert!(rt.action_valid(&EngineAction::GrenadeLauncher(shot)));
    frame(&mut rt, 140, 10.625, true, true);
    assert!(!rt.effects[&2].launcher.is_armed());
    assert_eq!(
        FIELDS.lock().unwrap()[0],
        blocked,
        "charge re-acquires primary block immediately on launcher disarm"
    );
    assert_eq!(frame(&mut rt, 180, 11.25, true, false), 1, "held trigger cannot bypass AwaitRelease");
    assert_eq!(FIELDS.lock().unwrap()[0], blocked);
    frame(&mut rt, 181, 11.265625, false, false);
    frame(&mut rt, 182, 11.28125, true, false);
    frame(&mut rt, 214, 11.78125, true, false);
    assert_eq!(
        FIELDS.lock().unwrap()[0],
        101,
        "disarm restored the cleared native deadline, not the sentinel"
    );
    assert_eq!(rt.filter_charge_command(200, 1), 0);
    assert_eq!(frame(&mut rt, 215, 11.796875, false, false), 1);
    assert_eq!(FIELDS.lock().unwrap()[0], blocked);

    // Pre-RunCommand yields PRIMARY only to start reload while stripping IN_ATTACK,
    // and ServerPostSimulate re-blocks PRIMARY immediately through active reload & FinishReload.
    CLIP.store(0, Relaxed);
    RELOAD.store(false, Relaxed);
    assert_eq!(rt.filter_charge_command(200, 1), 1);
    assert_eq!(FIELDS.lock().unwrap()[0], 101, "transient primary yield to start auto-reload");
    RELOAD.store(true, Relaxed);
    FIELDS.lock().unwrap()[0] = 260;
    rt.update_weapon_charge(11.8125, 216).unwrap();
    assert_eq!(FIELDS.lock().unwrap()[0], blocked);
    CLIP.store(1, Relaxed);
    assert_eq!(rt.filter_charge_command(200, 1), 1);
    assert_eq!(FIELDS.lock().unwrap()[0], blocked, "mid-reload shell keeps primary blocked");
    rt.update_weapon_charge(11.828125, 217).unwrap();
    assert_eq!(FIELDS.lock().unwrap()[0], blocked);
    RELOAD.store(false, Relaxed);
    FIELDS.lock().unwrap()[0] = 262;
    rt.update_weapon_charge(11.84375, 218).unwrap();
    assert_eq!(FIELDS.lock().unwrap()[0], blocked, "FinishReload is immediately re-blocked");
    assert_eq!(rt.filter_charge_command(200, 1 | (1 << 13)), 1);
    assert_eq!(FIELDS.lock().unwrap()[0], 262, "manual reload key yields only for RunCommand");
    rt.update_weapon_charge(11.859375, 219).unwrap();
    assert_eq!(FIELDS.lock().unwrap()[0], blocked);
    CLIP.store(25, Relaxed);

    REFUSE_BURST_WRITE.store(true, Relaxed);
    ACTIVE_GUN.store(124, Relaxed);
    assert_eq!(rt.filter_charge_command(200, 1), 1, "failed old burst restore cannot admit the new gun");
    assert!(rt.weapon_charge.owns_weapon(123));
    assert!(!rt.weapon_charge.owns_weapon(124));
    ACTIVE_GUN.store(123, Relaxed);
    REFUSE_BURST_WRITE.store(false, Relaxed);

    let wood = EngineAction::WoodBuild(rt.controller.generation(), 11.8);
    assert!(rt.action_valid(&wood));
    use rand::SeedableRng as _;
    rt.rng = rand::rngs::StdRng::seed_from_u64(42);
    let rain_kinds = rt.controller.current_mode().unwrap().world.grenade_rain.unwrap().grenades;
    let mut observed = funrounds_core::GrenadeSet::default();
    rt.update_grenade_rain(10.0);
    let mut rain_actions = Vec::new();
    for second in 11..27 {
        rt.update_grenade_rain(second as f64);
        let rain = rt.engine_actions.pop().unwrap();
        assert!(rt.action_valid(&rain));
        let EngineAction::GrenadeRain(action) = rain else {
            panic!("expected grenade rain")
        };
        observed.insert(action.kind);
        rain_actions.push(rain);
    }
    assert_eq!(observed, rain_kinds);
    let rain = rain_actions.pop().unwrap();
    KNIFE.store(true, Relaxed);
    ATTACK.store(true, Relaxed);
    let player = LivePlayer::resolve(2).unwrap();
    rt.record_primary_knife_swing(player.slot);
    rt.collect_knife_parry(12.1, 216, &mut Vec::new());
    let parry = rt.engine_actions.pop().unwrap();
    assert!(matches!(parry, EngineAction::KnifeParry(_)));
    assert!(rt.action_valid(&parry));
    rt.sync_warmup(Some(false), 220, None);
    assert!(rt.weapon_charge.is_clean() && rt.wood_build.is_clean());
    assert!(!CHARGE_FILTER_ATTACHED.load(Relaxed));
    assert_eq!(*FIELDS.lock().unwrap(), [262, 101, 1]);
    assert!(!rt.action_valid(&wood) && !rt.action_valid(&rain) && !rt.action_valid(&parry) && !rt.action_valid(&EngineAction::GrenadeLauncher(shot)));

    assert!(rt.controller.start_warmup());
    rt.sync_weapon_charge_hook().unwrap();
    CHARGE_FILTER_FAIL_DETACH.store(true, Relaxed);
    assert!(rt.shutdown().is_err(), "unconfirmed detach blocks shutdown");
    assert!(!rt.weapon_charge.is_clean());
    CHARGE_FILTER_FAIL_DETACH.store(false, Relaxed);
    rt.shutdown().unwrap();
    assert!(!CHARGE_FILTER_ATTACHED.load(Relaxed));
    assert!(rt.weapon_charge.is_clean());
}

#[test]
fn grenade_refill_removes_then_grants_on_the_next_tick_without_stealing_selection() {
    use crate::effects::equipment;
    use std::sync::{
        Mutex,
        atomic::{AtomicI32, Ordering::Relaxed},
    };

    static ACTIVE: AtomicI32 = AtomicI32::new(123);
    static DEFERRED: AtomicI32 = AtomicI32::new(-1);
    static INVENTORY: Mutex<Vec<i32>> = Mutex::new(Vec::new());
    unsafe extern "C" fn active(_: i32) -> i32 {
        ACTIVE.load(Relaxed)
    }
    unsafe extern "C" fn weapons(_: i32) -> plugify::Arr<i32> {
        plugify::Arr::from(INVENTORY.lock().unwrap().clone())
    }
    unsafe extern "C" fn valid(handle: i32) -> bool {
        INVENTORY.lock().unwrap().contains(&handle) || unsafe { takeover_valid(handle) && handle != 123 }
    }
    unsafe extern "C" fn class(handle: i32) -> plugify::Str {
        plugify::Str::from_str(if handle == 125 { "weapon_ak47" } else { "weapon_flashbang" })
    }
    unsafe extern "C" fn schema_handle(entity: usize, class: &plugify::Str, field: &plugify::Str, offset: i32) -> i32 {
        if entity == 123 && field.as_str() == "m_hSwitchToWeaponAfterThrow" {
            DEFERRED.load(Relaxed)
        } else {
            unsafe { takeover_get_schema_entity_handle(entity, class, field, offset) }
        }
    }
    unsafe extern "C" fn remove(_: i32, handle: i32) {
        assert_eq!(handle, 123);
        INVENTORY.lock().unwrap().retain(|item| *item != handle);
        ACTIVE.store(-1, Relaxed);
    }
    unsafe extern "C" fn grant(_: i32, name: &plugify::Str) -> i32 {
        assert_eq!(name.as_str(), "weapon_flashbang");
        INVENTORY.lock().unwrap().push(124);
        // Simulate an SDK grant which auto-equips, even if the user switched.
        ACTIVE.store(124, Relaxed);
        124
    }
    unsafe extern "C" fn select(_: i32, handle: i32) {
        ACTIVE.store(handle, Relaxed);
    }

    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _guard = TestImportsGuard;
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    unsafe { install_takeover_imports() };
    let _imports = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientActiveWeapon = active;
            s2sdk::__s2sdk_GetClientWeapons = weapons;
            s2sdk::__s2sdk_IsValidEntHandle = valid;
            s2sdk::__s2sdk_GetEntityClassname = class;
            s2sdk::__s2sdk_GetEntSchemaEnt2 = schema_handle;
            s2sdk::__s2sdk_RemoveWeapon = remove;
            s2sdk::__s2sdk_GiveNamedItem = grant;
            s2sdk::__s2sdk_SelectWeapon = select;
        }
    };
    TAKEOVER_PAWN.store(200, Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Relaxed);
    TAKEOVER_LIFE_STATE.store(0, Relaxed);
    TAKEOVER_HEALTH.store(100, Relaxed);
    const SOURCE: &str = r#"{"modes":[{"id":"refill","enabled":true,"name":"Refill","description":"Refill",
                "loadout":{"weapons":["flashbang"],"give_weapons":"none","replenish":["flashbang"]}}]}"#;
    for (manual_switch, deferred_switch) in [(false, false), (true, false), (false, true)] {
        let mut rt = running_chicken_runtime_with_capabilities(
            SOURCE,
            "refill",
            funrounds_core::Capabilities {
                health: true,
                armor: true,
                helmet: true,
                speed: true,
                gravity: true,
                bomb_tracking: true,
                grenade_replenishment: true,
                ..Default::default()
            },
        );
        let effect = capture_mine_effect(&mut rt, 2);
        rt.effects.insert(2, effect);
        let preserves_rifle = manual_switch || deferred_switch;
        *INVENTORY.lock().unwrap() = if preserves_rifle { vec![123, 125] } else { vec![123] };
        DEFERRED.store(if deferred_switch { 125 } else { -1 }, Relaxed);
        ACTIVE.store(123, Relaxed);
        let player = LivePlayer::resolve(2).unwrap();
        let task = rt.combat_task(player).unwrap();
        let (id, _) = rt.equipment_lifecycle.queue(task, player, equipment::GrenadeKind::Flash);
        rt.queue(task.player, 100, PendingAction::Grenade(id));
        let dispatch = |rt: &mut Runtime, tick| {
            TAKEOVER_TICK.store(tick, Relaxed);
            let actions = rt.apply_pending(tick);
            assert_eq!(actions.len(), 1);
            let EngineAction::Equipment(action) = actions[0] else {
                panic!("expected refill")
            };
            let result = equipment::execute(action, || rt.action_valid(&actions[0]));
            rt.finish_equipment_action(action, result);
        };
        assert!(rt.apply_pending(100).is_empty());
        dispatch(&mut rt, 101);
        assert!(!INVENTORY.lock().unwrap().contains(&123));
        assert!(!INVENTORY.lock().unwrap().contains(&124));
        assert!(rt.apply_pending(101).is_empty());
        if manual_switch {
            ACTIVE.store(125, Relaxed);
        }
        dispatch(&mut rt, 102);
        assert_eq!(ACTIVE.load(Relaxed), if preserves_rifle { 125 } else { 124 });
        assert_eq!(*INVENTORY.lock().unwrap(), if preserves_rifle { vec![125, 124] } else { vec![124] });
        assert!(rt.equipment_lifecycle.is_clean());
    }
}

#[test]
fn death_explosion_claims_one_same_life_and_keeps_feedback_after_native_round_end() {
    use crate::s2sdk;
    use funrounds_core::Phase;
    use std::sync::atomic::Ordering;

    unsafe extern "C" fn chat(_: i32, _: &plugify::Str) {}

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    TAKEOVER_HEALTH.store(100, Ordering::Relaxed);
    TAKEOVER_LIFE_STATE.store(0, Ordering::Relaxed);
    unsafe {
        install_takeover_imports();
        s2sdk::__s2sdk_IsFakeClient = Some(formal53_fake_client);
        s2sdk::__s2sdk_GetClientTeam = Some(takeover_team);
        s2sdk::__s2sdk_GetEntityAbsOrigin = Some(takeover_entity_origin);
        s2sdk::__s2sdk_PrintToChat = Some(chat);
    }
    let mut runtime = running_chicken_runtime_with_capabilities(
        r#"{
    "modes": [
        {
            "id": "death",
            "enabled": true,
            "name": "Death",
            "description": "Team quota exceeds eligible players",
            "abilities": {
                "death_explosion": {
                    "t": 4,
                    "ct": 0
                }
            }
        }
    ]
}"#,
        "death",
        funrounds_core::Capabilities {
            death_explosion: true,
            bomb_tracking: true,
            health: true,
            armor: true,
            helmet: true,
            gravity: true,
            speed: true,
            ..Default::default()
        },
    );

    let source = LivePlayer {
        slot: 2,
        controller_handle: 102,
        pawn_handle: 200,
    };
    let task = runtime.combat_task(source).unwrap();
    runtime.respawning.round.push((task, source, 2, 0.1));
    runtime.start_death_explosives();
    assert!(runtime.death_explosives.armed.is_empty());
    // The round-start spawn event arrives before the new pawn is visible.
    TAKEOVER_PAWN.store(0, Ordering::Relaxed);
    runtime.spawn(2, 2, true);
    assert!(runtime.players.pending_identity(2).is_some());
    assert!(runtime.respawning.round.is_empty());
    runtime.arm_death_explosives();
    assert!(runtime.death_explosives.armed.is_empty());
    // A participant joining after the freeze boundary cannot consume a quota.
    runtime.spawn(5, 2, true);
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    runtime.arm_death_explosives();
    assert_eq!(runtime.death_explosives.armed.keys().copied().collect::<Vec<_>>(), [2]);
    let bound = runtime.combat_task(source).unwrap();
    assert_eq!(runtime.combat.lives[&2].0, bound);
    assert!(
        runtime
            .pending
            .iter()
            .any(|(task, _, action)| *task == bound && *action == PendingAction::Loadout)
    );
    TAKEOVER_LIFE_STATE.store(2, Ordering::Relaxed);
    runtime.track_player_death(2);
    runtime.track_player_death(2);
    assert!(matches!(runtime.engine_actions.as_slice(),
        [EngineAction::Suicide(suicide::Action::DeathBlast(blast))] if blast.origin.x == 10.0));

    runtime.event("round_end", 0);
    assert_eq!(runtime.controller.phase(), Phase::Idle);
    let [action] = runtime.engine_actions.as_slice() else {
        panic!("claimed feedback should survive round_end")
    };
    assert!(runtime.action_valid(action));
    let target = LivePlayer {
        slot: 5,
        controller_handle: 105,
        pawn_handle: 500,
    };
    TAKEOVER_SECOND_PAWN.store(500, Ordering::Relaxed);
    runtime.players.spawn(5, 3, 500).unwrap();
    assert!(!runtime.blast_target_valid(runtime.combat_task(target).unwrap(), target));

    runtime.players.spawn(2, 3, 200).unwrap();
    assert!(!runtime.action_valid(&runtime.engine_actions[0]), "even a reused pawn is a new life");
    runtime.cleanup_effects(false);
    assert!(runtime.engine_actions.is_empty());

    TAKEOVER_LIFE_STATE.store(0, Ordering::Relaxed);
    TAKEOVER_SECOND_PAWN.store(0, Ordering::Relaxed);
    unsafe {
        clear_takeover_imports();
        s2sdk::__s2sdk_IsFakeClient = None;
        s2sdk::__s2sdk_PrintToChat = None;
    }
}

#[test]
fn player_blast_stops_after_callback_containment_but_always_restores_friendly_fire() {
    use plugify::{Str, Vec3};
    use std::sync::{
        Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    };

    static PANIC_FIRST: AtomicBool = AtomicBool::new(false);
    static HITS: Mutex<Vec<i32>> = Mutex::new(Vec::new());
    static FF: Mutex<[bool; 4]> = Mutex::new([false; 4]);

    unsafe extern "C" fn pawn(slot: i32) -> usize {
        if slot == 7 { 750 } else { unsafe { takeover_current_pawn(slot) } }
    }
    unsafe extern "C" fn valid(handle: i32) -> bool {
        handle == 750 || unsafe { takeover_valid(handle) }
    }
    unsafe extern "C" fn controller(entity: usize, class: &Str, field: &Str, index: i32) -> i32 {
        if entity == 750 && field.as_str() == "m_hController" {
            107
        } else {
            unsafe { takeover_get_schema_entity_handle(entity, class, field, index) }
        }
    }
    unsafe extern "C" fn find(name: &Str) -> u64 {
        match name.as_str() {
            "mp_friendlyfire" => 1,
            "ff_damage_reduction_bullets" => 2,
            "ff_damage_reduction_grenade" => 3,
            "ff_damage_reduction_other" => 4,
            _ => u64::from(u16::MAX),
        }
    }
    unsafe extern "C" fn get(handle: u64) -> Str {
        Str::from_str(if FF.lock().unwrap()[handle as usize - 1] { "1" } else { "0" })
    }
    unsafe extern "C" fn set(handle: u64, value: &Str, _: bool, _: bool) {
        FF.lock().unwrap()[handle as usize - 1] = value.as_str() == "1";
    }
    unsafe extern "C" fn damage(victim: i32, _: i32, _: i32, _: &Vec3, _: &Vec3, _: f32, _: i32, _: i32, _: bool) -> i32 {
        HITS.lock().unwrap().push(victim);
        if victim == 500 {
            if PANIC_FIRST.load(Relaxed) {
                crate::contain_failure("simulated synchronous damage callback panic");
            }
            return -1;
        }
        0
    }
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _base = TestImportsGuard;
    crate::test_support::init_plugify_strings();
    unsafe { install_takeover_imports() };
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientPawn = pawn; s2sdk::__s2sdk_IsValidEntHandle = valid;
            s2sdk::__s2sdk_GetEntSchemaEnt2 = controller; s2sdk::__s2sdk_GetEntityAbsOrigin = takeover_entity_origin;
            s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
            s2sdk::__s2sdk_FindConVar = find; s2sdk::__s2sdk_GetConVarValue = get; s2sdk::__s2sdk_SetConVarValue = set;
            imomoe_native_base::__imomoe_native_base_TakeEntityDamageWithWeapon = damage;
        }
    };
    let pending_before = crate::PANIC_PENDING.swap(false, Relaxed);
    for panic_first in [false, true] {
        TAKEOVER_PAWN.store(200, Relaxed);
        TAKEOVER_SECOND_PAWN.store(500, Relaxed);
        TAKEOVER_PAWN_CONTROLLER.store(102, Relaxed);
        TAKEOVER_CONTROLLER_HANDLE.store(102, Relaxed);
        TAKEOVER_PLAYER_ALIVE.store(true, Relaxed);
        TAKEOVER_LIFE_STATE.store(0, Relaxed);
        TAKEOVER_HEALTH.store(100, Relaxed);
        PANIC_FIRST.store(panic_first, Relaxed);
        HITS.lock().unwrap().clear();
        *FF.lock().unwrap() = [false; 4];
        let mut runtime = running_chicken_runtime_with_capabilities(
            r#"{"modes":[{"id":"blast","name":"Blast","description":"Blast","enabled":true,"abilities":{"death_explosion":{"t":1,"ct":0}}}]}"#,
            "blast",
            funrounds_core::Capabilities {
                death_explosion: true,
                bomb_tracking: true,
                health: true,
                armor: true,
                helmet: true,
                gravity: true,
                speed: true,
                ..Default::default()
            },
        );
        runtime.start_death_explosives();
        runtime.arm_death_explosives();
        for (slot, handle) in [(5, 500), (7, 750)] {
            runtime.players.connect(slot);
            runtime.players.spawn(slot, 2, handle).unwrap();
            runtime.controllers.insert(slot, slot + 100);
        }
        TAKEOVER_PLAYER_ALIVE.store(false, Relaxed);
        TAKEOVER_LIFE_STATE.store(2, Relaxed);
        runtime.track_player_death(2);
        let Some(EngineAction::Suicide(action @ suicide::Action::DeathBlast(_))) = runtime.engine_actions.pop() else {
            panic!("a nominated life must queue its death blast");
        };
        let _active = super::quick_defuse::ActiveRuntime::install(runtime);
        suicide::execute(action).unwrap();
        let was_pending = crate::PANIC_PENDING.swap(false, Relaxed);
        assert_eq!(was_pending, panic_first);
        assert_eq!(HITS.lock().unwrap().as_slice(), if panic_first { &[500][..] } else { &[500, 750][..] });
        assert_eq!(*FF.lock().unwrap(), [false; 4]);
    }
    crate::PANIC_PENDING.store(pending_before, Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Relaxed);
    TAKEOVER_LIFE_STATE.store(0, Relaxed);
    TAKEOVER_SECOND_PAWN.store(0, Relaxed);
}

#[test]
fn death_explosion_follows_the_nominated_pawn_through_bot_takeover() {
    use crate::s2sdk;
    use std::sync::atomic::Ordering;

    unsafe extern "C" fn chat(_: i32, _: &plugify::Str) {}
    unsafe extern "C" fn weapon(_: usize, _: &plugify::Str) -> plugify::Str {
        plugify::Str::from_str("world")
    }

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    TAKEOVER_PAWN.store(0, Ordering::Relaxed);
    TAKEOVER_SECOND_PAWN.store(0, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(105, Ordering::Relaxed);
    TAKEOVER_HEALTH.store(100, Ordering::Relaxed);
    TAKEOVER_LIFE_STATE.store(0, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(false, Ordering::Relaxed);
    TAKEOVER_TICK.store(2, Ordering::Relaxed);
    unsafe {
        install_takeover_imports();
        s2sdk::__s2sdk_IsFakeClient = Some(formal53_fake_client);
        s2sdk::__s2sdk_GetClientTeam = Some(takeover_team);
        s2sdk::__s2sdk_GetEntityAbsOrigin = Some(takeover_entity_origin);
        s2sdk::__s2sdk_GetEventPlayerSlot = Some(composed_event_slot);
        s2sdk::__s2sdk_GetEventString = Some(weapon);
        s2sdk::__s2sdk_PrintToChat = Some(chat);
    }
    for settle_before_death in [true, false] {
        TAKEOVER_PAWN.store(0, Ordering::Relaxed);
        TAKEOVER_PAWN_CONTROLLER.store(105, Ordering::Relaxed);
        let mut runtime = running_chicken_runtime_with_capabilities(
            r#"{
    "modes": [
        {
            "id": "death",
            "enabled": true,
            "name": "Death",
            "description": "Bot takeover",
            "abilities": {
                "death_explosion": {
                    "t": 1
                }
            }
        }
    ]
}"#,
            "death",
            funrounds_core::Capabilities {
                death_explosion: true,
                bomb_tracking: true,
                health: true,
                armor: true,
                helmet: true,
                gravity: true,
                speed: true,
                ..Default::default()
            },
        );
        runtime.players.death(2);
        runtime.spawn(5, 2, true);
        runtime.start_death_explosives();
        assert!(runtime.death_explosives.armed.contains_key(&5));

        runtime.event("bot_takeover", 0);
        TAKEOVER_PAWN.store(200, Ordering::Relaxed);
        TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
        if settle_before_death {
            runtime.apply_pending_takeovers(3);
            assert!(!runtime.death_explosives.armed.contains_key(&5));
            assert_eq!(runtime.death_explosives.armed[&2].player, runtime.players.identity(2).unwrap());
        }
        TAKEOVER_LIFE_STATE.store(2, Ordering::Relaxed);
        let previous_bot = runtime.players.connection_identity(5);
        runtime.event("player_death", 0);
        if !settle_before_death {
            assert_eq!(
                runtime.players.connection_identity(5),
                previous_bot,
                "death claim does not adopt an already dead pawn"
            );
        }
        assert!(matches!(runtime.engine_actions.as_slice(),
        [EngineAction::Suicide(suicide::Action::DeathBlast(blast))]
            if blast.player.slot == 2 && blast.player.pawn_handle == 200 && runtime.action_valid(&runtime.engine_actions[0])));
        assert!(runtime.death_explosives.armed.is_empty());

        TAKEOVER_LIFE_STATE.store(0, Ordering::Relaxed);
    }
    unsafe {
        clear_takeover_imports();
        s2sdk::__s2sdk_IsFakeClient = None;
        s2sdk::__s2sdk_GetEventPlayerSlot = None;
        s2sdk::__s2sdk_GetEventString = None;
        s2sdk::__s2sdk_PrintToChat = None;
    }
}

#[test]
fn runtime_round_transition_preserves_live_chicken_and_expiring_feedback_through_update() {
    use crate::s2sdk;
    use funrounds_core::Phase;
    use std::sync::atomic::Ordering;

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    LIFECYCLE_REMOVED_HANDLES.lock().unwrap().clear();
    let previous_damage_active = crate::CHICKEN_DAMAGE_ACTIVE.swap(false, Ordering::AcqRel);
    let previous_game_time = TAKEOVER_GAME_TIME.swap(0.0f32.to_bits(), Ordering::Relaxed);
    TAKEOVER_TICK.store(2, Ordering::Relaxed);
    TAKEOVER_CHICKEN_TARGET.store(500, Ordering::Relaxed);
    unsafe {
        install_takeover_imports();
        s2sdk::__s2sdk_GetMaxClients = Some(lifecycle_empty_clients);
        s2sdk::__s2sdk_IsValidEntHandle = Some(lifecycle_entity_valid);
        s2sdk::__s2sdk_GetEntityClassname = Some(lifecycle_entity_class);
        s2sdk::__s2sdk_GetEntSchema2 = Some(lifecycle_entity_schema);
        s2sdk::__s2sdk_GetEntityAbsOrigin = Some(lifecycle_entity_origin);
        s2sdk::__s2sdk_RemoveEntity = Some(lifecycle_remove_entity);
        s2sdk::__s2sdk_FindConVar = Some(lifecycle_find_convar);
    }

    let mut runtime = running_chicken_runtime(
        r#"{
    "chicken": {},
    "modes": [
        {
            "id": "ecosystem",
            "enabled": true,
            "name": "Chicken ecosystem",
            "description": "Ordinary chickens and temporary feedback survive round boundaries"
        }
    ]
}"#,
        "ecosystem",
    );
    let first_round = runtime.controller.generation();
    assert!(runtime.ordinary_chickens.entities.track(500, first_round));
    assert!(runtime.ordinary_chickens.entities.track(503, first_round));
    assert!(runtime.track_chicken_explosion(first_round, 902, 500));
    runtime.public_properties.seed_model_scale(500, 1.0, 0.75);
    runtime.projectiles.retire(502);
    assert!(runtime.track_suicide_feedback(900, 0.0));
    assert!(!runtime.cleanup_complete());

    // Prestart must not pretend pending removals are complete. The adapter
    // submits these queues before finishing round-transition recovery.
    runtime.ordinary_chickens.cleanup.push(501);
    assert!(runtime.suicides.feedback.track(901, 0.0));
    runtime.suicides.feedback.expire(0.0);
    runtime.event("round_end", 0);
    assert_eq!(runtime.controller.phase(), Phase::Idle);
    assert!(runtime.ordinary_chickens.entities.is_chicken_explosion(902, first_round));
    runtime.finish_chicken_explosion(first_round, 902);
    assert!(!runtime.chicken_spawn_current(first_round));
    let actions = runtime.poll_chickens();
    let [
        action @ EngineAction::Chicken(chickens::Action::ResolveDeath {
            round,
            chicken: 503,
            strike: None,
            blast: Some(_),
            ..
        }),
    ] = actions.as_slice()
    else {
        panic!("old round's late death must still schedule its blast")
    };
    assert_eq!(*round, first_round);
    assert!(runtime.action_valid(action));
    assert!(runtime.poll_chickens().is_empty());
    runtime.event("round_prestart", 0);
    assert!(!runtime.action_valid(action));
    assert!(!runtime.cleanup_complete_for_round_transition_without_bombs());
    let pending_decoy_removal = runtime.take_projectile_cleanup();
    assert_eq!(pending_decoy_removal.len(), 1);
    assert!(!runtime.projectiles.is_clean(), "pending engine removal still gates recovery");
    for handle in runtime.take_chicken_cleanup() {
        crate::chicken_entities::remove(handle);
    }
    for handle in runtime.take_suicide_feedback_cleanup() {
        crate::suicide::remove_feedback(handle);
    }
    assert_eq!(*LIFECYCLE_REMOVED_HANDLES.lock().unwrap(), [501, 503, 901]);
    assert!(!runtime.cleanup_complete_for_round_transition_without_bombs());
    let context = runtime.take_prestart_context().expect("prestart has a runtime cleanup context");
    runtime.finish_round_prestart(context);
    assert_eq!(runtime.controller.phase(), Phase::Idle);
    assert!(!runtime.effects_ready);

    runtime.event("round_start", 0);
    assert_eq!(runtime.controller.phase(), Phase::Idle);
    assert!(!runtime.effects_ready);
    let active_round = runtime.controller.generation();
    assert_ne!(active_round, first_round);
    assert!(runtime.ordinary_chickens.entities.contains(500, active_round));
    assert_eq!(runtime.public_properties.model_scale_snapshot(500), Some((1.0, 0.75)));
    assert!(!runtime.suicides.feedback.is_empty());
    assert!(!LIFECYCLE_REMOVED_HANDLES.lock().unwrap().contains(&502));

    unsafe { lifecycle_remove_entity(502) };
    runtime.finish_projectile_action(pending_decoy_removal[0], crate::projectiles::ActionResult::Removed(true));
    runtime.recover_incomplete_effects();
    assert!(runtime.effects_ready);
    assert!(runtime.projectiles.is_clean());

    let actions = runtime.update();
    assert!(runtime.ordinary_chickens.entities.contains(500, active_round));
    assert!(!runtime.suicides.feedback.is_empty());
    assert!(!actions.iter().any(|action| matches!(
        action,
        EngineAction::Chicken(chickens::Action::Remove(500)) | EngineAction::Suicide(suicide::Action::RemoveFeedback(900))
    )));

    runtime.controller.set_enabled(false);
    runtime.public_properties.discard_map_state();
    runtime.cleanup_effects(false);
    assert!(runtime.ordinary_chickens.entities.is_empty());
    assert!(runtime.suicides.feedback.is_empty());
    runtime.take_chicken_cleanup();
    runtime.take_suicide_feedback_cleanup();
    assert!(runtime.cleanup_complete());

    TAKEOVER_CHICKEN_TARGET.store(-1, Ordering::Relaxed);
    unsafe {
        clear_takeover_imports();
        s2sdk::__s2sdk_RemoveEntity = None;
    }
    LIFECYCLE_REMOVED_HANDLES.lock().unwrap().clear();
    TAKEOVER_GAME_TIME.store(previous_game_time, Ordering::Relaxed);
    crate::CHICKEN_DAMAGE_ACTIVE.store(previous_damage_active, Ordering::Release);
}

#[test]
fn prestarted_round_start_waits_for_a_delayed_bomb_removal_ack_without_losing_round_cleanup_reason() {
    use crate::s2sdk;
    use funrounds_core::Phase;
    use std::sync::atomic::Ordering;

    unsafe extern "C" fn time() -> f32 {
        0.0
    }

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    LIFECYCLE_REMOVED_HANDLES.lock().unwrap().clear();
    let previous_damage_active = crate::CHICKEN_DAMAGE_ACTIVE.swap(false, Ordering::AcqRel);
    TAKEOVER_TICK.store(2, Ordering::Relaxed);
    TAKEOVER_CHICKEN_TARGET.store(500, Ordering::Relaxed);
    unsafe {
        install_takeover_imports();
        s2sdk::__s2sdk_GetMaxClients = Some(lifecycle_empty_clients);
        s2sdk::__s2sdk_IsValidEntHandle = Some(lifecycle_entity_valid);
        s2sdk::__s2sdk_GetEntityClassname = Some(lifecycle_entity_class);
        s2sdk::__s2sdk_GetEntSchema2 = Some(lifecycle_entity_schema);
        s2sdk::__s2sdk_GetEntityAbsOrigin = Some(lifecycle_entity_origin);
        s2sdk::__s2sdk_RemoveEntity = Some(lifecycle_remove_entity);
        s2sdk::__s2sdk_FindConVar = Some(lifecycle_find_convar);
    }

    let _time = unsafe {
        mock_imports! { s2sdk::__s2sdk_GetGameTime = time; }
    };
    let mut runtime = running_chicken_runtime(
        r#"{
    "chicken": {},
    "modes": [
        {
            "id": "wait-for-removal",
            "enabled": true,
            "name": "Wait for removal",
            "description": "Round start remains a round-transition cleanup wait"
        }
    ]
}"#,
        "wait-for-removal",
    );
    let first_round = runtime.controller.generation();
    assert!(runtime.ordinary_chickens.entities.track(500, first_round));
    assert!(runtime.track_suicide_feedback(900, 0.0));
    runtime.bombs.seed_round_end_display_fixture(first_round, 901, 500);

    runtime.event("round_end", 0);
    assert!(runtime.round_transition_waiting);
    runtime.event("round_prestart", 0);
    let context = runtime.take_prestart_context().expect("prestart records the pending round selection");

    // The prestart helper cleanup reports a temporary entity as retiring,
    // but the engine still exposes its handle until the round reset.
    runtime.bombs.cleanup().unwrap();
    let cleanup = runtime.take_bomb_actions().pop().expect("prestart bomb cleanup was queued");
    runtime.finish_bomb_action(cleanup, Ok(crate::bombs::ActionResult::Cleaned(vec![502])));
    runtime.finish_round_prestart(context);
    assert_eq!(runtime.controller.phase(), Phase::Preparing);
    assert_eq!(runtime.controller.current_mode().map(|mode| mode.id.as_str()), Some("wait-for-removal"));
    assert_eq!(runtime.prestarted_round, Some(runtime.controller.round_key(2)));
    assert!(!runtime.effects_ready);
    assert!(runtime.round_transition_waiting);

    runtime.event("round_start", 0);
    assert_eq!(runtime.controller.phase(), Phase::Idle);
    assert!(!runtime.effects_ready);
    assert!(
        runtime.round_transition_waiting,
        "the unconfirmed normal round start must retain its cleanup reason"
    );
    assert!(runtime.ordinary_chickens.entities.contains(500, runtime.controller.generation()));
    assert!(!runtime.suicides.feedback.is_empty());

    let removal = runtime
        .take_bomb_actions()
        .pop()
        .expect("round reset retries the still-live entity removal");
    unsafe { lifecycle_remove_entity(502) };
    runtime.finish_bomb_action(removal, Ok(crate::bombs::ActionResult::Removed(502)));
    runtime.recover_incomplete_effects();
    assert!(runtime.effects_ready);
    assert!(runtime.round_transition_waiting);
    let actions = runtime.update();
    assert!(runtime.ordinary_chickens.entities.contains(500, runtime.controller.generation()));
    assert!(!runtime.suicides.feedback.is_empty());
    assert!(!actions.iter().any(|action| matches!(
        action,
        EngineAction::Chicken(chickens::Action::Remove(500)) | EngineAction::Suicide(suicide::Action::RemoveFeedback(900))
    )));

    TAKEOVER_CHICKEN_TARGET.store(-1, Ordering::Relaxed);
    drop(_time);
    unsafe {
        clear_takeover_imports();
        s2sdk::__s2sdk_RemoveEntity = None;
    }
    LIFECYCLE_REMOVED_HANDLES.lock().unwrap().clear();
    crate::CHICKEN_DAMAGE_ACTIVE.store(previous_damage_active, Ordering::Release);
}

#[test]
fn round_prestart_drains_in_flight_fuses_and_removals_before_selecting_the_queued_mode() {
    use crate::{imomoe_native_base, runtime::proximity, s2sdk};
    use funrounds_core::{Capabilities, GrenadeKind, NextMode, Phase};
    use std::sync::atomic::Ordering::{AcqRel, Acquire, Relaxed, Release};

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _reset = ResetGrenadeGuidanceRuntimeImports;
    let previous_active = crate::ACTIVE.swap(true, AcqRel);
    let previous_panic = crate::PANIC_PENDING.swap(false, AcqRel);
    LIFECYCLE_REMOVED_HANDLES.lock().unwrap().clear();
    unsafe { install_takeover_imports() };
    let mut observations = Vec::new();
    for kind in [GrenadeKind::He, GrenadeKind::Smoke] {
        install_grenade_guidance_runtime_imports();
        unsafe {
            s2sdk::__s2sdk_IsValidEntHandle = Some(prestart_projectile_valid);
            s2sdk::__s2sdk_EntHandleToEntPointer = Some(prestart_entity_pointer);
            s2sdk::__s2sdk_GetEntSchema2 = Some(prestart_entity_schema);
            s2sdk::__s2sdk_GetEntityClassname = Some(if kind == GrenadeKind::He {
                grenade_guidance_runtime_class
            } else {
                prestart_smoke_class
            });
            s2sdk::__s2sdk_FindConVar = Some(lifecycle_find_convar);
            s2sdk::__s2sdk_RemoveEntity = Some(lifecycle_remove_entity);
            imomoe_native_base::__imomoe_native_base_GetGrenadeDetonationState = Some(prestart_native_fuse_state);
            imomoe_native_base::__imomoe_native_base_SetGrenadeDetonationHold = Some(prestart_set_native_fuse_hold);
        }
        let config = r#"{"modes":[
            {"id":"throw","enabled":true,"name":"Throw","description":"Old round",
             "abilities":{"grenade_guidance":{},"random_grenade_fuse":{"grenades":["smokegrenade"],"short_seconds":[4.0]}}},
            {"id":"next","enabled":true,"name":"Next","description":"Queued round"}
        ]}"#;
        let mut runtime = running_chicken_runtime_with_capabilities(
            config,
            "throw",
            Capabilities {
                grenade_guidance: true,
                random_grenade_fuse: true,
                extended_random_fuse: funrounds_core::GrenadeSet::ALL,
                bomb_tracking: true,
                health: true,
                armor: true,
                helmet: true,
                gravity: true,
                speed: true,
                ..Capabilities::default()
            },
        );
        runtime.grenade_guidance_spawn_listener_ready = true;
        assert!(runtime.players.connect(1));
        runtime.players.spawn(1, 1, 100).unwrap();
        runtime.controllers.insert(1, 101);
        runtime.observe_proximity_throw(1, Some(kind));
        runtime.update_proximity_with_spawned_entities(
            12,
            &[proximity::SpawnObservation {
                handle: -800,
                tick: 10,
                epoch: crate::GRENADE_GUIDANCE_SPAWN_EPOCH.load(Acquire),
                game_time: 4.0,
            }],
        );
        runtime.controller.force_next(NextMode::Id("next".into())).unwrap();
        // An unowned equipment drop and a retired helper must also be deleted.
        runtime
            .equipment_lifecycle
            .record_world_drop(runtime.equipment_lifecycle.map_epoch(), 501, true);
        runtime.projectiles.retire(502);
        assert!(crate::RUNTIME.lock().unwrap().replace(runtime).is_none());
        if kind == GrenadeKind::He {
            let action = queued_grenade_guidance_action(crate::RUNTIME.lock().unwrap().as_ref().unwrap());
            GUIDANCE_VISIBILITY_TRACES.store(0, Relaxed);
            crate::process_grenade_guidance_action(action);
            assert!(*GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap() > 5.0);
            assert!(
                GUIDANCE_VISIBILITY_TRACES.load(Relaxed) <= 2,
                "one sight check on entry and one after the fuse write"
            );
        } else {
            let action = crate::RUNTIME
                .lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .take_immediate_random_grenade_fuses()
                .pop()
                .unwrap();
            crate::process_random_grenade_fuse(action);
            assert!(PRESTART_NATIVE_FUSE_HELD.load(Relaxed));
        }

        unsafe { s2sdk::__s2sdk_GetMaxClients = Some(lifecycle_empty_clients) };
        // Run both engine callbacks on the same tick without a game-frame drain.
        unsafe { crate::on_event(&plugify::Str::from_str("round_prestart"), 0, false) };
        let fuse_after_prestart = *GRENADE_GUIDANCE_RUNTIME_FUSE.lock().unwrap();
        let hold_after_prestart = PRESTART_NATIVE_FUSE_HELD.swap(false, Relaxed);
        let removed_after_prestart = LIFECYCLE_REMOVED_HANDLES.lock().unwrap().clone();
        let mode_after_prestart = crate::RUNTIME
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .controller
            .current_mode()
            .map(|mode| mode.id.clone());
        unsafe { crate::on_event(&plugify::Str::from_str("round_start"), 0, false) };
        let runtime = crate::RUNTIME.lock().unwrap().take().unwrap();
        LIFECYCLE_REMOVED_HANDLES.lock().unwrap().clear();
        observations.push((
            kind,
            fuse_after_prestart,
            hold_after_prestart,
            removed_after_prestart,
            mode_after_prestart,
            runtime,
        ));
    }
    unsafe {
        clear_takeover_imports();
        s2sdk::__s2sdk_RemoveEntity = None;
        imomoe_native_base::__imomoe_native_base_GetGrenadeDetonationState = None;
        imomoe_native_base::__imomoe_native_base_SetGrenadeDetonationHold = None;
    }
    crate::ACTIVE.store(previous_active, Release);
    assert!(!crate::PANIC_PENDING.swap(previous_panic, AcqRel));

    for (kind, fuse, held, removed, prestarted_mode, runtime) in observations {
        assert_eq!(fuse, 5.0, "{kind:?} fuse after prestart");
        assert!(!held, "{kind:?} native hold after prestart");
        assert_eq!(removed, [501, 502], "{kind:?} removals before round_start");
        assert_eq!(prestarted_mode.as_deref(), Some("next"), "{kind:?}");
        assert_eq!(runtime.controller.current_mode().map(|mode| mode.id.as_str()), Some("next"), "{kind:?}");
        assert_eq!(runtime.controller.forced_next(), None, "{kind:?}");
        assert_eq!(runtime.controller.phase(), Phase::Preparing, "{kind:?}");
        assert!(runtime.effects_ready, "{kind:?}");
    }
}

static PRESTART_NATIVE_FUSE_HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

unsafe extern "C" fn prestart_native_fuse_state(_: i32, _: i32) -> i32 {
    0
}

unsafe extern "C" fn prestart_set_native_fuse_hold(handle: i32, _: i32, operation: i32) -> bool {
    handle == -800
        && match operation {
            0 => PRESTART_NATIVE_FUSE_HELD.swap(false, std::sync::atomic::Ordering::Relaxed),
            1 => !PRESTART_NATIVE_FUSE_HELD.swap(true, std::sync::atomic::Ordering::Relaxed),
            _ => false,
        }
}

unsafe extern "C" fn prestart_smoke_class(_: i32) -> plugify::Str {
    plugify::Str::from_str("smokegrenade_projectile")
}

unsafe extern "C" fn prestart_projectile_valid(handle: i32) -> bool {
    matches!(handle, -800 | 100 | 101 | 102 | 200 | 501 | 502)
}

unsafe extern "C" fn prestart_entity_pointer(handle: i32) -> usize {
    match handle {
        501 | 502 => handle as usize,
        _ => unsafe { grenade_guidance_runtime_handle_to_pointer(handle) },
    }
}

unsafe extern "C" fn prestart_entity_schema(entity: usize, class: &plugify::Str, field: &plugify::Str, _: i32) -> i64 {
    match (class.as_str(), field.as_str(), entity) {
        // Deletion is acknowledged even while the full handle is still valid.
        ("CEntityInstance", "m_pEntity", 501 | 502) => entity as i64 + 1000,
        ("CEntityIdentity", "m_flags", 1501 | 1502) if LIFECYCLE_REMOVED_HANDLES.lock().unwrap().contains(&(entity as i32 - 1000)) => 1 << 9,
        _ => 0,
    }
}

#[test]
fn formal_prestart_drains_warmup_afterburn_before_same_tick_round_start() {
    use funrounds_core::{Phase, PlayerTask};

    let mut runtime = running_chicken_runtime(
        r#"{
    "warmup": {
        "loadout": {
            "clear_weapons": "none",
            "give_weapons": "none",
            "give_knife": "none",
            "ammo": "inherit",
            "fast_switch": false
        },
        "movement": {
            "self_push": false
        },
        "rules": {
            "respawn": false
        }
    },
    "modes": [
        {
            "id": "first",
            "enabled": true,
            "name": "First",
            "description": "First formal round following warmup"
        }
    ]
}"#,
        "first",
    );
    assert!(runtime.controller.start_warmup());
    runtime.warmup_active = true;
    runtime.round = None;
    runtime.prestarted_round = None;
    let player = LivePlayer {
        slot: 2,
        controller_handle: 102,
        pawn_handle: 200,
    };
    let task = PlayerTask {
        player: runtime.players.identity(player.slot).unwrap(),
        round: runtime.controller.generation(),
    };
    assert!(runtime.afterburns.refresh(task, player, 0.0, 120.0));
    assert!(runtime.afterburns.record_flame(task, player, 903, 0.0));

    let result = run_round_prestart_then_immediate_round_start(runtime);
    assert!(!result.panic_pending);
    assert_eq!(result.removed_after_prestart, [903]);
    assert_eq!(result.mode_after_prestart.as_deref(), Some("first"));
    assert_eq!(result.mode_after_round_start.as_deref(), Some("first"));
    assert_eq!(result.phase_after_round_start, Phase::Preparing);
    assert!(result.effects_ready_after_round_start);
}

#[test]
fn prestart_cleanup_completes_before_formal_selection_and_warmup_disable() {
    use crate::s2sdk;
    use funrounds_core::v2::RoundController;
    use funrounds_core::{Capabilities, Phase};
    use rand::{SeedableRng, rngs::StdRng};
    use std::{collections::HashMap, path::PathBuf, sync::atomic::Ordering, thread::current};

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    TAKEOVER_TICK.store(100, Ordering::Relaxed);
    TAKEOVER_HELPER_VALID.store(true, Ordering::Relaxed);
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    TAKEOVER_OBSERVER.store(false, Ordering::Relaxed);
    TAKEOVER_BUY_TIME.store(15.0f32.to_bits(), Ordering::Relaxed);
    TAKEOVER_HEALTHSHOT_HEALTH.store(100.0f32.to_bits(), Ordering::Relaxed);
    TAKEOVER_HEALTHSHOT_ALLOW_AT_FULL.store(0, Ordering::Relaxed);
    TAKEOVER_FAIL_HEALTHSHOT_HEALTH_RESTORE.store(false, Ordering::Relaxed);
    unsafe { install_takeover_imports() };
    unsafe {
        s2sdk::__s2sdk_FindConVar = Some(takeover_find_convar);
        s2sdk::__s2sdk_GetConVarValue = Some(takeover_get_convar);
        s2sdk::__s2sdk_SetConVarValue = Some(takeover_set_convar);
    }

    let capabilities = Capabilities {
        bomb_tracking: true,
        healthshot: true,
        health: true,
        armor: true,
        helmet: true,
        gravity: true,
        speed: true,
        equipment: true,
        clear_weapons: true,
        give_weapons: true,
        give_knife: true,
        ammo: true,
        fast_switch: true,
        self_push: true,
        respawn: true,
        buy_time: true,
        ..Capabilities::default()
    };
    let config = super::parse_test_config(
        r#"{
    "schema_version": 2,
    "defaults":{"base":{"mechanisms":{"healthshot":{}}}},
    "modes": [
        {
            "id": "after-display",
            "enabled": true,
            "name": "After display",
            "description": "Prestart cleanup must finish before this mode is selected",
            "world":{"buy_time":42.0}
        }
    ],
    "warmup":{
        "base":{
            "loadout":{"weapons":{"give":["ak47","glock","hegrenade"]}},
            "mechanisms":{"healthshot":{}}
        }
    }
}"#,
    )
    .unwrap();
    let mut controller = RoundController::new(Some(config), capabilities).unwrap();
    let previous_round = controller.round_key(99);
    let mut rng = StdRng::seed_from_u64(31);
    assert!(controller.start_round(previous_round, false, &mut rng));
    assert!(controller.freeze_end(previous_round));

    let mut bombs = crate::bombs::Bombs::default();
    bombs.seed_round_end_display_fixture(controller.generation(), 123, 2048);
    let mut runtime = Runtime {
        listener_demand: ModeListenerDemand::from_config(controller.config()),
        round_demands: controller
            .current_mode()
            .zip(controller.config())
            .map_or_else(Vec::new, |(mode, config)| {
                funrounds_core::v2::missing_capabilities_for_mode(Capabilities::default(), mode, config, false)
            }),
        controller,
        config_path: PathBuf::new(),
        i18n_path: PathBuf::new(),
        texts: funrounds_core::TextBundle::embedded("zh-CN").unwrap(),
        pending_texts: None,
        game_thread: current().id(),
        rng,
        last_tick: Some(99),
        round: Some(previous_round),
        round_log: crate::runtime::RoundLog::default(),
        prestarted_round: None,
        players: funrounds_core::PlayerTracker::default(),
        controllers: HashMap::new(),
        pending_takeovers: Vec::new(),
        pending: Vec::new(),
        equipment_lifecycle: crate::effects::equipment::EquipmentLifecycle::default(),
        grenade_rain: crate::runtime::grenade_rain::Rain::default(),
        wood_build: Default::default(),
        wood_build_runtime_ready: false,
        reload_sync: crate::runtime::reload_sync::Reload::default(),
        hud: Default::default(),
        effects: HashMap::new(),
        retired_effects: Vec::new(),
        death_presentation: Default::default(),
        third_person_map_detach_pending: false,
        birth_layers: Default::default(),
        shared_weapon_draws: Default::default(),
        player_weapon_draws: Default::default(),
        parameters: crate::parameters::Parameters::default(),
        mutators: None,
        personal_grants: Default::default(),
        healthshot: healthshot::State::default(),
        ground_reverse: crate::ground_reverse::GroundReverse::default(),
        air_strafe: Default::default(),
        pose_motion: Default::default(),
        player_ground_support: Default::default(),
        player_bunnyhop: Default::default(),
        night_vision: crate::night_vision::NightVision::default(),
        ghost: crate::effects::GhostRuntime::default(),
        silhouette_glow: crate::effects::SilhouetteGlowRuntime::default(),
        identification: crate::identification::Identification::default(),
        team_names: crate::parameters::Parameters::default(),
        last_name: None,
        welcomes: Vec::new(),
        preferences: None,
        effects_ready: true,
        capability_reasons: Vec::new(),
        faults: crate::fault::Faults::new(capabilities),
        team_match: None,
        football: crate::runtime::football::State::default(),
        chrono: Default::default(),
        devour: Default::default(),
        assist: Default::default(),
        weapon_charge: Default::default(),
        fire_rate_cycle_offset: None,
        rewind: Default::default(),
        recipe_hurt: Default::default(),
        rules: Default::default(),
        knife_strikes: Default::default(),
        team_conversions: Default::default(),
        target_attack_callback_attempted: false,
        recoil_impulse: Default::default(),
        team_flash: Default::default(),
        leave_chicken: Default::default(),
        c4_access: crate::runtime::c4_access::State::default(),
        periodic_movement: None,
        money_income: Default::default(),
        respawning: respawn::State::default(),
        bombs,
        carrier_chicken: Default::default(),
        projectiles: crate::projectiles::Projectiles::default(),
        launcher_flights: Default::default(),
        boss: Default::default(),
        hostage_rescue: crate::compat::hostage_rescue::State::default(),
        chickens: crate::chicken_adapter::ChickenAdapter::default(),
        ordinary_chickens: chickens::State::default(),
        use_target_hook_ready: false,
        grapple_bomb_use_ready: true,
        use_target_hook_requested: false,
        use_target_probe_retry_at: 0.0,
        grapple: crate::runtime::grapple::State::default(),
        grenade_guidance_spawn_listener_available: false,
        grenade_guidance_spawn_listener_requested: false,
        grenade_guidance_spawn_listener_ready: false,
        grenade_guidance_probe_ready: false,
        composed: crate::runtime::composed::State::default(),
        regions: crate::runtime::regions::State::default(),
        shooting: crate::runtime::shooting::State::default(),
        proximity: crate::runtime::proximity::State::default(),
        teamkills: crate::runtime::teamkill::State::default(),
        afterburns: crate::afterburn::Afterburns::default(),
        impacts: Vec::new(),
        chicken_impacts: Vec::new(),
        combat: combat::State::default(),
        suicides: crate::suicide::Suicides::default(),
        death_explosives: suicide::DeathExplosions::default(),
        potato_mines: Default::default(),
        engine_actions: Vec::new(),
        equipment_in_flight: 0,
        settling_loadouts: Vec::new(),
        pending_round_bgm: None,
        prestart_context: None,
        warmup_active: false,
        warmup_activation_pending: false,
        warmup_round_faulted: false,
        round_transition_waiting: false,
        public_properties: public_properties::State::default(),
    };

    runtime.healthshot_hook_ready();
    runtime.sync_healthshot_override().expect("configured healthshot override is applied");
    assert!(runtime.healthshot_active());
    assert!(runtime.healthshot.settled(true));
    assert_eq!(f32::from_bits(TAKEOVER_HEALTHSHOT_HEALTH.load(Ordering::Relaxed)), 0.0);
    assert_eq!(TAKEOVER_HEALTHSHOT_ALLOW_AT_FULL.load(Ordering::Relaxed), 1);
    assert!(runtime.cleanup_complete_without_bombs());

    runtime.event("round_end", 0);
    assert_eq!(runtime.controller.phase(), Phase::Idle);
    assert!(!runtime.bombs.is_clean());
    assert!(runtime.take_bomb_actions().is_empty());

    TAKEOVER_TICK.store(101, Ordering::Relaxed);
    runtime.event("round_prestart", 0);
    let context = runtime.take_prestart_context().expect("round_prestart records its selection context");
    assert_eq!(runtime.controller.phase(), Phase::Idle);
    assert!(runtime.controller.current_mode().is_none());

    let cleanup = runtime.take_bomb_actions();
    assert_eq!(cleanup.len(), 1);
    assert!(cleanup[0].is_cleanup());
    for action in cleanup {
        runtime.finish_bomb_action(action, Ok(crate::bombs::ActionResult::Cleaned(vec![2048])));
    }

    assert!(runtime.cleanup_complete_without_bombs());
    runtime.finish_round_prestart(context);

    assert_eq!(runtime.controller.phase(), Phase::Preparing);
    assert_eq!(runtime.controller.current_mode().map(|mode| mode.id.as_str()), Some("after-display"));
    assert!(!runtime.effects_ready);
    assert!(!runtime.bombs.is_clean());
    assert!(!runtime.parameters.is_restored());
    assert_eq!(f32::from_bits(TAKEOVER_BUY_TIME.load(Ordering::Relaxed)), 42.0);
    assert_eq!(runtime.prestarted_round, Some(runtime.controller.round_key(101)));

    runtime.recover_incomplete_effects();
    assert!(!runtime.parameters.is_restored());
    assert_eq!(f32::from_bits(TAKEOVER_BUY_TIME.load(Ordering::Relaxed)), 42.0);

    TAKEOVER_HELPER_VALID.store(false, Ordering::Relaxed);
    runtime.players.connect(2);
    let identity = runtime.players.spawn(2, 101, 200).expect("mock player gets its current pawn identity");
    runtime.controllers.insert(2, 102);
    let current_round = runtime.controller.generation();
    runtime.pending.push((
        funrounds_core::PlayerTask {
            player: identity,
            round: current_round,
        },
        101,
        PendingAction::Loadout,
    ));

    // The new-round queue is independent of whether the old round has finished cleanup.
    assert!(!runtime.cleanup_complete_except_prestart_parameters_and_bombs());
    assert!(runtime.confirm_prestarted_round_reset());
    assert!(runtime.effects_ready);
    assert!(runtime.bombs.is_clean());
    assert_eq!(runtime.pending.len(), 1, "confirmation preserves the valid loadout for normal execution");
    runtime.pending.clear();

    runtime.cleanup_effects(false);
    runtime.restore_team_names();
    runtime.controller.clear_active_round();
    runtime.round = None;
    runtime.prestarted_round = None;
    runtime.finish_recovery();
    assert!(runtime.controller.start_warmup());
    runtime.refresh_round_demands();
    runtime.sync_healthshot_override().unwrap();
    runtime.warmup_active = true;
    // `round_prestart` begins this cleanup even while its selection context is warmup.
    runtime.bombs.begin_round_prestart_cleanup();
    assert!(!runtime.bombs.is_clean());
    runtime.finish_round_prestart((102, true));
    assert_eq!(runtime.controller.phase(), Phase::Idle);
    assert!(runtime.prestarted_round.is_none());
    assert!(runtime.warmup_activation_pending);
    assert!(runtime.bombs.is_clean());
    assert!(runtime.effects_ready);
    assert!(runtime.healthshot.settled(false));

    assert!(runtime.controller.start_warmup());
    runtime.refresh_round_demands();
    runtime.sync_healthshot_override().unwrap();
    runtime.controller.stop_warmup();
    runtime.refresh_round_demands();
    runtime.healthshot.stop_hooks();
    TAKEOVER_FAIL_HEALTHSHOT_HEALTH_RESTORE.store(true, Ordering::Relaxed);
    assert!(runtime.sync_healthshot_override().is_err());
    assert!(!runtime.healthshot_active());
    assert!(!runtime.healthshot.settled(false));
    assert!(!runtime.cleanup_complete_without_bombs());
    assert_eq!(f32::from_bits(TAKEOVER_HEALTHSHOT_HEALTH.load(Ordering::Relaxed)), 0.0);
    assert_eq!(TAKEOVER_HEALTHSHOT_ALLOW_AT_FULL.load(Ordering::Relaxed), 0);

    TAKEOVER_FAIL_HEALTHSHOT_HEALTH_RESTORE.store(false, Ordering::Relaxed);
    runtime
        .sync_healthshot_override()
        .expect("healthshot restore retries after the failed ConVar write recovers");
    assert!(runtime.healthshot.settled(false));
    assert!(runtime.cleanup_complete_without_bombs());
    assert_eq!(f32::from_bits(TAKEOVER_HEALTHSHOT_HEALTH.load(Ordering::Relaxed)), 100.0);
    assert_eq!(TAKEOVER_HEALTHSHOT_ALLOW_AT_FULL.load(Ordering::Relaxed), 0);

    runtime.command(crate::commands::Command::Enable(false), -1).unwrap();
    assert!(runtime.shutdown().is_ok());

    runtime.command(crate::commands::Command::Enable(true), -1).unwrap();
    crate::legacy_textmsg::set_enabled(runtime.legacy_textmsg_enabled());
    assert!(crate::legacy_textmsg::filter_enabled());
    {
        let mut slot = crate::RUNTIME.lock().unwrap();
        assert!(slot.is_none());
        *slot = Some(runtime);
    }
    crate::contain_failure("test ABI callback failure");
    crate::apply_pending_fault().unwrap();
    assert!(!crate::PANIC_PENDING.load(std::sync::atomic::Ordering::Acquire));
    let mut runtime = crate::RUNTIME.lock().unwrap().take().expect("pending fault returns its runtime");
    assert!(!runtime.legacy_textmsg_enabled());
    assert!(!crate::legacy_textmsg::filter_enabled(), "ABI global stop disables the award filter");

    runtime.command(crate::commands::Command::Enable(true), -1).unwrap();
    crate::legacy_textmsg::set_enabled(runtime.legacy_textmsg_enabled());
    assert!(
        !crate::legacy_textmsg::filter_enabled(),
        "fr_enable must not reactivate a stopped runtime's award filter"
    );

    crate::legacy_textmsg::set_enabled(true);
    assert!(crate::legacy_textmsg::filter_enabled());
    runtime.record_fault(crate::fault::Fault::global("test direct global runtime stop"));
    assert!(!runtime.legacy_textmsg_enabled());
    assert!(
        !crate::legacy_textmsg::filter_enabled(),
        "direct global stop immediately disables the award filter"
    );
    runtime.command(crate::commands::Command::Enable(true), -1).unwrap();
    crate::legacy_textmsg::set_enabled(runtime.legacy_textmsg_enabled());
    assert!(
        !crate::legacy_textmsg::filter_enabled(),
        "fr_enable must not reactivate a directly stopped runtime's award filter"
    );
    crate::legacy_textmsg::set_enabled(false);

    unsafe { clear_takeover_imports() };
}

const TEAM_FLASH_CONFIG: &str = r#"{
    "schema_version":2,
    "warmup":{"base":{"mechanisms":{"no_team_flash":true}}},
    "modes":[
        {"id":"protected","enabled":true,"name":"Protected","description":"Team flash protection","base":{"mechanisms":{"no_team_flash":true}}},
        {"id":"native","enabled":true,"name":"Native","description":"Ordinary flash behavior"}
    ]
}"#;
static TEAM_FLASH_CALLS: std::sync::Mutex<Vec<bool>> = std::sync::Mutex::new(Vec::new());
static TEAM_FLASH_FAIL: std::sync::Mutex<Option<bool>> = std::sync::Mutex::new(None);

unsafe extern "C" fn set_team_flash(active: bool) -> bool {
    TEAM_FLASH_CALLS.lock().unwrap().push(active);
    *TEAM_FLASH_FAIL.lock().unwrap() != Some(active)
}

unsafe extern "C" fn no_team_flash_support() -> bool {
    false
}

fn team_flash_runtime() -> Runtime {
    running_chicken_runtime_with_capabilities(
        TEAM_FLASH_CONFIG,
        "protected",
        funrounds_core::Capabilities {
            team_flash: true,
            bomb_tracking: true,
            health: true,
            armor: true,
            helmet: true,
            gravity: true,
            speed: true,
            clear_weapons: true,
            give_knife: true,
            ammo: true,
            fast_switch: true,
            self_push: true,
            respawn: true,
            ..Default::default()
        },
    )
}

#[test]
fn team_flash_tracks_warmup_round_reload_disable_and_unload_retry() {
    use crate::commands::Command;
    use funrounds_core::NextMode;

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    let _restore = unsafe {
        mock_imports!(
            imomoe_native_base::__imomoe_native_base_SetTeamFlashProtection = set_team_flash;
            s2sdk::__s2sdk_GetGameTime = takeover_time;
            s2sdk::__s2sdk_PrintToServer = takeover_print;
        )
    };
    TEAM_FLASH_CALLS.lock().unwrap().clear();
    *TEAM_FLASH_FAIL.lock().unwrap() = None;

    let mut runtime = team_flash_runtime();
    assert!(runtime.controller.start_warmup());
    runtime.sync_team_flash().unwrap();
    assert!(!runtime.team_flash.is_clean());
    runtime.cleanup_effects(false);
    assert!(runtime.controller.stop_warmup());
    assert!(runtime.team_flash.is_clean());

    runtime.controller.force_next(NextMode::Id("protected".into())).unwrap();
    let round = runtime.controller.round_key(2);
    assert!(runtime.select_round(round, false, true));
    runtime.sync_team_flash().unwrap();
    assert!(runtime.team_flash.is_clean(), "freeze time does not protect");
    assert!(runtime.controller.freeze_end(round));
    runtime.sync_team_flash().unwrap();

    let root = std::env::temp_dir().join(format!("funrounds-team-flash-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    runtime.config_path = root.join("funrounds.jsonc");
    runtime.i18n_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../configs/i18n");
    std::fs::write(&runtime.config_path, TEAM_FLASH_CONFIG.replace(":true}", ":false}")).unwrap();
    let reload = runtime.command(Command::Reload, -1);
    std::fs::remove_file(&runtime.config_path).unwrap();
    std::fs::remove_dir(&root).unwrap();
    reload.unwrap();

    assert!(
        super::test_mode_state(runtime.controller.current_mode().unwrap())
            .mechanisms
            .no_team_flash
    );
    runtime.sync_team_flash().unwrap();
    let next = runtime.controller.round_key(3);
    runtime.cleanup_before_new_round(next);
    assert!(runtime.team_flash.is_clean());
    runtime.controller.force_next(NextMode::Id("protected".into())).unwrap();
    assert!(runtime.select_round(next, false, true));
    assert!(
        !super::test_mode_state(runtime.controller.current_mode().unwrap())
            .mechanisms
            .no_team_flash
    );
    assert!(runtime.controller.freeze_end(next));
    runtime.sync_team_flash().unwrap();

    let mut runtime = team_flash_runtime();
    runtime.sync_team_flash().unwrap();
    runtime.command(Command::Enable(false), -1).unwrap();
    assert!(runtime.team_flash.is_clean());

    let mut runtime = team_flash_runtime();
    runtime.sync_team_flash().unwrap();
    *TEAM_FLASH_FAIL.lock().unwrap() = Some(false);
    assert!(runtime.shutdown().is_err());
    assert!(!runtime.team_flash.is_clean());
    *TEAM_FLASH_FAIL.lock().unwrap() = None;
    runtime.shutdown().unwrap();
    assert!(runtime.team_flash.is_clean());
    assert_eq!(
        *TEAM_FLASH_CALLS.lock().unwrap(),
        [true, false, true, false, true, false, true, false, false]
    );
}

#[test]
fn team_flash_probe_and_activation_fault_only_exclude_the_dependent_mode() {
    use crate::fault::{Mechanism, Scope};
    use funrounds_core::NextMode;

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    let mut reasons = Vec::new();
    assert!(!super::super::team_flash::probe().record("team_flash", &mut reasons));
    assert!(reasons[0].contains("import:HasTeamFlashProtectionSupport"));
    assert!(reasons[0].contains("import:SetTeamFlashProtection"));
    let _restore = unsafe {
        mock_imports!(
            imomoe_native_base::__imomoe_native_base_HasTeamFlashProtectionSupport = no_team_flash_support;
            imomoe_native_base::__imomoe_native_base_SetTeamFlashProtection = set_team_flash;
            s2sdk::__s2sdk_GetGameTime = takeover_time;
            s2sdk::__s2sdk_PrintToServer = takeover_print;
        )
    };
    reasons.clear();
    assert!(!super::super::team_flash::probe().record("team_flash", &mut reasons));
    assert_eq!(reasons, ["team_flash:[native:team_flash]"]);

    let mut runtime = team_flash_runtime();
    let original = runtime.faults.capabilities();
    TEAM_FLASH_CALLS.lock().unwrap().clear();
    *TEAM_FLASH_FAIL.lock().unwrap() = Some(true);
    let fault = runtime.sync_team_flash().unwrap_err();
    *TEAM_FLASH_FAIL.lock().unwrap() = None;
    assert_eq!(fault.scope, Scope::Mechanism(Mechanism::TeamFlash));
    runtime.handle_fault(fault);
    assert_eq!(*TEAM_FLASH_CALLS.lock().unwrap(), [true, false]);
    assert!(runtime.team_flash.is_clean());
    assert_eq!(
        runtime.faults.capabilities(),
        funrounds_core::Capabilities {
            team_flash: false,
            ..original
        }
    );
    assert!(runtime.controller.force_next(NextMode::Id("protected".into())).is_err());
    assert!(runtime.controller.force_next(NextMode::Id("native".into())).is_ok());
    assert!(!runtime.controller.warmup_available());
}

#[test]
fn wave_respawn_keeps_dead_controllers_during_the_pawn_gap() {
    use crate::s2sdk;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
    static PAWN_READY: AtomicBool = AtomicBool::new(true);
    static TEAM_CHANGED: AtomicBool = AtomicBool::new(false);
    static TIME: AtomicU32 = AtomicU32::new(0);
    unsafe extern "C" fn pawn(slot: i32) -> usize {
        if slot == 2 && !PAWN_READY.load(Relaxed) {
            0
        } else {
            unsafe { takeover_current_pawn(slot) }
        }
    }
    unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
        if slot == 2 && TEAM_CHANGED.load(Relaxed) {
            s2sdk::CSTeam::CT
        } else {
            s2sdk::CSTeam::T
        }
    }
    unsafe extern "C" fn time() -> f32 {
        f32::from_bits(TIME.load(Relaxed))
    }
    unsafe extern "C" fn dead(_: i32) -> bool {
        false
    }
    unsafe extern "C" fn health(_: i32) -> i32 {
        0
    }

    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for scenario in [
        "ready",
        "no_pawn_at_death",
        "no_pawn_until_after_due",
        "pawn_gap_at_execution",
        "spawn",
        "reused",
        "team_changed",
        "fixed",
    ] {
        let rules = if scenario == "fixed" {
            r#""delay_seconds":8"#
        } else {
            r#""wave_seconds":8"#
        };
        let source = format!(
            r#"{{"modes":[{{"id":"composed","enabled":true,"name":"C","description":"C","rules":{{"respawn":{{"team":"terrorists",{rules}}}}}}}]}}"#
        );
        let (mut runtime, _imports) = composed_runtime(&source);
        add_composed_second(&mut runtime);
        runtime.players.death(2);
        runtime.players.death(5);
        TEAM_CHANGED.store(false, Relaxed);
        PAWN_READY.store(!matches!(scenario, "no_pawn_at_death" | "fixed"), Relaxed);
        TIME.store(100.0f32.to_bits(), Relaxed);
        let _wave = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_GetGameTime = time; s2sdk::__s2sdk_GetClientPawn = pawn; s2sdk::__s2sdk_GetClientTeam = team;
                s2sdk::__s2sdk_IsClientAlive = dead; s2sdk::__s2sdk_GetClientHealth = health; s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
            }
        };
        let settings = runtime.respawn_settings(2).unwrap();
        runtime.respawning.start_wave();
        for slot in [2, 5] {
            runtime.queue_respawn(slot, settings);
        }
        let mut actions = Vec::new();
        PAWN_READY.store(false, Relaxed);
        TIME.store(105.0f32.to_bits(), Relaxed);
        runtime.collect_respawn_actions(105.0, &mut actions);
        assert!(actions.is_empty());
        if scenario == "spawn" {
            runtime.players.spawn(2, 105, 200).unwrap();
        } else if scenario == "reused" {
            runtime.forget_player(2);
            runtime.connect(2);
        } else if scenario == "team_changed" {
            TEAM_CHANGED.store(true, Relaxed);
            runtime.collect_respawn_actions(106.0, &mut actions);
            TEAM_CHANGED.store(false, Relaxed);
        }
        PAWN_READY.store(scenario != "no_pawn_until_after_due", Relaxed);
        TIME.store(108.0f32.to_bits(), Relaxed);
        runtime.collect_respawn_actions(108.0, &mut actions);
        let mut slots = actions
            .drain(..)
            .map(|action| {
                assert!(runtime.action_valid(&action));
                match action {
                    EngineAction::Respawn(respawn::Action::Player(_, live, _)) => live.slot,
                    EngineAction::Respawn(respawn::Action::Wave(task, controller, team)) => {
                        if task.player.slot == 2 && scenario == "pawn_gap_at_execution" {
                            PAWN_READY.store(false, Relaxed);
                            assert!(!runtime.claim_wave_respawn(task, controller, team));
                            PAWN_READY.store(true, Relaxed);
                        } else {
                            assert!(runtime.claim_wave_respawn(task, controller, team));
                            assert!(!runtime.claim_wave_respawn(task, controller, team));
                        }
                        task.player.slot
                    }
                    _ => panic!("expected player respawn"),
                }
            })
            .collect::<Vec<_>>();
        slots.sort_unstable();
        assert_eq!(
            slots,
            if matches!(scenario, "ready" | "no_pawn_at_death" | "pawn_gap_at_execution") {
                vec![2, 5]
            } else {
                vec![5]
            },
            "{scenario}"
        );
        PAWN_READY.store(true, Relaxed);
        TIME.store(109.0f32.to_bits(), Relaxed);
        runtime.collect_respawn_actions(109.0, &mut actions);
        assert_eq!(
            actions.len(),
            usize::from(matches!(scenario, "no_pawn_until_after_due" | "pawn_gap_at_execution"))
        );
        if let [EngineAction::Respawn(respawn::Action::Wave(task, controller, team))] = actions.as_slice() {
            assert_eq!(task.player.slot, 2);
            assert!(runtime.action_valid(&actions[0]));
            assert!(runtime.claim_wave_respawn(*task, *controller, *team));
        }
    }
}

#[test]
fn optional_convar_rejection_or_uncertainty_keeps_the_other_draw_and_restores_at_round_end() {
    use crate::commands::Command;
    use funrounds_core::{Capabilities, Phase};
    use std::sync::{Mutex, atomic::Ordering::Relaxed};

    unsafe extern "C" fn formal53_console(_: i32, _: &plugify::Str) {}

    #[derive(Clone, Copy, PartialEq)]
    enum Response {
        Refuse,
        Restore,
        Pending,
        Accept,
    }
    static ENGINE: Mutex<(Response, f32, Vec<f32>)> = Mutex::new((Response::Accept, 5.5, Vec::new()));
    static CLIENTS: Mutex<Vec<(i32, String)>> = Mutex::new(Vec::new());
    static CASH_LIMIT_READS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    unsafe extern "C" fn in_game(slot: i32) -> bool {
        slot == 1 && ENGINE.lock().unwrap().0 == Response::Pending
    }
    unsafe extern "C" fn team(_: i32) -> crate::s2sdk::CSTeam {
        crate::s2sdk::CSTeam::T
    }
    unsafe extern "C" fn client_slots() -> i32 {
        2
    }
    unsafe extern "C" fn send(slot: i32, _: u64, value: &plugify::Str) {
        CLIENTS.lock().unwrap().push((slot, value.to_string()));
    }
    unsafe extern "C" fn find(name: &plugify::Str) -> u64 {
        match name.as_str() {
            "sv_accelerate" => 1,
            "mp_maxmoney" => {
                CASH_LIMIT_READS.fetch_add(1, Relaxed);
                2
            }
            _ => u64::from(u16::MAX),
        }
    }
    unsafe extern "C" fn get(_: u64) -> plugify::Str {
        plugify::Str::from_str(&ENGINE.lock().unwrap().1.to_string())
    }
    unsafe extern "C" fn set(_: u64, value: &plugify::Str, replicate: bool, _: bool) {
        if replicate {
            for slot in 0..2 {
                unsafe {
                    send(slot, 1, value);
                }
            }
        }
        let request: f32 = value.as_str().parse().unwrap();
        let mut engine = ENGINE.lock().unwrap();
        engine.2.push(request);
        engine.1 = match engine.0 {
            Response::Refuse => engine.1,
            Response::Restore | Response::Pending if request == 10.0 => 9.0,
            Response::Pending => 8.0,
            _ => request,
        };
    }

    let _serial = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    let _base = install_deferred_equipment_imports();
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetMaxClients = client_slots;
            s2sdk::__s2sdk_IsClientInGame = in_game;
            s2sdk::__s2sdk_GetClientTeam = team;
            s2sdk::__s2sdk_SendConVarValue = send;
            s2sdk::__s2sdk_GetEntSchema2 = lifecycle_entity_schema;
            s2sdk::__s2sdk_FindConVar = find;
            s2sdk::__s2sdk_GetConVarValue = get;
            s2sdk::__s2sdk_SetConVarValue = set;
        }
    };
    let caps = Capabilities {
        bomb_tracking: true,
        health: true,
        armor: true,
        helmet: true,
        gravity: true,
        speed: true,
        money: true,
        ground_acceleration: true,
        ..Default::default()
    };
    let source = r#"{"mutator_pools":{"motion":["ground_acceleration","gravity"]},"modes":[{"id":"motion","name":"Motion","description":"D","enabled":true,"economy":{"round_money_floor":1200},
        "mutators":{"all":{"pool":"motion","count":2,"gravity":0.6}}}]}"#;
    for (response, takeover) in [
        (Response::Refuse, false),
        (Response::Restore, false),
        (Response::Pending, false),
        (Response::Pending, true),
    ] {
        *ENGINE.lock().unwrap() = (response, 5.5, vec![]);
        CLIENTS.lock().unwrap().clear();
        let mut rt = running_chicken_runtime_with_capabilities(source, "motion", caps);
        rt.preferences = Some(crate::preferences::Preferences::test_empty());
        rt.players.clear();
        rt.controllers.clear();
        rt.prestarted_round = None;
        DEFERRED_TEST_TICK.store(110, Relaxed);
        CASH_LIMIT_READS.store(0, Relaxed);
        let _output = unsafe { mock_imports!(s2sdk::__s2sdk_PrintToConsole = formal53_console;) };
        rt.event("round_start", 0);
        let status = rt.command(Command::Status, -1).unwrap();
        if response != Response::Pending {
            assert_eq!(rt.controller.phase(), Phase::Preparing, "{status}");
            assert!(status.contains("world_mutators={Gravity} uncertain={}"), "{status}");
            assert!(status.contains("recovery=Ready cleanup_pending=false"), "{status}");
            let engine = ENGINE.lock().unwrap();
            assert!(CLIENTS.lock().unwrap().is_empty(), "never publish a rejected request");
            assert_eq!(engine.1, 5.5);
            assert_eq!(
                engine.2.as_slice(),
                if response == Response::Refuse { &[10.0][..] } else { &[10.0, 5.5][..] }
            );
            continue;
        }
        assert!(status.contains("world_mutators={Gravity} uncertain={GroundAcceleration}"), "{status}");
        assert!(rt.effects_ready, "the unaffected preset remains active");
        assert_eq!(rt.controller.current_mode().unwrap().id, "motion");
        assert_eq!(ENGINE.lock().unwrap().1, 8.0);
        rt.event("round_end", 0);
        rt.recover_incomplete_effects();
        let status = rt.command(Command::Status, -1).unwrap();
        assert!(status.contains("recovery=Recovering cleanup_pending=true"), "{status}");
        assert_eq!(ENGINE.lock().unwrap().1, 8.0);
        let sends = CLIENTS.lock().unwrap().clone();
        let (pairs, remainder) = sends.as_chunks::<2>();
        assert!(!pairs.is_empty() && remainder.is_empty() && pairs.iter().all(|pair| *pair == [(0, "8".into()), (1, "8".into())]));
        let before = {
            let mut engine = ENGINE.lock().unwrap();
            engine.0 = Response::Accept;
            if takeover {
                engine.1 = 7.0;
            }
            engine.2.len()
        };
        rt.recover_incomplete_effects();
        let status = rt.command(Command::Status, -1).unwrap();
        assert!(status.contains("recovery=Ready cleanup_pending=false"), "{status}");
        let engine = ENGINE.lock().unwrap();
        assert_eq!(engine.1, if takeover { 7.0 } else { 5.5 });
        assert_eq!(engine.2.len() - before, usize::from(!takeover));
        drop(engine);
        let sent = CLIENTS.lock().unwrap();
        if takeover {
            assert_eq!(*sent, sends);
        } else {
            assert_eq!(&sent[sends.len()..], [(0, "5.5".into()), (1, "5.5".into())]);
        }
        drop(sent);
        DEFERRED_TEST_TICK.store(130, Relaxed);
        rt.event("round_start", 0);
        let mutators = rt.mutators.as_ref().expect("world draw committed");
        assert!(
            mutators
                .occupied_world_keys()
                .contains(&funrounds_core::v2::MutatorKey::GroundAcceleration)
        );
        assert!(mutators.occupied_world_keys().contains(&funrounds_core::v2::MutatorKey::Gravity));
    }
}
