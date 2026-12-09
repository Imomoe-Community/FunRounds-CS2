// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use crate::s2sdk;
use plugify::Str;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, AtomicU32, Ordering::Relaxed};

fn assert_active(runtime: &Runtime, round: funrounds_core::RoundGeneration) {
    assert_eq!(runtime.controller.current_mode().unwrap().id, "composed");
    assert_eq!(runtime.controller.phase(), funrounds_core::Phase::Running);
    assert_eq!(runtime.controller.generation(), round);
    assert_eq!(runtime.faults.recovery, crate::fault::Recovery::Ready);
    assert_eq!(runtime.controller.capabilities(), runtime.faults.capabilities());
}

static PEER_HEALTH: AtomicI32 = AtomicI32::new(90);
static PLAYER_TEST_ARMOR: [AtomicI32; 2] = [const { AtomicI32::new(100) }; 2];

fn player_index(slot: i32) -> usize {
    usize::from(slot == 5)
}

unsafe extern "C" fn player_test_armor(slot: i32) -> i32 {
    PLAYER_TEST_ARMOR[player_index(slot)].load(Relaxed)
}
unsafe extern "C" fn player_test_set_armor(slot: i32, target: i32) {
    PLAYER_TEST_ARMOR[player_index(slot)].store(target, Relaxed);
}
unsafe extern "C" fn two_players_health(slot: i32) -> i32 {
    if slot == 5 {
        PEER_HEALTH.load(Relaxed)
    } else {
        TAKEOVER_HEALTH.load(Relaxed)
    }
}

#[test]
fn boss_evolution_kill_growth_is_player_scoped_and_respects_energy_shield_armor() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for shield in [false, true] {
        let source = format!(
            r#"{{"boss_abilities":{{"speed":{{"speed":1.0}}}},"modes":[{{"id":"composed","enabled":true,"name":"C","description":"C","combat":{{"energy_shield":{shield}}},"abilities":{{"boss_evolution":{{"threshold_hp":1000}}}}}}]}}"#
        );
        let (mut runtime, _imports) = composed_runtime(&source);
        add_composed_second(&mut runtime);
        let _vitals = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_GetClientHealth = two_players_health;
                s2sdk::__s2sdk_SetClientHealth = accept_both_health;
                s2sdk::__s2sdk_GetClientArmor = player_test_armor;
                s2sdk::__s2sdk_SetClientArmor = player_test_set_armor;
            }
        };
        TAKEOVER_HEALTH.store(149, Relaxed);
        PEER_HEALTH.store(150, Relaxed);
        PLAYER_TEST_ARMOR[0].store(99, Relaxed);
        PLAYER_TEST_ARMOR[1].store(150, Relaxed);
        runtime.start_boss_evolution();
        let generation = runtime.controller.generation();

        runtime.boss_evolution_kill(5, 2);
        assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 300);
        assert_eq!(PLAYER_TEST_ARMOR[0].load(Relaxed), if shield { 99 } else { 200 });
        assert_eq!(PEER_HEALTH.load(Relaxed), 150, "the uninvolved peer is unchanged");
        assert_eq!(PLAYER_TEST_ARMOR[1].load(Relaxed), 150, "the uninvolved peer's armor is unchanged");

        runtime.boss_evolution_kill(2, 5);
        assert_eq!(PEER_HEALTH.load(Relaxed), 500);
        assert_eq!(PLAYER_TEST_ARMOR[1].load(Relaxed), if shield { 150 } else { 300 });
        assert_active(&runtime, generation);
    }
}

