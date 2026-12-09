// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use crate::commands::Command;
use funrounds_core::Phase;

#[test]
fn departed_loadout_retires_only_its_receipt() {
    use crate::effects::equipment::Action as EquipmentAction;
    use std::sync::atomic::{AtomicI32, Ordering::Relaxed};

    // One created MP5 remains valid until the engine agrees to remove it.
    static LEAVE: AtomicI32 = AtomicI32::new(0);
    static REMOVE_TRIES: AtomicI32 = AtomicI32::new(0);
    unsafe extern "C" fn give(slot: i32, name: &plugify::Str) -> i32 {
        let handle = unsafe { deferred_test_give(slot, name) };
        if slot == 2 && LEAVE.load(Relaxed) != 0 {
            let mut guard = crate::RUNTIME.lock().unwrap();
            let rt = guard.as_mut().unwrap();
            assert_eq!(rt.equipment_in_flight, 1, "SDK callback runs after reserving the effect");
            rt.forget_player(2);
            DEFERRED_TEST_ALIVE_A.store(false, Relaxed);
            DEFERRED_TEST_HEALTH_A.store(0, Relaxed);
            if LEAVE.load(Relaxed) == 2 {
                rt.equipment_lifecycle.discard_map_state();
            }
        }
        handle
    }
    unsafe extern "C" fn remove(handle: i32) {
        assert_eq!(handle, 302);
        REMOVE_TRIES.fetch_add(1, Relaxed);
    }
    unsafe extern "C" fn valid(handle: i32) -> bool {
        (unsafe { deferred_test_valid(handle) }) && !(handle == 302 && REMOVE_TRIES.load(Relaxed) >= 2)
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    let active = crate::ACTIVE.swap(true, Relaxed);
    let panic = crate::PANIC_PENDING.swap(false, Relaxed);
    for leave in [0, 1, 2] {
        let _imports = install_deferred_equipment_imports();
        let _native = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_GiveNamedItem = give;
                s2sdk::__s2sdk_IsValidEntHandle = valid;
                s2sdk::__s2sdk_RemoveEntity = remove;
            }
        };
        LEAVE.store(leave, Relaxed);
        REMOVE_TRIES.store(0, Relaxed);

        let caps = deferred_warmup_runtime().controller.capabilities();
        let mut rt = running_chicken_runtime_with_capabilities(
            r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C",
               "loadout":{"weapons":["mp5sd"],"give_weapons":"all","give_knife":"none"},
               "stats":{"health":100,"armor":100,"health_decay":true,"health_decay_settings":{"interval":0.5,"percent":10,"floor_percent":100}}}]}"#,
            "composed",
            caps,
        );
        rt.players.clear();
        rt.controllers.clear();
        rt.prestarted_round = None;
        let round = rt.controller.generation();
        let mut loadout = |slot| {
            rt.players.connect(slot);
            let player = LivePlayer::resolve(slot).unwrap();
            rt.controllers.insert(slot, player.controller_handle);
            rt.players.spawn(slot, 2, player.pawn_handle as u32).unwrap();
            let task = rt.combat_task(player).unwrap();
            rt.prepare_birth(task);
            EngineAction::Loadout(task, player, vec!["mp5sd".into()])
        };
        let leaving = loadout(2);
        let peer = loadout(3);
        if leave == 0 {
            rt.forget_player(2);
            DEFERRED_TEST_ALIVE_A.store(false, Relaxed);
            DEFERRED_TEST_HEALTH_A.store(0, Relaxed);
        }
        assert!(rt.action_valid(&peer));
        *crate::RUNTIME.lock().unwrap() = Some(rt);
        crate::process_loadout_action(peer);
        crate::process_loadout_action(leaving);
        let peer_inventory = || unsafe { deferred_test_weapons(3) }.iter().copied().collect::<Vec<_>>();
        assert_eq!(
            peer_inventory(),
            [303],
            "leave stage {leave}: {:?}",
            DEFERRED_TEST_GIVE_NAMES.lock().unwrap()
        );

        let mut rt = crate::RUNTIME.lock().unwrap().take().unwrap();
        assert_eq!(rt.equipment_in_flight, 0);
        assert!(rt.effects_ready);
        assert!(!rt.effects.contains_key(&2));
        rt.recover_incomplete_effects();
        rt.retry_retired_effects();
        assert_eq!(rt.retired_effects.len(), usize::from(leave == 1));
        assert!(rt.combat.lives.contains_key(&3));
        assert!(rt.effects.contains_key(&3));
        DEFERRED_TEST_HEALTH_B.store(150, Relaxed);
        DEFERRED_TEST_TIME.store(10.0f32.to_bits(), Relaxed);
        rt.refresh_classic(None);
        assert!(
            DEFERRED_TEST_HEALTH_B.load(Relaxed) < 150,
            "the peer still receives the active mode's health decay"
        );
        assert_eq!(rt.controller.current_mode().unwrap().id, "composed");
        assert_eq!(rt.controller.generation(), round);

        // Across an actual cleanup boundary a still-owned receipt must block reuse.
        assert_eq!(rt.equipment_lifecycle.is_clean(), leave != 1);
        *crate::RUNTIME.lock().unwrap() = Some(rt);
        for attempt in 0..2 {
            let pending = crate::RUNTIME.lock().unwrap().as_mut().unwrap().take_equipment_cleanup();
            if leave == 1 {
                assert!(matches!(pending.as_slice(), [EquipmentAction::Remove { handle: 302, .. }]));
            } else {
                assert!(pending.is_empty());
            }
            for action in pending {
                crate::process_equipment_action(action);
            }
            assert_eq!(
                peer_inventory(),
                [303],
                "leave stage {leave}: {:?}",
                DEFERRED_TEST_GIVE_NAMES.lock().unwrap()
            );
            let guard = crate::RUNTIME.lock().unwrap();
            let rt = guard.as_ref().unwrap();
            assert!(rt.effects_ready);
            assert!(rt.effects.contains_key(&3));
            if leave == 1 {
                assert_eq!(rt.equipment_lifecycle.is_clean(), attempt == 1);
                assert_eq!(rt.retired_effects.is_empty(), attempt == 1);
            }
        }
        crate::RUNTIME.lock().unwrap().take();
    }
    crate::ACTIVE.store(active, Relaxed);
    crate::PANIC_PENDING.store(panic, Relaxed);
}

