// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use crate::{
    commands::Command,
    effects::{Effect, equipment},
};
use funrounds_core::{Capabilities, NextMode, RoundGeneration};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::Relaxed};

fn assert_mode(runtime: &mut Runtime, id: &str, round: RoundGeneration) {
    assert_eq!(runtime.controller.current_mode().unwrap().id, id);
    assert_eq!(runtime.controller.generation(), round);
    assert!(runtime.effects_ready);
    assert_eq!(runtime.faults.recovery, crate::fault::Recovery::Ready);
    assert!(runtime.command(Command::Status, -1).unwrap().contains(&format!("current={id}")));
}

fn assert_next(runtime: &mut Runtime, id: &str) {
    runtime.command(Command::Next(NextMode::Id(id.into())), -1).unwrap();
    assert!(runtime.controller.start_round(runtime.controller.round_key(9), false, &mut runtime.rng));
    assert_eq!(runtime.controller.current_mode().unwrap().id, id);
    runtime.command(Command::Next(NextMode::Random), -1).unwrap();
    assert!(runtime.controller.start_round(runtime.controller.round_key(10), false, &mut runtime.rng));
    assert_eq!(runtime.controller.current_mode().unwrap().id, id);
}

#[test]
fn refill_rejection_across_two_players_and_a_missing_shared_listener() {
    static REFUSED: AtomicI32 = AtomicI32::new(-1);
    static REJECT_GIVE: AtomicBool = AtomicBool::new(false);
    static HAS_2: AtomicBool = AtomicBool::new(false);
    static HAS_5: AtomicBool = AtomicBool::new(false);
    static ACTIVE_2: AtomicI32 = AtomicI32::new(-1);
    static ACTIVE_5: AtomicI32 = AtomicI32::new(-1);

    fn held(slot: i32) -> &'static AtomicBool {
        if slot == 2 { &HAS_2 } else { &HAS_5 }
    }
    fn active_for(slot: i32) -> &'static AtomicI32 {
        if slot == 2 { &ACTIVE_2 } else { &ACTIVE_5 }
    }
    unsafe extern "C" fn inventory(slot: i32) -> plugify::Arr<i32> {
        plugify::Arr::from(if matches!(slot, 2 | 5) && held(slot).load(Relaxed) {
            vec![800 + slot]
        } else {
            vec![]
        })
    }
    unsafe extern "C" fn give(slot: i32, name: &plugify::Str) -> i32 {
        if name.as_str() != "weapon_flashbang" || (slot == REFUSED.load(Relaxed) && REJECT_GIVE.load(Relaxed)) {
            return -1;
        }
        held(slot).store(true, Relaxed);
        800 + slot
    }
    unsafe extern "C" fn valid(handle: i32) -> bool {
        if matches!(handle, 802 | 805) {
            held(handle - 800).load(Relaxed)
        } else {
            unsafe { takeover_valid(handle) }
        }
    }
    unsafe extern "C" fn active(slot: i32) -> i32 {
        active_for(slot).load(Relaxed)
    }
    unsafe extern "C" fn select(slot: i32, handle: i32) {
        if slot != REFUSED.load(Relaxed) {
            active_for(slot).store(handle, Relaxed);
        }
    }
    unsafe extern "C" fn classname(handle: i32) -> plugify::Str {
        if matches!(handle, 802 | 805) {
            plugify::Str::from_str("weapon_flashbang")
        } else {
            unsafe { takeover_class(handle) }
        }
    }
    unsafe extern "C" fn owner(handle: i32) -> i32 {
        if matches!(handle, 802 | 805) { (handle - 800) * 100 } else { -1 }
    }
    unsafe extern "C" fn remove(handle: i32) {
        assert!(matches!(handle, 802 | 805));
        held(handle - 800).store(false, Relaxed);
    }

    const SOURCE: &str = r#"{"modes":[{"id":"refill","enabled":true,"name":"R","description":"R",
        "loadout":{"weapons":["flashbang"],"give_weapons":"none","replenish":["flashbang"]}}]}"#;
    let _sdk = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (base, _imports) = composed_runtime(r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C"}]}"#);
    let caps = Capabilities {
        grenade_replenishment: true,
        ..base.controller.capabilities()
    };
    let _equipped = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientWeapons = inventory; s2sdk::__s2sdk_GetClientActiveWeapon = active;
            s2sdk::__s2sdk_IsValidEntHandle = valid; s2sdk::__s2sdk_GetEntityClassname = classname;
            s2sdk::__s2sdk_GetEntityOwner = owner; s2sdk::__s2sdk_GiveNamedItem = give;
            s2sdk::__s2sdk_SelectWeapon = select; s2sdk::__s2sdk_RemoveEntity = remove;
        }
    };
    for failure in [None, Some("give"), Some("select")] {
        REFUSED.store(-1, Relaxed);
        REJECT_GIVE.store(failure == Some("give"), Relaxed);
        for slot in [2, 5] {
            held(slot).store(false, Relaxed);
            active_for(slot).store(-1, Relaxed);
        }
        let mut rt = running_chicken_runtime_with_capabilities(SOURCE, "refill", caps);
        rt.prestarted_round = None;
        add_composed_second(&mut rt);
        for slot in [2, 5] {
            let player = LivePlayer::resolve(slot).unwrap();
            let task = rt.combat_task(player).unwrap();
            let mode = rt.controller.current_mode().unwrap();
            let life = funrounds_core::CombatLife::new(mode, 0.0, &mut rt.rng);
            let effect = Effect::capture(player, task.player, task.round, mode, life.attributes()).unwrap();
            rt.effects.insert(slot, effect);
            rt.combat.lives.insert(slot, (task, life));
            let (id, _) = rt.equipment_lifecycle.queue(task, player, equipment::GrenadeKind::Flash);
            rt.queue(task.player, 100, PendingAction::Grenade(id));
        }
        let round = rt.controller.generation();
        TAKEOVER_TICK.store(101, Relaxed);
        let requests = rt.apply_pending(101);
        let [first, second] = requests.as_slice() else {
            panic!("expected both refills")
        };
        let slot = |action: &EngineAction| match action {
            EngineAction::Equipment(equipment::Action::Refill(refill)) => refill.player.slot,
            _ => panic!("expected refill action"),
        };
        if failure.is_some() {
            REFUSED.store(slot(first), Relaxed);
        }
        for request in requests.iter() {
            let EngineAction::Equipment(action) = request else {
                panic!("not equipment")
            };
            let result = equipment::execute(*action, || rt.action_valid(request));
            rt.finish_equipment_action(*action, result);
        }
        let peer = slot(second);
        assert!(held(peer).load(Relaxed));
        assert_eq!(active_for(peer).load(Relaxed), 800 + peer);
        let cleanup = rt.take_equipment_cleanup();
        if failure == Some("select") {
            assert!(matches!(cleanup.as_slice(), [equipment::Action::Remove { handle, .. }] if *handle == 800 + slot(first)));
        } else {
            assert!(cleanup.is_empty());
        }
        for action in cleanup {
            let result = equipment::execute(action, || true);
            rt.finish_equipment_action(action, result);
        }
        assert_eq!(held(slot(first)).load(Relaxed), failure.is_none());
        assert!(held(peer).load(Relaxed));
        assert_eq!(rt.faults.operation_warning_count(), usize::from(failure.is_some()));
        assert_mode(&mut rt, "refill", round);
        assert!(rt.controller.capabilities().grenade_replenishment);
        assert_next(&mut rt, "refill");
    }

    // The actual shared startup probe still reports a missing event, not a player warning.
    let mut reasons = Vec::new();
    let available = equipment::refill_probe(false).record("grenade_replenishment", &mut reasons);
    assert!(!available);
    assert!(reasons[0].contains("event:grenade_thrown"));
    let mixed = SOURCE.replace(
        r#"{"modes":["#,
        r#"{"modes":[{"id":"plain","enabled":true,"name":"P","description":"P"},"#,
    );
    let mut rt = running_chicken_runtime_with_capabilities(
        &mixed,
        "plain",
        Capabilities {
            grenade_replenishment: available,
            ..caps
        },
    );
    assert!(
        rt.command(Command::Next(NextMode::Id("refill".into())), -1)
            .unwrap_err()
            .contains("grenade_replenishment")
    );
    assert!(rt.command(Command::Status, -1).unwrap().contains("grenade_replenishment: false"));
    assert_next(&mut rt, "plain");
}