#[test]
fn boss_battle_strengthening_writes_computed_health_and_only_native_armor() {
    use funrounds_core::BossBattleRound;

    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for shield in [false, true] {
        let source = format!(
            r#"{{"boss_abilities":{{"speed":{{"speed":1.0}}}},"modes":[{{"id":"composed","enabled":true,"name":"C","description":"C","combat":{{"energy_shield":{shield}}},"abilities":{{"boss_battle":{{"count":1,"post_boss_outcome":"ct_win"}}}}}}]}}"#
        );
        let (mut runtime, _imports) = composed_runtime(&source);
        add_composed_second(&mut runtime);
        let _team = unsafe {
            mock_imports! { s2sdk::__s2sdk_GetClientTeam = takeover_team; }
        };
        let _vitals = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_GetClientHealth = two_players_health;
                s2sdk::__s2sdk_SetClientHealth = accept_both_health;
                s2sdk::__s2sdk_GetClientArmor = player_test_armor;
                s2sdk::__s2sdk_SetClientArmor = player_test_set_armor;
            }
        };
        TAKEOVER_HEALTH.store(100, Relaxed);
        PEER_HEALTH.store(100, Relaxed);
        PLAYER_TEST_ARMOR[0].store(100, Relaxed);
        PLAYER_TEST_ARMOR[1].store(100, Relaxed);
        let mode = runtime.controller.current_mode().unwrap();
        let roles = BossBattleRound::select_roles(
            mode.world.boss_battle.as_ref().unwrap().count,
            mode.world.boss_battle.as_ref().unwrap().post_boss_outcome,
            &[200, 500],
            &mut runtime.rng,
        )
        .unwrap();
        let boss = if roles.is_boss(200) { 2 } else { 5 };
        runtime.seed_boss_fight_fixture(roles);
        let generation = runtime.controller.generation();

        runtime.update_boss_battle(1.0).unwrap();
        let boss_index = player_index(boss);
        let peer_index = 1 - boss_index;
        assert_eq!(
            if boss_index == 0 {
                TAKEOVER_HEALTH.load(Relaxed)
            } else {
                PEER_HEALTH.load(Relaxed)
            },
            1000
        );
        assert_eq!(PLAYER_TEST_ARMOR[boss_index].load(Relaxed), if shield { 100 } else { 400 });
        assert_eq!(
            if peer_index == 0 {
                TAKEOVER_HEALTH.load(Relaxed)
            } else {
                PEER_HEALTH.load(Relaxed)
            },
            100,
            "the non-Boss peer receives no buff"
        );
        assert_eq!(PLAYER_TEST_ARMOR[peer_index].load(Relaxed), 100, "the non-Boss peer's armor is unchanged");
        assert_active(&runtime, generation);
    }
}
unsafe extern "C" fn accept_both_health(slot: i32, target: i32) {
    if slot == 2 {
        TAKEOVER_HEALTH.store(target, Relaxed)
    } else {
        PEER_HEALTH.store(target, Relaxed)
    }
}