#[test]
fn c4_grant_refusals_do_not_interrupt_the_other_recipient() {
    use crate::{commands::Command, effects::equipment::Action as EquipmentAction, fault::Scope};
    use funrounds_core::{Capabilities, NextMode, Phase};
    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::Relaxed};

    static FAIL_SLOT: AtomicI32 = AtomicI32::new(-1);
    static FAIL_STAGE: AtomicI32 = AtomicI32::new(0);
    static CREATED: AtomicI32 = AtomicI32::new(0);
    static HELD: AtomicI32 = AtomicI32::new(0);
    static SELECTED: AtomicI32 = AtomicI32::new(0);
    static GIVES: AtomicI32 = AtomicI32::new(0);
    static REMOVES: AtomicI32 = AtomicI32::new(0);
    static ACCEPT_REMOVAL: AtomicBool = AtomicBool::new(true);
    static STOCK_ASSIGNMENT: AtomicBool = AtomicBool::new(true);
    static REFUSE_CONVAR: AtomicBool = AtomicBool::new(false);
    static LOG: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    unsafe extern "C" fn print(message: &plugify::Str) {
        LOG.lock().unwrap().push(message.to_string());
    }
    fn flag(slot: i32) -> i32 {
        1 << slot
    }
    fn failed(slot: i32, stage: i32) -> bool {
        FAIL_SLOT.load(Relaxed) == slot && FAIL_STAGE.load(Relaxed) == stage
    }
    unsafe extern "C" fn give(slot: i32, name: &plugify::Str) -> i32 {
        assert!(matches!(slot, 2 | 5) && name.as_str() == "weapon_c4");
        GIVES.fetch_add(1, Relaxed);
        if failed(slot, 1) {
            return -1;
        }
        CREATED.fetch_or(flag(slot), Relaxed);
        if !failed(slot, 2) {
            HELD.fetch_or(flag(slot), Relaxed);
        }
        800 + slot
    }
    unsafe extern "C" fn inv(slot: i32) -> plugify::Arr<i32> {
        plugify::Arr::from(if matches!(slot, 2 | 5) && HELD.load(Relaxed) & flag(slot) != 0 {
            vec![800 + slot]
        } else {
            vec![]
        })
    }
    unsafe extern "C" fn valid(handle: i32) -> bool {
        if matches!(handle, 802 | 805) {
            CREATED.load(Relaxed) & flag(handle - 800) != 0
        } else {
            unsafe { takeover_valid(handle) }
        }
    }
    unsafe extern "C" fn owner(handle: i32) -> i32 {
        if matches!(handle, 802 | 805) && HELD.load(Relaxed) & flag(handle - 800) != 0 {
            100 * (handle - 800)
        } else {
            -1
        }
    }
    unsafe extern "C" fn classname(handle: i32) -> plugify::Str {
        if matches!(handle, 802 | 805) {
            plugify::Str::from_str("weapon_c4")
        } else {
            unsafe { takeover_class(handle) }
        }
    }
    unsafe extern "C" fn select(slot: i32, _: i32) {
        if !failed(slot, 3) {
            SELECTED.fetch_or(flag(slot), Relaxed);
        }
    }
    unsafe extern "C" fn active(slot: i32) -> i32 {
        if SELECTED.load(Relaxed) & flag(slot) != 0 { 800 + slot } else { -1 }
    }
    unsafe extern "C" fn remove_weapon(slot: i32, handle: i32) {
        assert_eq!(handle, 800 + slot);
        HELD.fetch_and(!flag(slot), Relaxed);
    }
    unsafe extern "C" fn remove_entity(handle: i32) {
        assert!(matches!(handle, 802 | 805));
        REMOVES.fetch_add(1, Relaxed);
        if ACCEPT_REMOVAL.load(Relaxed) {
            CREATED.fetch_and(!flag(handle - 800), Relaxed);
        }
    }
    unsafe extern "C" fn find(name: &plugify::Str) -> u64 {
        if name.as_str() == "mp_give_player_c4" { 0 } else { u64::from(u16::MAX) }
    }
    unsafe extern "C" fn get(_: u64) -> plugify::Str {
        plugify::Str::from_str(if STOCK_ASSIGNMENT.load(Relaxed) { "1" } else { "0" })
    }
    unsafe extern "C" fn set(_: u64, value: &plugify::Str, _: bool, _: bool) {
        if !REFUSE_CONVAR.load(Relaxed) {
            STOCK_ASSIGNMENT.store(value.as_str() == "1", Relaxed);
        }
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports_lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (plain, _imports) = composed_runtime(r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C"}]}"#);
    let caps = Capabilities {
        c4_assignment: true,
        ..plain.controller.capabilities()
    };
    let source = r#"{"modes":[
        {"id":"assigned","enabled":true,"name":"C4","description":"two C4s","rules":{"c4_count":2}},
        {"id":"zero","enabled":true,"name":"Zero","description":"stock C4 is suppressed","rules":{"c4_count":0}}
    ]}"#;
    let _sdk = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientTeam = takeover_team;
            s2sdk::__s2sdk_GiveNamedItem = give; s2sdk::__s2sdk_GetClientWeapons = inv; s2sdk::__s2sdk_IsValidEntHandle = valid;
            s2sdk::__s2sdk_GetEntityOwner = owner; s2sdk::__s2sdk_GetEntityClassname = classname;
            s2sdk::__s2sdk_SelectWeapon = select; s2sdk::__s2sdk_GetClientActiveWeapon = active;
            s2sdk::__s2sdk_RemoveWeapon = remove_weapon; s2sdk::__s2sdk_RemoveEntity = remove_entity;
            s2sdk::__s2sdk_PrintToServer = print; s2sdk::__s2sdk_FindConVar = find; s2sdk::__s2sdk_GetConVarValue = get; s2sdk::__s2sdk_SetConVarValue = set;
        }
    };
    let previous_active = crate::ACTIVE.swap(true, Relaxed);
    let previous_panic = crate::PANIC_PENDING.swap(false, Relaxed);

    for (mode, failure) in [("assigned", 0), ("assigned", 1), ("assigned", 2), ("assigned", 3), ("zero", 0)] {
        let expected = if mode == "zero" { 0 } else { 2 };
        let initial = if mode == "zero" { flag(2) | flag(5) } else { 0 };
        for state in [&CREATED, &HELD] {
            state.store(initial, Relaxed);
        }
        for state in [&SELECTED, &GIVES, &REMOVES] {
            state.store(0, Relaxed);
        }
        LOG.lock().unwrap().clear();
        FAIL_STAGE.store(failure, Relaxed);
        ACCEPT_REMOVAL.store(failure < 2, Relaxed);
        STOCK_ASSIGNMENT.store(true, Relaxed);
        REFUSE_CONVAR.store(false, Relaxed);
        let mut rt = running_chicken_runtime_with_capabilities(source, mode, caps);
        rt.prestarted_round = None;
        add_composed_second(&mut rt);
        let round = rt.controller.generation();
        rt.parameters
            .apply_after_prestart(rt.controller.current_mode().unwrap(), Default::default())
            .unwrap();
        assert!(!STOCK_ASSIGNMENT.load(Relaxed));
        rt.queue_c4_assignment();
        let actions = std::mem::take(&mut rt.engine_actions);
        let grants: Vec<_> = actions
            .iter()
            .filter_map(|action| match action {
                EngineAction::Suicide(suicide::Action::GrantC4(_, player)) => Some(player.slot),
                _ => None,
            })
            .collect();
        assert_eq!(grants.len(), expected);
        let recipient = grants.first().copied().unwrap_or(2);
        let peer = if recipient == 2 { 5 } else { 2 };
        FAIL_SLOT.store(recipient, Relaxed);

        *crate::RUNTIME.lock().unwrap() = Some(rt);
        for action in actions {
            if let EngineAction::Suicide(action) = action {
                suicide::execute(action).unwrap();
            }
        }
        let mut rt = crate::RUNTIME.lock().unwrap().take().unwrap();
        assert_eq!(rt.controller.current_mode().unwrap().id, mode);
        assert_eq!(rt.controller.phase(), Phase::Running);
        assert_eq!(rt.controller.generation(), round);
        assert!(rt.controller.capabilities().c4_assignment);
        assert_eq!(rt.faults.operation_warning_count(), usize::from(failure != 0));
        crate::logging::poll();
        {
            let messages = LOG.lock().unwrap();
            let warnings: Vec<_> = messages.iter().filter(|message| message.contains("operation=c4.grant")).collect();
            assert_eq!(warnings.len(), usize::from(failure != 0));
            if let Some(warning) = warnings.first() {
                let handle = if failure == 1 { -1 } else { 800 + recipient };
                let warned = format!("slot={recipient} pawn={}: delivery not confirmed: handle={handle}", 100 * recipient);
                assert!(warning.contains(&warned));
            }
        }
        assert_eq!(GIVES.load(Relaxed), expected as i32);
        assert_eq!(
            HELD.load(Relaxed),
            match (mode, failure) {
                ("zero", _) => 0,
                (_, 0) => flag(2) | flag(5),
                _ => flag(peer),
            }
        );
        if expected > 0 {
            let peer_live = LivePlayer::resolve(peer).unwrap();
            assert!(crate::suicide::real_c4(peer_live, 800 + peer));
            assert_eq!(unsafe { active(peer) }, 800 + peer);
        }
        rt.queue_c4_assignment();
        assert!(rt.engine_actions.is_empty(), "no second assignment pass after a local failure");

        if failure >= 2 {
            assert_eq!(REMOVES.load(Relaxed), 1);
            assert_eq!(CREATED.load(Relaxed), flag(2) | flag(5));
            assert!(!rt.equipment_lifecycle.is_clean());
            let pending = rt.take_equipment_cleanup();
            assert!(matches!(pending.as_slice(), [EquipmentAction::Remove {handle, ..}] if *handle == 800 + recipient));
            *crate::RUNTIME.lock().unwrap() = Some(rt);
            for action in pending {
                crate::process_equipment_action(action);
            }
            rt = crate::RUNTIME.lock().unwrap().take().unwrap();
            assert!(!rt.equipment_lifecycle.is_clean(), "refused deletion must stay owned");
            ACCEPT_REMOVAL.store(true, Relaxed);
            let pending = rt.take_equipment_cleanup();
            *crate::RUNTIME.lock().unwrap() = Some(rt);
            for action in pending {
                crate::process_equipment_action(action);
            }
            rt = crate::RUNTIME.lock().unwrap().take().unwrap();
            assert!(rt.equipment_lifecycle.is_clean());
            assert_eq!(CREATED.load(Relaxed), flag(peer));
            assert_eq!(HELD.load(Relaxed), flag(peer));
        } else if mode == "zero" {
            assert_eq!(CREATED.load(Relaxed), 0);
            assert_eq!(REMOVES.load(Relaxed), 2);
        }

        assert!(!rt.command(Command::Status, -1).unwrap().contains("c4_assignment"));
        rt.command(Command::Next(NextMode::Id("assigned".into())), -1).unwrap();
        assert!(rt.controller.start_round(rt.controller.round_key(9), false, &mut rt.rng));
        assert_eq!(rt.controller.current_mode().unwrap().id, "assigned");
        rt.command(Command::Next(NextMode::Random), -1).unwrap();
        assert!(rt.controller.start_round(rt.controller.round_key(10), false, &mut rt.rng));
        assert!(rt.controller.current_mode().unwrap().world.c4_count.is_some());
        rt.parameters.restore_c4_assignment().unwrap();
        assert!(STOCK_ASSIGNMENT.load(Relaxed));
    }

    let mut rt = running_chicken_runtime_with_capabilities(source, "zero", caps);
    STOCK_ASSIGNMENT.store(true, Relaxed);
    REFUSE_CONVAR.store(true, Relaxed);
    let fault = rt
        .parameters
        .apply_after_prestart(rt.controller.current_mode().unwrap(), Default::default())
        .unwrap_err();
    assert!(matches!(fault.scope, Scope::Mechanism(crate::fault::Mechanism::C4Assignment)));
    rt.handle_fault(fault);
    assert!(!rt.controller.capabilities().c4_assignment);
    assert!(rt.command(Command::Status, -1).unwrap().contains("c4_assignment"));
    for id in ["assigned", "zero"] {
        assert!(
            rt.command(Command::Next(NextMode::Id(id.into())), -1)
                .unwrap_err()
                .contains("c4_assignment")
        );
    }
    rt.command(Command::Next(NextMode::Random), -1).unwrap();
    assert!(rt.controller.start_round(rt.controller.round_key(9), false, &mut rt.rng));
    assert!(rt.controller.current_mode().is_none());
    crate::ACTIVE.store(previous_active, Relaxed);
    crate::PANIC_PENDING.store(previous_panic, Relaxed);
}