fn births(rt: &mut Runtime, equipment: &[&str]) -> [EngineAction; 2] {
    rt.players.clear();
    rt.controllers.clear();
    rt.prestarted_round = None;
    [2, 3].map(|slot| {
        rt.players.connect(slot);
        let player = LivePlayer::resolve(slot).unwrap();
        rt.controllers.insert(slot, player.controller_handle);
        rt.players.spawn(slot, 2, player.pawn_handle as u32).unwrap();
        let task = rt.combat_task(player).unwrap();
        let life = funrounds_core::CombatLife::new(rt.controller.current_mode().unwrap(), 0.0, &mut rt.rng);
        rt.combat.lives.insert(slot, (task, life));
        EngineAction::Loadout(task, player, equipment.iter().map(|name| (*name).to_owned()).collect())
    })
}

#[test]
fn birth_failure_and_deferred_grant_retire_only_their_own_work() {
    const OK: i32 = 0;
    const GIVE: i32 = 3;
    const UNCONFIRMED: i32 = 4;
    const CONFIRMED: i32 = 5;
    static FAIL: AtomicI32 = AtomicI32::new(OK);
    static ARMOR_A: AtomicI32 = AtomicI32::new(0);
    static ARMOR_B: AtomicI32 = AtomicI32::new(0);
    static CREATED: AtomicBool = AtomicBool::new(false);

    unsafe extern "C" fn health(slot: i32, value: i32) {
        unsafe { deferred_test_set_health(slot, value) };
    }
    unsafe extern "C" fn get_armor(slot: i32) -> i32 {
        if slot == 2 { ARMOR_A.load(Relaxed) } else { ARMOR_B.load(Relaxed) }
    }
    unsafe extern "C" fn set_armor(slot: i32, value: i32) {
        match slot {
            2 => ARMOR_A.store(value, Relaxed),
            3 => ARMOR_B.store(value, Relaxed),
            _ => {}
        }
    }
    unsafe extern "C" fn give(slot: i32, name: &plugify::Str) -> i32 {
        if slot == 2 {
            if FAIL.load(Relaxed) == GIVE {
                return -1;
            }
            CREATED.store(true, Relaxed);
        }
        unsafe { deferred_test_give(slot, name) }
    }
    unsafe extern "C" fn valid(handle: i32) -> bool {
        if handle == 302 {
            CREATED.load(Relaxed)
        } else {
            unsafe { deferred_test_valid(handle) }
        }
    }
    unsafe extern "C" fn remove(handle: i32) {
        assert_eq!(handle, 302);
        CREATED.store(false, Relaxed);
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _sdk = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    let active = crate::ACTIVE.swap(true, Relaxed);
    let panic = crate::PANIC_PENDING.swap(false, Relaxed);
    for scenario in [OK, GIVE, UNCONFIRMED, CONFIRMED] {
        let _imports = install_deferred_equipment_imports();
        let _fault = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_SetClientHealth = health; s2sdk::__s2sdk_GetClientArmor = get_armor;
                s2sdk::__s2sdk_SetClientArmor = set_armor; s2sdk::__s2sdk_GiveNamedItem = give;
                s2sdk::__s2sdk_IsValidEntHandle = valid; s2sdk::__s2sdk_RemoveEntity = remove;
            }
        };
        FAIL.store(scenario, Relaxed);
        CREATED.store(false, Relaxed);
        ARMOR_A.store(75, Relaxed);
        ARMOR_B.store(80, Relaxed);
        DEFERRED_TEST_HEALTH_A.store(85, Relaxed);
        DEFERRED_TEST_HEALTH_B.store(60, Relaxed);
        let caps = deferred_warmup_runtime().controller.capabilities();
        let source = if scenario < GIVE {
            r#"{"modes":[{"id":"birth","enabled":true,"name":"B","description":"B",
                "loadout":{"give_weapons":"none","give_knife":"none"},"stats":{"health":100,"armor":100}}]}"#
        } else {
            r#"{"modes":[{"id":"birth","enabled":true,"name":"B","description":"B",
                "loadout":{"weapons":["mp5sd"],"give_weapons":"all","give_knife":"none"},"stats":{"health":100,"armor":100}}]}"#
        };
        let mut rt = running_chicken_runtime_with_capabilities(source, "birth", caps);
        let round = rt.controller.generation();
        let [a, b] = births(&mut rt, if scenario < GIVE { &[] } else { &["mp5sd"] });
        let EngineAction::Loadout(task, player, loadout) = &a else {
            unreachable!()
        };
        let retry_a = EngineAction::Loadout(*task, *player, loadout.clone());
        *crate::RUNTIME.lock().unwrap() = Some(rt);
        crate::process_loadout_action(a);
        crate::process_loadout_action(b);
        assert_eq!(DEFERRED_TEST_HEALTH_B.load(Relaxed), 100, "birth case {scenario}");
        assert_eq!(ARMOR_B.load(Relaxed), 100);
        assert_eq!(DEFERRED_TEST_INVENTORY_B.load(Relaxed), scenario >= GIVE);
        if scenario >= UNCONFIRMED {
            let action = {
                let mut guard = crate::RUNTIME.lock().unwrap();
                let rt = guard.as_mut().unwrap();
                assert!(rt.effects[&2].has_pending_loadout());
                assert!(rt.pending_loadout_settlement_actions(101).is_empty());
                let mut actions = rt.pending_loadout_settlement_actions(102);
                assert_eq!(actions.len(), 1);
                actions.pop().unwrap()
            };
            DEFERRED_TEST_TICK.store(102, Relaxed);
            DEFERRED_TEST_INVENTORY_A.store(scenario == CONFIRMED, Relaxed);
            crate::process_loadout_settlement_action(action);
        }
        let successful = matches!(scenario, OK | CONFIRMED);
        let mut rt = crate::RUNTIME.lock().unwrap().take().unwrap();
        assert_eq!(rt.effects.contains_key(&2), successful, "birth case {scenario}");
        assert!(rt.effects.contains_key(&3));
        assert_eq!(rt.faults.operation_warning_count(), usize::from(!successful));
        if !successful {
            assert!(!rt.warmup_loadout_needed(LivePlayer::resolve(2).unwrap()));
            assert!(rt.take_equipment_effect(&retry_a).unwrap().is_none());
            assert!(rt.engine_actions.is_empty(), "a rejected birth is not queued again");
        }
        rt.retry_retired_effects();
        assert_eq!(DEFERRED_TEST_HEALTH_A.load(Relaxed), if successful { 100 } else { 85 });
        let cleanup = rt.take_equipment_cleanup();
        assert_eq!(cleanup.len(), usize::from(scenario == UNCONFIRMED));
        *crate::RUNTIME.lock().unwrap() = Some(rt);
        for action in cleanup {
            crate::process_equipment_action(action);
        }
        // An emptied prior inventory receipt is settled without re-running the grant.
        let actions = crate::RUNTIME.lock().unwrap().as_ref().unwrap().take_rollbacks();
        for action in actions {
            crate::process_rollback_action(action);
        }
        let mut rt = crate::RUNTIME.lock().unwrap().take().unwrap();
        rt.retry_retired_effects();
        assert!(rt.retired_effects.is_empty(), "birth case {scenario}");
        assert_eq!(CREATED.load(Relaxed), scenario == CONFIRMED);
        assert_eq!(DEFERRED_TEST_HEALTH_B.load(Relaxed), 100);
        assert_mode(&mut rt, "birth", round);
        assert_next(&mut rt, "birth");
    }
    crate::ACTIVE.store(active, Relaxed);
    crate::PANIC_PENDING.store(panic, Relaxed);
}