#[test]
fn aura_and_regeneration_heal_both_players_once_per_interval() {
    unsafe extern "C" fn schema(entity: usize, class: &Str, field: &Str, array: i32) -> i64 {
        match (entity, field.as_str()) {
            (501, "m_iHealth") => 100,
            (501, "m_lifeState") => 0,
            _ => unsafe { takeover_get_schema(entity, class, field, array) },
        }
    }
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for (ability, run) in [
        (r#""chicken_aura":{"heal":5}"#, true),
        (r#""regeneration":{"delay_seconds":1,"interval_seconds":1,"heal":5}"#, false),
    ] {
        let source = format!(r#"{{"modes":[{{"id":"composed","enabled":true,"name":"C","description":"C","abilities":{{{ability}}}}}]}}"#);
        let (mut runtime, _imports) = composed_runtime(&source);
        add_composed_second(&mut runtime);
        let round = runtime.controller.generation();
        let original = runtime.faults.capabilities();
        let _health = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_GetClientHealth = two_players_health;
                s2sdk::__s2sdk_SetClientHealth = accept_both_health;
                s2sdk::__s2sdk_GetEntSchema2 = schema;
            }
        };
        PEER_HEALTH.store(90, Relaxed);
        if run {
            TAKEOVER_CHICKEN_TARGET.store(501, Relaxed);
            runtime.ordinary_chickens.entities.discover(501, round);
            runtime.update_composed(0.0, 1);
            runtime.update_composed(0.1, 2);
            TAKEOVER_CHICKEN_TARGET.store(-1, Relaxed);
        } else {
            runtime.update_composed(0.0, 1);
            runtime.settle_regeneration(1.0);
            runtime.settle_regeneration(1.1);
        }
        assert_eq!((s2sdk::GetClientHealth(2), s2sdk::GetClientHealth(5)), (95, 95));
        if !run {
            TAKEOVER_HEALTH.store(90, Relaxed);
            PEER_HEALTH.store(90, Relaxed);
            TAKEOVER_PAWN_CONTROLLER.store(107, Relaxed);
            assert_eq!(LivePlayer::resolve(2).unwrap().pawn_handle, 200);
            runtime.settle_regeneration(2.0);
            assert_eq!((s2sdk::GetClientHealth(2), s2sdk::GetClientHealth(5)), (90, 95));
            TAKEOVER_PAWN_CONTROLLER.store(102, Relaxed);
            runtime.settle_regeneration(2.1);
            assert_eq!((s2sdk::GetClientHealth(2), s2sdk::GetClientHealth(5)), (95, 95));
        }
        assert_eq!(runtime.faults.capabilities(), original);
        assert_active(&runtime, round);
    }
}

#[test]
fn hit_rewards_settle_once_for_each_attacker_and_reset_on_round_change() {
    use crate::damage::with_test_damage_frame_token;
    static FIRST_MAX: AtomicI64 = AtomicI64::new(100);
    static PEER_MAX: AtomicI64 = AtomicI64::new(100);
    unsafe extern "C" fn schema(entity: usize, class: &Str, field: &Str, array: i32) -> i64 {
        match (entity, field.as_str()) {
            (200, "m_iMaxHealth") => FIRST_MAX.load(Relaxed),
            (500, "m_iMaxHealth") => PEER_MAX.load(Relaxed),
            _ => unsafe { takeover_get_schema(entity, class, field, array) },
        }
    }
    unsafe extern "C" fn set_schema(entity: usize, class: &Str, field: &Str, value: i64, change: bool, array: i32) {
        match (entity, field.as_str()) {
            (200, "m_iMaxHealth") => FIRST_MAX.store(value, Relaxed),
            (500, "m_iMaxHealth") => PEER_MAX.store(value, Relaxed),
            _ => unsafe { takeover_set_schema(entity, class, field, value, change, array) },
        }
    }
    unsafe extern "C" fn damage(_: usize, field: &Str) -> i32 {
        if field.as_str() == "dmg_health" { 7 } else { 0 }
    }
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for (combat, lifesteal) in [
        (r#""mechanisms":{"lifesteal":true}"#, true),
        (
            r#""modifiers":{"random_damage":{"tiers":[{"weight":1,"kind":"attacker_heal","min":1,"max":1}]}}"#,
            false,
        ),
    ] {
        let source =
            format!(r#"{{"schema_version":2,"modes":[{{"id":"composed","enabled":true,"name":"C","description":"C","base":{{{combat}}}}}]}}"#);
        let (mut rt, _imports) = composed_runtime(&source);
        add_composed_second(&mut rt);
        let _sdk = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_GetClientHealth = two_players_health; s2sdk::__s2sdk_SetClientHealth = accept_both_health;
                s2sdk::__s2sdk_GetEntSchema2 = schema; s2sdk::__s2sdk_SetEntSchema2 = set_schema;
                s2sdk::__s2sdk_GetEventInt = damage;
            }
        };
        TAKEOVER_HEALTH.store(45, Relaxed);
        FIRST_MAX.store(100, Relaxed);
        PEER_MAX.store(100, Relaxed);
        PEER_HEALTH.store(90, Relaxed);
        let round = rt.controller.generation();
        for (attacker, victim) in [(2, 5), (5, 2)] {
            let settled = if lifesteal {
                rt.lifesteal(1, attacker, victim)
            } else {
                let players = crate::game::DamagePlayers {
                    attacker: LivePlayer::resolve(attacker),
                    victim: LivePlayer::resolve(victim),
                };
                with_test_damage_frame_token(attacker as u64, || {
                    rt.queue_random_heal(&players, 7).unwrap();
                    let settled = rt.settle_random_heal(victim, attacker, 1);
                    assert_eq!(rt.settle_random_heal(victim, attacker, 1), None, "one hurt receipt grants at most once");
                    settled
                })
            };
            assert_eq!(
                settled,
                Some(attacker),
                "lifesteal={lifesteal}, state={:?}, faults={}",
                rt.life_state(attacker).map(|state| state.mechanisms.lifesteal),
                rt.faults.reasons()
            );
            assert_active(&rt, round);
        }
        assert_eq!((s2sdk::GetClientHealth(2), s2sdk::GetClientHealth(5)), (52, 97));
        let expected_max = if lifesteal {
            i64::from(funrounds_core::LIFESTEAL_MAX_HEALTH)
        } else {
            100
        };
        assert_eq!((FIRST_MAX.load(Relaxed), PEER_MAX.load(Relaxed)), (expected_max, expected_max));
        assert!(rt.prepare_round(rt.controller.round_key(9), false));
        assert_eq!(rt.controller.current_mode().unwrap().id, "composed");
        assert!(rt.effects_ready);
        assert_eq!(rt.faults.recovery, crate::fault::Recovery::Ready);
        assert_eq!(PEER_MAX.load(Relaxed), 100);
        assert_eq!(s2sdk::GetClientHealth(5), 90, "the peer completes normal round cleanup");
        assert_eq!(FIRST_MAX.load(Relaxed), 100);
        assert!(rt.retired_effects.is_empty());
        if !lifesteal {
            let players = crate::game::DamagePlayers {
                attacker: LivePlayer::resolve(5),
                victim: LivePlayer::resolve(2),
            };
            let fault = with_test_damage_frame_token(0, || rt.queue_random_heal(&players, 7).unwrap_err());
            rt.handle_fault(fault);
            assert!(!rt.controller.capabilities().random_damage);
            assert!(rt.controller.capabilities().lifesteal);
            assert!(rt.prepare_round(rt.controller.round_key(10), false));
            assert!(rt.controller.current_mode().is_none());
        }
    }
}

#[test]
fn cash_batches_skip_one_missing_account_and_reject_an_unreadable_shared_limit() {
    static PEER_CASH: AtomicI64 = AtomicI64::new(1000);
    static BAD_LIMIT: AtomicBool = AtomicBool::new(false);
    static TIME: AtomicU32 = AtomicU32::new(0);
    unsafe extern "C" fn time() -> f32 {
        f32::from_bits(TIME.load(Relaxed))
    }
    unsafe extern "C" fn tick() -> i32 {
        1
    }
    unsafe extern "C" fn schema(entity: usize, class: &Str, field: &Str, array: i32) -> i64 {
        match (entity, field.as_str()) {
            (102, "m_pInGameMoneyServices") => 0,
            (105, "m_pInGameMoneyServices") => 305,
            (305, "m_iAccount") => PEER_CASH.load(Relaxed),
            _ => unsafe { takeover_get_schema(entity, class, field, array) },
        }
    }
    unsafe extern "C" fn write(entity: usize, _: &Str, field: &Str, amount: i64, _: bool, _: i32) {
        if entity == 305 && field.as_str() == "m_iAccount" {
            PEER_CASH.store(amount, Relaxed);
        }
    }
    unsafe extern "C" fn find_limit(name: &Str) -> u64 {
        if name.as_str() == "mp_maxmoney" { 0 } else { u16::MAX.into() }
    }
    unsafe extern "C" fn console(_: i32, _: &Str) {}
    unsafe extern "C" fn limit(_: u64) -> Str {
        Str::from_str(if BAD_LIMIT.load(Relaxed) { "invalid" } else { "16000" })
    }
    unsafe extern "C" fn in_game(slot: i32) -> bool {
        matches!(slot, 2 | 5)
    }
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = composed_runtime(
        r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C",
        "economy":{"money_income":{"interval":5.0,"amount":50},"round_money_floor":1200}}]}"#,
    );
    add_composed_second(&mut runtime);
    let _cash = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientTeam = takeover_team;
            s2sdk::__s2sdk_IsClientInGame = in_game;
            s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
            s2sdk::__s2sdk_GetGameTime = time;
            s2sdk::__s2sdk_GetGameTickCount = tick;
            s2sdk::__s2sdk_GetEntSchema2 = schema;
            s2sdk::__s2sdk_SetEntSchema2 = write;
            s2sdk::__s2sdk_FindConVar = find_limit;
            s2sdk::__s2sdk_GetConVarValue = limit;
            s2sdk::__s2sdk_PrintToConsole = console;
        }
    };
    PEER_CASH.store(1000, Relaxed);
    BAD_LIMIT.store(false, Relaxed);
    let round = runtime.controller.generation();
    let settings = super::test_mode_state(runtime.controller.current_mode().unwrap())
        .mechanisms
        .money_income
        .unwrap();
    for slot in [2, 5] {
        runtime.money_income.insert(
            slot,
            (
                funrounds_core::PlayerTask {
                    round,
                    player: runtime.players.identity(slot).unwrap(),
                },
                settings,
                1.0,
            ),
        );
    }
    TIME.store(1f32.to_bits(), Relaxed);
    runtime.update_money_income();
    runtime.update_money_income();
    assert_eq!(PEER_CASH.load(Relaxed), 1050, "pay the peer once and keep the schedule");
    assert!(runtime.faults.capabilities().money);
    assert_active(&runtime, round);
    runtime.effects.clear();
    TAKEOVER_PAWN.store(0, Relaxed);
    TAKEOVER_SECOND_PAWN.store(0, Relaxed);
    runtime.event("round_start", 0);
    assert_eq!(PEER_CASH.load(Relaxed), 1200, "formal round floor reaches the connected dead peer");
    assert_eq!(runtime.faults.operation_warning_count(), 2);
    assert_eq!(runtime.controller.generation(), round);

    TAKEOVER_PAWN.store(200, Relaxed);
    TAKEOVER_SECOND_PAWN.store(500, Relaxed);
    capture_test_life(&mut runtime, 2);
    capture_test_life(&mut runtime, 5);
    for (_, _, deadline) in runtime.money_income.values_mut() {
        *deadline = 6.0;
    }
    BAD_LIMIT.store(true, Relaxed);
    TIME.store(6f32.to_bits(), Relaxed);
    runtime.update_money_income();
    assert_eq!(PEER_CASH.load(Relaxed), 1200);
    assert!(!runtime.faults.capabilities().money, "an unreadable shared limit still quarantines money");

    // Start warmup in a fresh runtime, without the quarantine from the shared limit failure.
    BAD_LIMIT.store(false, Relaxed);
    drop(_cash);
    drop(_imports);
    let (mut runtime, _imports) = composed_runtime(
        r#"{"warmup":{
            "loadout":{"clear_weapons":"none","give_weapons":"none","give_knife":"none","ammo":"inherit","fast_switch":false},
            "rules":{"respawn":false},"movement":{"self_push":false},"economy":{"round_money_floor":1300}
        },"modes":[{"id":"composed","enabled":true,"name":"C","description":"C"}]}"#,
    );
    let _cash = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientTeam = takeover_team;
            s2sdk::__s2sdk_IsClientInGame = in_game;
            s2sdk::__s2sdk_IsFakeClient = formal53_fake_client;
            s2sdk::__s2sdk_GetGameTime = time;
            s2sdk::__s2sdk_GetGameTickCount = tick;
            s2sdk::__s2sdk_GetEntSchema2 = schema;
            s2sdk::__s2sdk_SetEntSchema2 = write;
            s2sdk::__s2sdk_FindConVar = find_limit;
            s2sdk::__s2sdk_GetConVarValue = limit;
        }
    };
    TAKEOVER_PAWN.store(0, Relaxed);
    assert!(runtime.controller.start_warmup());
    let warmup_round = runtime.controller.generation();
    runtime.activate_warmup(2, None);
    assert_eq!(PEER_CASH.load(Relaxed), 1300);
    assert_eq!(runtime.faults.operation_warning_count(), 1);
    assert_eq!(runtime.controller.phase(), funrounds_core::Phase::Warmup);
    assert_eq!(runtime.controller.generation(), warmup_round);
    assert!(runtime.faults.capabilities().money);
}