#[test]
fn ammo_restore_failure_allows_rounds_but_blocks_disable_completion_and_unload() {
    use plugify::Str;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

    static CLIP_RESTORE_BLOCKED: AtomicBool = AtomicBool::new(false);
    static READINGS: Mutex<[[i64; 2]; 2]> = Mutex::new([[30, 3]; 2]);
    const HANDLES: [i32; 2] = [702, 703];
    unsafe extern "C" fn valid(handle: i32) -> bool {
        HANDLES.contains(&handle) || unsafe { deferred_test_valid(handle) }
    }
    unsafe extern "C" fn pointer(handle: i32) -> usize {
        if HANDLES.contains(&handle) {
            handle as usize
        } else {
            unsafe { deferred_test_to_pointer(handle) }
        }
    }
    unsafe extern "C" fn handle(pointer: usize) -> i32 {
        if HANDLES.contains(&(pointer as i32)) {
            pointer as i32
        } else {
            unsafe { deferred_test_to_handle(pointer) }
        }
    }
    unsafe extern "C" fn read_ammo(pointer: usize, class: &Str, field: &Str, element: i32) -> i64 {
        if let Some(index) = HANDLES.iter().position(|&handle| handle as usize == pointer) {
            return READINGS.lock().unwrap()[index][usize::from(field.as_str() == "m_pReserveAmmo")];
        }
        unsafe { deferred_test_schema(pointer, class, field, element) }
    }
    unsafe extern "C" fn write_ammo(pointer: usize, class: &Str, field: &Str, value: i64, network: bool, element: i32) {
        if let Some(index) = HANDLES.iter().position(|&handle| handle as usize == pointer) {
            let field = usize::from(field.as_str() == "m_pReserveAmmo");
            if (index, field) != (0, 0) || !CLIP_RESTORE_BLOCKED.load(Relaxed) {
                READINGS.lock().unwrap()[index][field] = value;
            }
        } else {
            unsafe { deferred_test_set_schema(pointer, class, field, value, network, element) }
        }
    }

    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    let _sdk = install_deferred_equipment_imports();
    let _ammo = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_IsValidEntHandle = valid;
            s2sdk::__s2sdk_EntHandleToEntPointer = pointer;
            s2sdk::__s2sdk_EntPointerToEntHandle = handle;
            s2sdk::__s2sdk_GetEntSchema2 = read_ammo;
            s2sdk::__s2sdk_SetEntSchema2 = write_ammo;
        }
    };
    *READINGS.lock().unwrap() = [[30, 3]; 2];
    CLIP_RESTORE_BLOCKED.store(true, Relaxed);
    let mut rt = running_chicken_runtime(r#"{"modes":[{"id":"ordinary","enabled":true,"name":"O","description":"O"}]}"#, "ordinary");
    let player = LivePlayer::resolve(2).unwrap();
    for (handle, original) in [(702, [7, 1]), (703, [11, 2])] {
        rt.equipment_lifecycle.ammo_recovery.track_test_write(player, handle, original, [30, 3]);
    }
    assert!(rt.controller.end_round(rt.round.unwrap()));
    rt.cleanup_round_effects(true);
    assert_eq!(*READINGS.lock().unwrap(), [[30, 1], [11, 2]]);
    assert!(rt.cleanup_complete_for_round_transition_without_bombs());
    rt.finish_round_transition_recovery();
    assert!(rt.effects_ready);
    assert_eq!(rt.faults.recovery, crate::fault::Recovery::Ready);
    let next = rt.controller.round_key(2);
    assert!(rt.controller.start_round(next, false, &mut rt.rng));
    assert_eq!(rt.controller.phase(), Phase::Preparing);

    rt.command(Command::Enable(false), -1).unwrap();
    assert!(rt.command(Command::Status, -1).unwrap().contains("cleanup_pending=true"));
    assert!(!rt.effects_ready);
    assert!(rt.shutdown().is_err());
    assert!(!rt.equipment_lifecycle.ammo_recovery.is_clean());

    READINGS.lock().unwrap()[0][1] = 3;
    CLIP_RESTORE_BLOCKED.store(false, Relaxed);
    rt.recover_incomplete_effects();
    assert!(rt.command(Command::Status, -1).unwrap().contains("cleanup_pending=false"));
    rt.shutdown().unwrap();
    assert_eq!(
        *READINGS.lock().unwrap(),
        [[7, 3], [11, 2]],
        "retry cannot undo the reserve field already restored"
    );
    assert!(rt.equipment_lifecycle.ammo_recovery.is_clean());
}