#[test]
fn kill_upgrade_selection_failure_keeps_peer_upgrade_and_restores_only_its_own_weapon() {
    static REJECT_FIRST: AtomicBool = AtomicBool::new(false);
    static INVENTORY_A: AtomicI32 = AtomicI32::new(0);
    static INVENTORY_B: AtomicI32 = AtomicI32::new(0);
    static ACTIVE_A: AtomicI32 = AtomicI32::new(0);
    static ACTIVE_B: AtomicI32 = AtomicI32::new(0);
    static CREATED_A: AtomicBool = AtomicBool::new(false);
    static RESTORES: AtomicI32 = AtomicI32::new(0);
    fn inventory_for(slot: i32) -> &'static AtomicI32 {
        if slot == 2 { &INVENTORY_A } else { &INVENTORY_B }
    }
    fn active_for(slot: i32) -> &'static AtomicI32 {
        if slot == 2 { &ACTIVE_A } else { &ACTIVE_B }
    }
    unsafe extern "C" fn inventory(slot: i32) -> plugify::Arr<i32> {
        let handle = inventory_for(slot).load(Relaxed);
        plugify::Arr::from(if handle > 0 { vec![handle] } else { vec![] })
    }
    unsafe extern "C" fn active(slot: i32) -> i32 {
        active_for(slot).load(Relaxed)
    }
    unsafe extern "C" fn select(slot: i32, handle: i32) {
        if !(slot == 2 && handle == 602 && REJECT_FIRST.load(Relaxed)) {
            active_for(slot).store(handle, Relaxed);
        }
    }
    unsafe extern "C" fn give(slot: i32, name: &plugify::Str) -> i32 {
        let handle = match name.as_str() {
            "weapon_ak47" => {
                if slot == 2 {
                    CREATED_A.store(true, Relaxed);
                }
                600 + slot
            }
            "weapon_glock" => {
                assert_eq!(slot, 2);
                RESTORES.fetch_add(1, Relaxed);
                700 + slot
            }
            _ => -1,
        };
        inventory_for(slot).store(handle, Relaxed);
        handle
    }
    unsafe extern "C" fn remove_weapon(slot: i32, handle: i32) {
        assert_eq!(inventory_for(slot).swap(-1, Relaxed), handle);
        active_for(slot).store(-1, Relaxed);
    }
    unsafe extern "C" fn remove(handle: i32) {
        assert_eq!(handle, 602);
        CREATED_A.store(false, Relaxed);
        INVENTORY_A.store(-1, Relaxed);
    }
    unsafe extern "C" fn valid(handle: i32) -> bool {
        match handle {
            602 => CREATED_A.load(Relaxed),
            402 | 403 | 603 | 702 => true,
            _ => unsafe { deferred_test_valid(handle) },
        }
    }
    unsafe extern "C" fn classname(handle: i32) -> plugify::Str {
        match handle {
            402 | 403 | 702 => plugify::Str::from_str("weapon_glock"),
            602 | 603 => plugify::Str::from_str("weapon_ak47"),
            _ => unsafe { deferred_test_class(handle) },
        }
    }
    unsafe extern "C" fn owner(handle: i32) -> i32 {
        match handle {
            402 | 602 | 702 if INVENTORY_A.load(Relaxed) == handle => 202,
            403 | 603 if INVENTORY_B.load(Relaxed) == handle => 203,
            _ => -1,
        }
    }
    unsafe extern "C" fn item_definition(_: i32) -> u16 {
        0
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _sdk = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    let active_callback = crate::ACTIVE.swap(true, Relaxed);
    let panic = crate::PANIC_PENDING.swap(false, Relaxed);
    let _base = install_deferred_equipment_imports();
    let _imports = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientWeapons = inventory; s2sdk::__s2sdk_GetClientActiveWeapon = active;
            s2sdk::__s2sdk_IsValidEntHandle = valid; s2sdk::__s2sdk_GetEntityClassname = classname;
            s2sdk::__s2sdk_GetEntityOwner = owner; s2sdk::__s2sdk_GiveNamedItem = give;
            s2sdk::__s2sdk_SelectWeapon = select; s2sdk::__s2sdk_RemoveEntity = remove;
            s2sdk::__s2sdk_RemoveWeapon = remove_weapon;
            effects::__s2sdk_GetWeaponItemDefinition = item_definition;
        }
    };
    for refuse in [false, true] {
        REJECT_FIRST.store(refuse, Relaxed);
        CREATED_A.store(false, Relaxed);
        RESTORES.store(0, Relaxed);
        for slot in [2, 3] {
            inventory_for(slot).store(400 + slot, Relaxed);
            active_for(slot).store(400 + slot, Relaxed);
        }
        let caps = Capabilities {
            kill_loadout: true,
            ..deferred_warmup_runtime().controller.capabilities()
        };
        let mut rt = running_chicken_runtime_with_capabilities(
            r#"{"modes":[{"id":"upgrade","enabled":true,"name":"U","description":"U",
               "loadout":{"weapons":["glock","ak47"],"kill_loadout":{}}}]}"#,
            "upgrade",
            caps,
        );
        let round = rt.controller.generation();
        for action in births(&mut rt, &[]) {
            let EngineAction::Loadout(task, player, _) = action else {
                unreachable!()
            };
            let mode = rt.controller.current_mode().unwrap();
            let attributes = rt.combat.lives[&player.slot].1.attributes();
            rt.effects
                .insert(player.slot, Effect::capture(player, task.player, task.round, mode, attributes).unwrap());
        }
        rt.kill_loadout(2, 3, "glock", None);
        rt.kill_loadout(3, 2, "glock", None);
        let actions = std::mem::take(&mut rt.engine_actions);
        assert_eq!(actions.len(), 2);
        *crate::RUNTIME.lock().unwrap() = Some(rt);
        for action in actions {
            crate::process_loadout_action(action);
        }
        assert_eq!(INVENTORY_B.load(Relaxed), 603);
        assert_eq!(ACTIVE_B.load(Relaxed), 603);
        let cleanup = crate::RUNTIME.lock().unwrap().as_mut().unwrap().take_equipment_cleanup();
        if refuse {
            assert!(matches!(cleanup.as_slice(), [equipment::Action::Remove { handle: 602, .. }]));
        } else {
            assert!(cleanup.is_empty());
        }
        for action in cleanup {
            crate::process_equipment_action(action);
        }
        let rollback = crate::RUNTIME.lock().unwrap().as_ref().unwrap().take_rollbacks();
        assert_eq!(rollback.len(), usize::from(refuse));
        for action in rollback {
            crate::process_rollback_action(action);
        }
        let mut rt = crate::RUNTIME.lock().unwrap().take().unwrap();
        assert_eq!(INVENTORY_A.load(Relaxed), if refuse { 702 } else { 602 });
        assert_eq!(RESTORES.load(Relaxed), i32::from(refuse));
        assert_eq!(ACTIVE_B.load(Relaxed), 603);
        assert!(rt.effects[&2].equipment_restored());
        assert!(rt.controller.capabilities().kill_loadout);
        assert_eq!(rt.faults.operation_warning_count(), usize::from(refuse));
        assert_mode(&mut rt, "upgrade", round);
        assert_next(&mut rt, "upgrade");
    }
    crate::ACTIVE.store(active_callback, Relaxed);
    crate::PANIC_PENDING.store(panic, Relaxed);
}