#[test]
fn composed_without_per_player_demand_does_not_scan_slots() {
    static CHECKS: AtomicI32 = AtomicI32::new(0);
    unsafe extern "C" fn max_clients() -> i32 {
        64
    }
    unsafe extern "C" fn empty(_: i32) -> bool {
        CHECKS.fetch_add(1, Relaxed);
        false
    }
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = composed_runtime(r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C"}]}"#);
    let _scan = unsafe {
        mock_imports! { s2sdk::__s2sdk_GetMaxClients = max_clients; s2sdk::__s2sdk_IsClientInGame = empty; }
    };
    CHECKS.store(0, Relaxed);
    for tick in 0..64 {
        runtime.update_composed(f64::from(tick), tick);
    }
    assert_eq!(CHECKS.load(Relaxed), 0);
    assert!(runtime.engine_actions.is_empty());
}

#[test]
fn temporary_chicken_rejects_ghost_targets_not_non_ghost_teammates() {
    unsafe extern "C" fn player_model(_: i32) -> Str {
        Str::from_str("player.vmdl")
    }
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for (team, permitted) in [("none", true), ("counter_terrorists", true), ("terrorists", false)] {
        let source = format!(
            r#"{{"modes":[{{"id":"composed","enabled":true,"name":"C","description":"C",
            "visual":{{"ghost":{{"team":"{team}"}}}}}}]}}"#
        );
        let (runtime, _imports) = composed_runtime(&source);
        let _model = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_GetEntityModel = player_model;
                s2sdk::__s2sdk_GetClientTeam = takeover_team;
            }
        };
        assert_eq!(runtime.effects[&2].can_become_timed_chicken(false), permitted, "{team}");
    }
}