struct AmmoFixture {
    counts: [i64; 2],
    owner: i32,
    readable: bool,
    reject: bool,
    active_queries: usize,
    writes: Vec<(usize, i64)>,
}

impl AmmoFixture {
    const fn new() -> Self {
        Self {
            counts: [7, 1],
            owner: 2,
            readable: true,
            reject: false,
            active_queries: 0,
            writes: Vec::new(),
        }
    }
}

static AMMO_FIXTURE: std::sync::Mutex<AmmoFixture> = std::sync::Mutex::new(AmmoFixture::new());

fn install_ammo_fixture() -> (impl Drop, impl Drop) {
    use plugify::Str;

    unsafe extern "C" fn owner(handle: i32) -> i32 {
        if handle == 302 { AMMO_FIXTURE.lock().unwrap().owner + 200 } else { -1 }
    }
    unsafe extern "C" fn weapons(slot: i32) -> plugify::Arr<i32> {
        if AMMO_FIXTURE.lock().unwrap().owner == slot {
            plugify::Arr::from(vec![302])
        } else {
            plugify::Arr::from(Vec::new())
        }
    }
    unsafe extern "C" fn active(slot: i32) -> i32 {
        let mut state = AMMO_FIXTURE.lock().unwrap();
        state.active_queries += 1;
        if state.owner == slot { 302 } else { -1 }
    }
    unsafe extern "C" fn schema(entity: usize, class: &Str, field: &Str, index: i32) -> i64 {
        match (entity, field.as_str()) {
            (302, "m_iClip1") => AMMO_FIXTURE.lock().unwrap().counts[0],
            (302, "m_pReserveAmmo") => AMMO_FIXTURE.lock().unwrap().counts[1],
            (700, "m_iMaxClip1") => 30,
            (700, "m_nPrimaryReserveAmmoMax") => 3,
            (202 | 203, "m_pWeaponServices") => i64::from(AMMO_FIXTURE.lock().unwrap().readable),
            _ => unsafe { deferred_test_schema(entity, class, field, index) },
        }
    }
    unsafe extern "C" fn set_ammo(entity: usize, _: &Str, field: &Str, value: i64, _: bool, _: i32) {
        if entity == 302 {
            let mut state = AMMO_FIXTURE.lock().unwrap();
            if !state.reject {
                let index = usize::from(field.as_str() == "m_pReserveAmmo");
                state.counts[index] = value;
                state.writes.push((index, value));
            }
        }
    }
    unsafe extern "C" fn vdata(_: i32) -> usize {
        700
    }
    unsafe extern "C" fn buttons(_: i32, _: i32) -> u64 {
        0
    }

    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    let sdk = install_deferred_equipment_imports();
    let ammo = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetEntityOwner = owner;
            s2sdk::__s2sdk_GetClientWeapons = weapons;
            s2sdk::__s2sdk_GetClientActiveWeapon = active;
            s2sdk::__s2sdk_GetEntSchema2 = schema;
            s2sdk::__s2sdk_SetEntSchema2 = set_ammo;
            s2sdk::__s2sdk_GetWeaponVData = vdata;
            s2sdk::__s2sdk_GetClientButtons = buttons;
        }
    };
    *AMMO_FIXTURE.lock().unwrap() = AmmoFixture::new();
    (ammo, sdk)
}