#[test]
fn committed_births_survive_one_players_camera_creation_failure() {
    use crate::{
        runtime::leases::{InputKey, Resource},
        s2sdk,
    };
    use std::sync::Mutex;

    #[derive(Default)]
    struct Camera {
        scalar: HashMap<String, i64>,
        vector: HashMap<String, plugify::Vec3>,
        strength: f64,
        removed: bool,
    }
    static POOL: Mutex<Vec<Camera>> = Mutex::new(Vec::new());
    static REGISTERED: Mutex<Vec<(i32, i32)>> = Mutex::new(Vec::new());
    static VIEW_A: AtomicI32 = AtomicI32::new(-1);
    static VIEW_B: AtomicI32 = AtomicI32::new(-1);
    static CREATE_ATTEMPTS: AtomicI32 = AtomicI32::new(0);
    static REFUSE_CREATE: AtomicBool = AtomicBool::new(false);
    static REFUSE_CONFIGURE: AtomicBool = AtomicBool::new(false);
    static DEFER_A: AtomicBool = AtomicBool::new(false);

    fn camera<T>(entity: usize, f: impl FnOnce(&mut Camera) -> T) -> T {
        f(&mut POOL.lock().unwrap()[entity - 900])
    }
    unsafe extern "C" fn valid(handle: i32) -> bool {
        (handle >= 900 && POOL.lock().unwrap().get((handle - 900) as usize).is_some_and(|camera| !camera.removed))
            || unsafe { deferred_test_valid(handle) }
    }
    unsafe extern "C" fn pointer(handle: i32) -> usize {
        if unsafe { valid(handle) } { handle as usize } else { 0 }
    }
    unsafe extern "C" fn give(slot: i32, name: &plugify::Str) -> i32 {
        let handle = unsafe { deferred_test_give(slot, name) };
        if slot == 2 && !DEFER_A.load(Relaxed) {
            DEFERRED_TEST_INVENTORY_A.store(true, Relaxed);
        }
        handle
    }
    unsafe extern "C" fn create(name: &plugify::Str) -> i32 {
        assert_eq!(name.as_str(), "custom_player_camera");
        CREATE_ATTEMPTS.fetch_add(1, Relaxed);
        if REFUSE_CREATE.load(Relaxed) {
            return -1;
        }
        let mut pool = POOL.lock().unwrap();
        let handle = 900 + pool.len() as i32;
        pool.push(Camera::default());
        handle
    }
    unsafe extern "C" fn spawn(_: i32) {}
    unsafe extern "C" fn remove(handle: i32) {
        camera(handle as usize, |item| item.removed = true);
    }
    unsafe extern "C" fn active_weapon(_: i32) -> i32 {
        302
    }
    unsafe extern "C" fn knife_class(_: i32) -> plugify::Str {
        plugify::Str::from_str("weapon_knife")
    }
    unsafe extern "C" fn walk(_: i32) -> s2sdk::MoveType {
        s2sdk::MoveType::Walk
    }
    unsafe extern "C" fn register(pawn: i32, handle: i32) -> bool {
        REGISTERED.lock().unwrap().push((pawn, handle));
        true
    }
    unsafe extern "C" fn read(entity: usize, class: &plugify::Str, field: &plugify::Str, index: i32) -> i64 {
        if entity >= 900 {
            camera(entity, |c| c.scalar.get(field.as_str()).copied().unwrap_or(0))
        } else if field.as_str() == "m_pCameraServices" {
            (entity + 500) as i64
        } else {
            unsafe { deferred_test_schema(entity, class, field, index) }
        }
    }
    unsafe extern "C" fn write(entity: usize, _: &plugify::Str, field: &plugify::Str, value: i64, _: bool, _: i32) {
        if entity >= 900 {
            camera(entity, |c| c.scalar.insert(field.to_string(), value));
        }
    }
    unsafe extern "C" fn get_entity(entity: usize, class: &plugify::Str, field: &plugify::Str, index: i32) -> i32 {
        match entity {
            702 => VIEW_A.load(Relaxed),
            703 => VIEW_B.load(Relaxed),
            n if n >= 900 => (unsafe { read(n, class, field, index) }) as i32,
            _ => unsafe { deferred_test_schema_entity(entity, class, field, index) },
        }
    }
    unsafe extern "C" fn set_entity(entity: usize, class: &plugify::Str, field: &plugify::Str, value: i32, net: bool, index: i32) {
        match entity {
            702 => VIEW_A.store(value, Relaxed),
            703 => VIEW_B.store(value, Relaxed),
            900.. if field.as_str() == "m_hFollowEntity" && REFUSE_CONFIGURE.load(Relaxed) => {}
            _ => unsafe { write(entity, class, field, i64::from(value), net, index) },
        }
    }
    unsafe extern "C" fn get_vector(entity: usize, _: &plugify::Str, field: &plugify::Str, _: i32) -> plugify::Vec3 {
        camera(entity, |c| c.vector[field.as_str()])
    }
    unsafe extern "C" fn set_vector(entity: usize, _: &plugify::Str, field: &plugify::Str, value: &plugify::Vec3, _: bool, _: i32) {
        camera(entity, |c| c.vector.insert(field.to_string(), *value));
    }
    unsafe extern "C" fn get_strength(entity: usize, _: &plugify::Str, _: &plugify::Str, _: i32) -> f64 {
        camera(entity, |c| c.strength)
    }
    unsafe extern "C" fn set_strength(entity: usize, _: &plugify::Str, _: &plugify::Str, value: f64, _: bool, _: i32) {
        camera(entity, |c| c.strength = value);
    }

    let _callback = crate::CALLBACK_TEST.lock().unwrap();
    let _sdk = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    let active = crate::ACTIVE.swap(true, Relaxed);
    let panic = crate::PANIC_PENDING.swap(false, Relaxed);
    let source = r#"{"modes":[{"id":"camera","enabled":true,"name":"C","description":"C",
        "loadout":{"weapons":["mp5sd"],"give_weapons":"all","give_knife":"none"},
        "stats":{"health":100,"armor":100},"visual":{"third_person":{"distance":64}}}]}"#;
    for (refuse, deferred) in [(false, false), (true, false), (true, true)] {
        let _base = install_deferred_equipment_imports();
        let _camera = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_GiveNamedItem = give;
                s2sdk::__s2sdk_IsValidEntHandle = valid; s2sdk::__s2sdk_EntHandleToEntPointer = pointer;
                s2sdk::__s2sdk_CreateEntityByName = create; s2sdk::__s2sdk_DispatchSpawn = spawn; s2sdk::__s2sdk_RemoveEntity = remove;
                s2sdk::__s2sdk_GetEntSchema2 = read; s2sdk::__s2sdk_SetEntSchema2 = write;
                s2sdk::__s2sdk_GetEntSchemaEnt2 = get_entity; s2sdk::__s2sdk_SetEntSchemaEnt2 = set_entity;
                s2sdk::__s2sdk_GetEntSchemaVector3D2 = get_vector; s2sdk::__s2sdk_SetEntSchemaVector3D2 = set_vector;
                s2sdk::__s2sdk_GetEntSchemaFloat2 = get_strength; s2sdk::__s2sdk_SetEntSchemaFloat2 = set_strength;
                imomoe_native_base::__imomoe_native_base_RegisterThirdPersonEyeTarget = register;
            }
        };
        POOL.lock().unwrap().clear();
        REGISTERED.lock().unwrap().clear();
        VIEW_A.store(-1, Relaxed);
        VIEW_B.store(-1, Relaxed);
        DEFER_A.store(deferred, Relaxed);
        DEFERRED_TEST_HEALTH_A.store(85, Relaxed);
        DEFERRED_TEST_HEALTH_B.store(60, Relaxed);
        let caps = Capabilities {
            third_person: true,
            ..deferred_warmup_runtime().controller.capabilities()
        };
        let mut rt = running_chicken_runtime_with_capabilities(source, "camera", caps);
        let generation = rt.controller.generation();
        let [a, b] = births(&mut rt, &["mp5sd"]);
        *crate::RUNTIME.lock().unwrap() = Some(rt);

        REFUSE_CREATE.store(refuse, Relaxed);
        crate::process_loadout_action(a);
        REFUSE_CREATE.store(false, Relaxed);
        crate::process_loadout_action(b);
        if deferred {
            let settlement = {
                let guard = crate::RUNTIME.lock().unwrap();
                let rt = guard.as_ref().unwrap();
                assert!(rt.effects[&2].has_pending_loadout());
                assert_eq!(DEFERRED_TEST_HEALTH_A.load(Relaxed), 85);
                assert_eq!(VIEW_A.load(Relaxed), -1);
                rt.pending_loadout_settlement_actions(102).pop().unwrap()
            };
            DEFERRED_TEST_TICK.store(102, Relaxed);
            DEFERRED_TEST_INVENTORY_A.store(true, Relaxed);
            REFUSE_CREATE.store(refuse, Relaxed);
            crate::process_loadout_settlement_action(settlement);
        }

        let mut rt = crate::RUNTIME.lock().unwrap().take().unwrap();
        for slot in [2, 3] {
            assert!(rt.effects[&slot].equipment_restored(), "the birth has committed");
            assert_eq!(s2sdk::GetClientHealth(slot), 100);
            assert_eq!(s2sdk::GetClientWeapons(slot).iter().copied().collect::<Vec<_>>(), [300 + slot]);
        }
        let camera_b = VIEW_B.load(Relaxed);
        let camera_a = VIEW_A.load(Relaxed);
        assert!(camera_b >= 900);
        let registered = REGISTERED.lock().unwrap();
        assert!(registered.contains(&(203, camera_b)));
        if refuse {
            assert_eq!(camera_a, -1);
            assert_eq!(registered.as_slice(), [(203, camera_b)]);
        } else {
            assert!(camera_a >= 900 && camera_a != camera_b);
            assert!(registered.contains(&(202, camera_a)));
        }
        assert!(rt.retired_effects.is_empty());
        assert!(rt.take_equipment_cleanup().is_empty());
        drop(registered);
        if refuse {
            let attempts = CREATE_ATTEMPTS.load(Relaxed);
            for _ in 0..3 {
                rt.refresh_view();
                assert!(!rt.engine_actions.iter().any(|a| matches!(a, EngineAction::Presentation(..))));
            }
            assert_eq!(CREATE_ATTEMPTS.load(Relaxed), attempts);
        }
        assert_eq!(rt.faults.operation_warning_count(), usize::from(refuse));
        assert!(rt.controller.capabilities().third_person);
        assert_mode(&mut rt, "camera", generation);
        assert_next(&mut rt, "camera");
        if !refuse || deferred {
            continue;
        }

        let source = r#"{"modes":[{"id":"chicken","enabled":true,"name":"C","description":"C",
            "loadout":{"give_weapons":"none","give_knife":"none"},"stats":{"health":100,"armor":100},
            "abilities":{"chicken_pose":true}}]}"#;
        let mut rt = running_chicken_runtime_with_capabilities(source, "chicken", Capabilities { chicken_pose: true, ..caps });
        let generation = rt.controller.generation();
        let [a, _] = births(&mut rt, &[]);
        let attempts = CREATE_ATTEMPTS.load(Relaxed);
        REFUSE_CREATE.store(true, Relaxed);
        *crate::RUNTIME.lock().unwrap() = Some(rt);
        crate::process_loadout_action(a);
        let mut rt = crate::RUNTIME.lock().unwrap().take().unwrap();
        assert_eq!(CREATE_ATTEMPTS.load(Relaxed), attempts + 1);
        assert!(rt.effects[&2].equipment_restored());
        assert!(rt.effects[&2].recipe_resource_free(Resource::Camera));
        assert!(rt.effects[&2].recipe_resource_free(Resource::RenderTransmit));
        assert_eq!(rt.faults.operation_warning_count(), 1);
        rt.refresh_view();
        assert!(rt.engine_actions.is_empty(), "chicken birth must not requeue refused camera creation");
        assert_mode(&mut rt, "chicken", generation);
        assert_next(&mut rt, "chicken");

        let _mine = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_GetClientActiveWeapon = active_weapon;
                s2sdk::__s2sdk_GetEntityClassname = knife_class;
                s2sdk::__s2sdk_GetEntityMoveType = walk;
            }
        };
        let source = r#"{"modes":[{"id":"mine","enabled":true,"name":"M","description":"M",
            "loadout":{"give_weapons":"none","give_knife":"none"},
            "abilities":{"potato_mine":{"team":"terrorists","arm_seconds":2,"trigger_teammates":false,"radius":180,"damage":180}}}]}"#;
        let mut rt = running_chicken_runtime_with_capabilities(source, "mine", Capabilities { potato_mine: true, ..caps });
        let generation = rt.controller.generation();
        let [EngineAction::Loadout(task, player, _), _] = births(&mut rt, &[]) else {
            unreachable!()
        };
        let mode = rt.controller.current_mode().unwrap();
        let attributes = rt.combat.lives[&2].1.attributes();
        let effect = Effect::capture(player, task.player, generation, mode, attributes).unwrap();
        rt.effects.insert(2, effect);

        // A new input may try again, but both failure variants give back only the leases they did not use.
        for partial in [false, true] {
            assert!(rt.effects.get_mut(&2).unwrap().request_mine());
            REFUSE_CREATE.store(!partial, Relaxed);
            REFUSE_CONFIGURE.store(partial, Relaxed);
            let attempts = CREATE_ATTEMPTS.load(Relaxed);
            *crate::RUNTIME.lock().unwrap() = Some(rt);
            crate::process_loadout_action(EngineAction::Presentation(task, player));
            rt = crate::RUNTIME.lock().unwrap().take().unwrap();
            let effect = &rt.effects[&2];
            assert!(effect.potato_mine.is_none());
            assert_eq!(VIEW_A.load(Relaxed), -1);
            assert_eq!(CREATE_ATTEMPTS.load(Relaxed), attempts + 1);
            assert_eq!(effect.recipe_resource_free(Resource::Camera), !partial);
            for resource in [
                Resource::InputKey(InputKey::Inspect),
                Resource::RenderTransmit,
                Resource::FireGate,
                Resource::Movement,
            ] {
                assert!(effect.recipe_resource_free(resource), "{resource:?} was never used");
            }
            assert!(!rt.target_attack_callback_attempted);
            assert_eq!(rt.faults.operation_warning_count(), 1 + usize::from(partial));
            assert_mode(&mut rt, "mine", generation);

            rt.refresh_view();
            let retry = rt.engine_actions.pop();
            assert_eq!(retry.is_some(), partial, "only acquired camera debt needs a follow-up action");
            if let Some(retry) = retry {
                assert!(matches!(retry, EngineAction::Presentation(..)));
                *crate::RUNTIME.lock().unwrap() = Some(rt);
                crate::process_loadout_action(retry);
                rt = crate::RUNTIME.lock().unwrap().take().unwrap();
                assert!(rt.effects[&2].recipe_resource_free(Resource::Camera));
                assert!(POOL.lock().unwrap().last().unwrap().removed);
                assert_eq!(CREATE_ATTEMPTS.load(Relaxed), attempts + 1, "cleanup must not start another camera");
            }
        }
        assert_next(&mut rt, "mine");
        REFUSE_CONFIGURE.store(false, Relaxed);
    }
    crate::ACTIVE.store(active, Relaxed);
    crate::PANIC_PENDING.store(panic, Relaxed);
}