fn preparing_ammo_runtime(rule: &str, slots: &[i32]) -> Runtime {
    use funrounds_core::Capabilities;

    let mut rt = running_chicken_runtime_with_capabilities(
        &format!(r#"{{"modes":[{{"id":"test","enabled":true,"name":"T","description":"T","loadout":{{"ammo":"{rule}"}}}}]}}"#),
        "test",
        Capabilities {
            ammo: true,
            single_shot: true,
            health: true,
            armor: true,
            helmet: true,
            gravity: true,
            speed: true,
            bomb_tracking: true,
            ..Capabilities::default()
        },
    );
    let next = rt.controller.round_key(2);
    assert!(rt.controller.start_round(next, false, &mut rt.rng));
    assert_eq!(rt.controller.phase(), Phase::Preparing);
    rt.round = Some(next);
    for &slot in slots {
        let live = LivePlayer::resolve(slot).unwrap();
        rt.controllers.insert(slot, live.controller_handle);
        rt.players.connect(slot);
        let identity = rt.players.spawn(slot, 2, live.pawn_handle as u32).unwrap();
        let mode = rt.controller.current_mode().unwrap();
        let effect = super::test_effect(
            live,
            identity,
            rt.controller.generation(),
            mode,
            super::test_attributes(mode, &mut rt.rng),
        )
        .unwrap();
        assert!(!effect.has_pending_loadout());
        rt.effects.insert(slot, effect);
    }
    rt
}

#[test]
fn rejected_first_ammo_write_does_not_claim_later_native_refill() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for drop_weapon in [true, false] {
        let _sdk = install_ammo_fixture();
        let mut rt = preparing_ammo_runtime("clip", &[2]);
        AMMO_FIXTURE.lock().unwrap().reject = true;
        rt.settle_ammo();
        assert_eq!(rt.faults.operation_warning_count(), 1);
        {
            let mut state = AMMO_FIXTURE.lock().unwrap();
            assert_eq!(state.counts[0], 7);
            state.reject = false;
            state.counts[0] = 30;
            if drop_weapon {
                state.owner = -1;
            }
        }
        if drop_weapon {
            rt.settle_ammo();
            assert_eq!(AMMO_FIXTURE.lock().unwrap().counts[0], 30);
        }
        rt.command(Command::Enable(false), -1).unwrap();
        let state = AMMO_FIXTURE.lock().unwrap();
        assert_eq!(state.counts[0], 30);
        assert!(state.writes.is_empty());
    }
}

#[test]
fn rejected_ammo_refill_releases_the_previous_write() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for drop_weapon in [true, false] {
        let _sdk = install_ammo_fixture();
        let mut rt = preparing_ammo_runtime("clip", &[2]);
        rt.settle_ammo();
        {
            let mut state = AMMO_FIXTURE.lock().unwrap();
            assert_eq!(state.counts[0], 30);
            state.counts[0] = 29;
            state.reject = true;
        }
        rt.settle_ammo();
        assert_eq!(rt.faults.operation_warning_count(), 1);
        {
            let mut state = AMMO_FIXTURE.lock().unwrap();
            assert_eq!(state.counts[0], 29);
            state.reject = false;
            state.counts[0] = 30;
            if drop_weapon {
                state.owner = -1;
            }
        }
        if drop_weapon {
            rt.settle_ammo();
            assert_eq!(AMMO_FIXTURE.lock().unwrap().counts[0], 30);
        }
        rt.command(Command::Enable(false), -1).unwrap();
        let state = AMMO_FIXTURE.lock().unwrap();
        assert_eq!(state.counts[0], 30);
        assert_eq!(state.writes, [(0, 30)]);
    }
}

#[test]
fn preparing_applies_ammo_after_loadout_and_restores_the_previous_owner_first() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for (rule, target, handoff) in [
        ("single_shot", [1, 0], &[(0, 7), (1, 1), (0, 1), (1, 0)][..]),
        ("clip", [30, 1], &[(0, 7), (0, 30)][..]),
        ("reserve", [7, 3], &[(1, 1), (1, 3)][..]),
    ] {
        let _sdk = install_ammo_fixture();
        let mut rt = preparing_ammo_runtime(rule, &[2, 3]);
        rt.settle_ammo();
        {
            let mut state = AMMO_FIXTURE.lock().unwrap();
            assert_eq!(state.counts, target, "{rule} must apply before freeze_end");
            state.writes.clear();
            state.owner = 3;
        }
        rt.settle_ammo();
        let state = AMMO_FIXTURE.lock().unwrap();
        assert_eq!(state.writes, handoff, "{rule} must restore before the new holder writes");
        assert_eq!(rt.controller.phase(), Phase::Preparing);
    }
}

#[test]
fn unreadable_weapon_services_preserve_ammo_and_skip_active_weapon_queries() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _sdk = install_ammo_fixture();
    let mut rt = preparing_ammo_runtime("clip", &[2]);
    rt.settle_ammo();
    {
        let mut state = AMMO_FIXTURE.lock().unwrap();
        assert_eq!(state.counts[0], 30);
        state.readable = false;
        state.active_queries = 0;
        state.writes.clear();
    }
    rt.settle_ammo();
    {
        let state = AMMO_FIXTURE.lock().unwrap();
        assert_eq!(state.active_queries, 0);
        assert_eq!(state.counts[0], 30);
        assert!(state.writes.is_empty());
    }
    AMMO_FIXTURE.lock().unwrap().readable = true;
    rt.settle_ammo();
    assert_eq!(AMMO_FIXTURE.lock().unwrap().active_queries, 1);
    rt.command(Command::Enable(false), -1).unwrap();
    assert_eq!(AMMO_FIXTURE.lock().unwrap().counts[0], 7, "the original snapshot survived");
}
