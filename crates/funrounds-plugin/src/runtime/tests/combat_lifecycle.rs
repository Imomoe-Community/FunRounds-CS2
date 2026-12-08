// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;

#[test]
fn spawn_health_baseline_uses_the_single_combat_sample_before_loadout() {
    use rand::{RngExt, SeedableRng, rngs::StdRng};
    use std::sync::atomic::Ordering;
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    unsafe { install_takeover_imports() };
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_HEALTH.store(100, Ordering::Relaxed);

    for health in ["37", r#"{"min":121,"max":379}"#] {
        let mut runtime = running_chicken_runtime(
            &format!(
                r#"{{
    "healthshot": {{}},
    "modes": [
        {{
            "id": "base",
            "enabled": true,
            "name": "Base",
            "description": "Spawn baseline",
            "stats": {{
                "health": {health}
            }},
            "rules": {{
                "ordinary_chickens": false
            }}
        }}
    ]
}}"#
            ),
            "base",
        );
        runtime.rng = StdRng::seed_from_u64(987);
        let mut expected_rng = StdRng::seed_from_u64(987);
        let expected = super::test_combat_life(runtime.controller.current_mode().unwrap(), 0.0, &mut expected_rng).attributes();
        runtime.spawn(2, 2, true);
        let (task, life) = &runtime.combat.lives[&2];
        let task = *task;
        assert_eq!(life.attributes(), expected);
        assert_eq!(runtime.chickens.base_health(task), Ok(expected.health));
        assert_eq!(
            TAKEOVER_HEALTH.load(Ordering::Relaxed),
            100,
            "loadout has not written the engine health yet"
        );

        TAKEOVER_HEALTH.store(999, Ordering::Relaxed);
        runtime.spawn(2, 2, true);
        assert_eq!(runtime.chickens.base_health(task), Ok(expected.health));
        assert_eq!(
            runtime.rng.random::<u64>(),
            expected_rng.random::<u64>(),
            "neither baseline nor duplicate spawn may draw again"
        );
        TAKEOVER_HEALTH.store(100, Ordering::Relaxed);
    }
    unsafe { clear_takeover_imports() };
}

#[test]
fn eating_damage_replay_reaches_health_without_enabling_ordinary_self_damage() {
    unsafe extern "C" fn unavailable_blast_entity(_: &plugify::Str) -> i32 {
        -1
    }
    use rand::SeedableRng;
    use std::sync::atomic::Ordering;
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _outputs = TestImportsGuard;
    crate::test_support::init_plugify_strings();
    unsafe {
        install_takeover_imports();
        crate::s2sdk::__s2sdk_GetClientTeam = Some(chicken_test_team);
        crate::imomoe_native_base::__imomoe_native_base_TakeEntityDamageWithWeapon = Some(eating_damage_reentry);
    }
    let _blast = unsafe {
        mock_imports!(
            s2sdk::__s2sdk_CreateEntityByName = unavailable_blast_entity;
            s2sdk::__s2sdk_GetEntityAbsOrigin = takeover_entity_origin;
            s2sdk::__s2sdk_RemoveEntity = test_remove_entity;
        )
    };
    install_output_imports();
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_HELPER_VALID.store(true, Ordering::Relaxed);
    let was_active = crate::ACTIVE.swap(true, Ordering::AcqRel);
    let was_pending = crate::PANIC_PENDING.swap(false, Ordering::AcqRel);
    let mut results = Vec::new();
    for headshots in ["normal", "only"] {
        TAKEOVER_HEALTH.store(100, Ordering::Relaxed);
        TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
        let mut runtime = running_chicken_runtime(
            &format!(
                r#"{{
    "chicken": {{
        "revenge": {{ "enabled": true }},
        "spawn": {{
            "per_player": 1
        }}
    }},
    "modes": [
        {{
            "id": "eat",
            "enabled": true,
            "name": "Eat",
            "description": "Eat",
            "combat": {{
                "spawn_protection": false,
                "headshots": "{headshots}"
            }}
        }}
    ]
}}"#
            ),
            "eat",
        );
        let player = crate::game::LivePlayer {
            slot: 2,
            controller_handle: 102,
            pawn_handle: 200,
        };
        capture_test_life(&mut runtime, 2);
        let task = runtime.combat_task(player).unwrap();
        for _ in 0..2 {
            runtime.chickens.record_chicken_harm(task.player, &runtime.players);
        }
        assert!(runtime.track_chicken(task.round, 500));
        let mode = runtime.controller.current_mode().unwrap().clone();
        assert!(crate::RUNTIME.lock().unwrap().replace(runtime).is_none());
        let eat = || crate::apply_chicken_eating_damage(task, player, 500, funrounds_core::ChickenEatOutcome::Damage { amount: 25 }, 25);
        eat();
        let after = TAKEOVER_HEALTH.load(Ordering::Relaxed);
        assert_eq!(
            take_outputs(),
            [CapturedOutput {
                channel: "chat",
                slot: 2,
                message: "上一餐还没消化，你撑掉了 25 HP。".into()
            }],
        );
        let penalty_headshot = EATING_DAMAGE_HEADSHOT.load(Ordering::Relaxed);
        let mut blocked = Vec::new();
        for skip in [false, true] {
            blocked.push(crate::damage_decision(
                crate::damage::Damage {
                    victim: 200,
                    attacker: 200,
                    inflictor: 200,
                    weapon_kind: 0,
                    hit_group: -1,
                    traced_head: false,
                    amount: 25.0,
                    damage_type: 0,
                    weapon: -1,
                    weapon_class: None,
                    skip_plugin_rules: skip,
                },
                &mut 1.0,
                &mut false,
            ));
        }
        // A regular eating penalty retains protection; forced Death does not.
        let mut life = super::test_combat_life(&mode, 0.0, &mut rand::rngs::StdRng::seed_from_u64(1));
        life.protect(0.0);
        crate::RUNTIME
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .combat
            .lives
            .insert(player.slot, (task, life));
        TAKEOVER_HEALTH.store(100, Ordering::Relaxed);
        eat();
        let protected = TAKEOVER_HEALTH.load(Ordering::Relaxed);
        assert!(take_outputs().is_empty());
        crate::process_chicken_eat(task, player, 500, funrounds_core::ChickenEatOutcome::Death);
        let death = TAKEOVER_HEALTH.load(Ordering::Relaxed);
        let expected_fatal = {
            let guard = crate::RUNTIME.lock().unwrap();
            let runtime = guard.as_ref().unwrap();
            crate::i18n::plain_text(&runtime.text(
                player.slot,
                "chicken.announce.overeating",
                &[("player", &crate::game::player_name(player.slot))],
            ))
        };
        let fatal = take_outputs();
        assert_eq!(fatal[0].message, expected_fatal);
        assert_eq!(fatal.iter().map(|line| line.slot).collect::<Vec<_>>(), [2, 5, 7]);
        let death_headshot = EATING_DAMAGE_HEADSHOT.load(Ordering::Relaxed);
        {
            let mut guard = crate::RUNTIME.lock().unwrap();
            let runtime = guard.as_mut().unwrap();
            assert_eq!(runtime.chickens.grudge(task.player, &runtime.players), 1);
            assert!(runtime.track_chicken(task.round, 500));
        }
        TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
        TAKEOVER_HEALTH.store(100, Ordering::Relaxed);
        crate::process_chicken_eat(task, player, 500, funrounds_core::ChickenEatOutcome::RiskBlast(Default::default()));
        assert!(!TAKEOVER_PLAYER_ALIVE.load(Ordering::Relaxed));
        let guard = crate::RUNTIME.lock().unwrap();
        let runtime = guard.as_ref().unwrap();
        assert_eq!(
            runtime.chickens.grudge(task.player, &runtime.players),
            0,
            "the switch's forced death does not first add grudge"
        );
        let switch = take_outputs();
        assert_eq!(switch.iter().map(|line| line.slot).collect::<Vec<_>>(), [2, 5, 7]);
        for line in switch {
            assert_eq!(
                line.message,
                crate::i18n::plain_text(&runtime.text(line.slot, "chicken.announce.switch", &[("player", "#2")]))
            );
        }
        drop(guard);
        take_removed_entities();
        results.push((headshots, after, blocked, protected, death, penalty_headshot, death_headshot));
        crate::RUNTIME.lock().unwrap().take();
    }
    crate::ACTIVE.store(was_active, Ordering::Release);
    crate::PANIC_PENDING.store(was_pending, Ordering::Release);
    unsafe {
        clear_takeover_imports();
        crate::imomoe_native_base::__imomoe_native_base_TakeEntityDamageWithWeapon = None;
    }
    TAKEOVER_HELPER_VALID.store(false, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(false, Ordering::Relaxed);
    for (mode, after, blocked, protected, death, penalty_headshot, death_headshot) in results {
        assert_eq!(after, 75, "{mode}");
        assert_eq!(blocked, [1, 1], "ordinary self damage stays blocked: {mode}");
        assert_eq!(protected, 100, "{mode}");
        assert_eq!(death, 0, "{mode}");
        assert!(!penalty_headshot, "nonlethal penalty: {mode}");
        assert_eq!(death_headshot, mode == "only", "{mode}");
    }
}

#[test]
fn composed_healing_uses_settled_hurt_and_registered_chickens_with_one_shared_base_cap() {
    use std::sync::atomic::Ordering;
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for settings in [
        r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","combat":{"spawn_protection":false},"abilities":{"regeneration":{},"chicken_aura":{}}}]}"#,
        r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"health":100},"combat":{"spawn_protection":false},"abilities":{"regeneration":{"heal_percent":2.0},"chicken_aura":{"heal_percent":3.0}}}]}"#,
    ] {
        let (mut runtime, _imports) = composed_runtime(settings);
        runtime.ordinary_chickens.entities.discover(500, runtime.controller.generation());
        runtime.update_composed(0.0, 1);
        assert_eq!(TAKEOVER_HEALTH.load(Ordering::Relaxed), 93);
        runtime.record_regeneration_combat(2);
        runtime.update_composed(4.0, 2);
        runtime.settle_regeneration(4.0);
        assert_eq!(TAKEOVER_HEALTH.load(Ordering::Relaxed), 96, "only aura before five-second damage delay");
        runtime.update_composed(5.0, 3);
        runtime.settle_regeneration(5.0);
        assert_eq!(
            TAKEOVER_HEALTH.load(Ordering::Relaxed),
            100,
            "both heals share the captured base health cap"
        );
        TAKEOVER_HEALTH.store(150, Ordering::Relaxed);
        runtime.update_composed(6.0, 4);
        runtime.settle_regeneration(6.0);
        assert_eq!(TAKEOVER_HEALTH.load(Ordering::Relaxed), 150, "overheal from other sources is not reduced");
        runtime.ordinary_chickens.entities.clear();
        TAKEOVER_HEALTH.store(90, Ordering::Relaxed);
        runtime.update_composed(6.5, 5);
        runtime.settle_regeneration(6.5);
        assert_eq!(TAKEOVER_HEALTH.load(Ordering::Relaxed), 90, "leaving aura has no queued heal");
    }
}

#[test]
fn regeneration_waits_for_settled_combat_and_plays_once_per_recovery() {
    use crate::{runtime::composed, s2sdk};
    use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
    static TIME: AtomicI32 = AtomicI32::new(0);
    static BREATHS: AtomicI32 = AtomicI32::new(0);
    unsafe extern "C" fn time() -> f32 {
        TIME.load(Relaxed) as f32
    }
    unsafe extern "C" fn play(cue: &plugify::Str, slot: i32) -> bool {
        if slot == 2 && cue.as_str() == "funrounds.flavor.regeneration" {
            BREATHS.fetch_add(1, Relaxed);
        }
        false // An empty/missing playlist must not interrupt healing or its cadence.
    }
    unsafe extern "C" fn event_weapon(event: usize, _: &plugify::Str) -> plugify::Str {
        plugify::Str::from_str(["", "knife", "hegrenade", "smokegrenade", "flashbang"][event])
    }
    unsafe extern "C" fn event_damage(event: usize, key: &plugify::Str) -> i32 {
        match (event, key.as_str()) {
            (1, "dmg_armor") | (2, "dmg_health") => 4,
            _ => 0,
        }
    }
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = composed_runtime(
        r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"health":100},"combat":{"spawn_protection":false},"abilities":{"regeneration":{"delay_seconds":5,"interval_seconds":1,"heal":4},"dont_stop":{}}}]}"#,
    );
    unsafe {
        s2sdk::__s2sdk_GetGameTime = Some(time);
        crate::sounds::__imomoe_sounds_PlayCue = Some(play);
        s2sdk::__s2sdk_GetEventString = Some(event_weapon);
        s2sdk::__s2sdk_GetEventPlayerSlot = Some(composed_event_slot);
        s2sdk::__s2sdk_GetEventInt = Some(event_damage);
    }
    TIME.store(0, Relaxed);
    BREATHS.store(0, Relaxed);
    TAKEOVER_HEALTH.store(100, Relaxed);
    runtime.update_composed(0.0, 1);
    runtime.settle_regeneration(5.0);
    assert_eq!(BREATHS.load(Relaxed), 0, "at cap, there is no breath");

    TIME.store(6, Relaxed);
    runtime.update_composed(6.0, 2);
    assert!(
        runtime
            .engine_actions
            .iter()
            .any(|action| matches!(action, EngineAction::Composed(composed::Action::Penalty { burn: false, .. })))
    );
    // The native penalty action has subtracted HP and delivered its hurt event.
    TAKEOVER_HEALTH.store(80, Relaxed);
    runtime.event("player_hurt", 2);
    runtime.settle_regeneration(6.0);
    assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 80, "the penalty wins the same-frame tie");
    for (now, event, payload) in [(10, "player_hurt", 1), (14, "weapon_fire", 1), (18, "grenade_thrown", 2)] {
        TIME.store(now, Relaxed);
        runtime.event(event, payload);
        runtime.settle_regeneration(f64::from(now + 4));
        assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 80, "{event}/{payload} restarts the delay");
    }
    TIME.store(22, Relaxed);
    for (event, payload) in [
        ("player_hurt", 0),
        ("weapon_fire_on_empty", 0),
        ("weapon_inspect", 0),
        ("grenade_thrown", 3),
        ("grenade_thrown", 4),
    ] {
        runtime.event(event, payload);
    }
    runtime.settle_regeneration(23.0);
    assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 84);
    assert_eq!(BREATHS.load(Relaxed), 1);
    runtime.settle_regeneration(24.0);
    assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 88);
    assert_eq!(BREATHS.load(Relaxed), 1);
    TIME.store(25, Relaxed);
    runtime.event("weapon_fire", 1);
    runtime.settle_regeneration(30.0);
    unsafe { crate::sounds::__imomoe_sounds_PlayCue = None };
    assert_eq!(BREATHS.load(Relaxed), 2);
}

#[test]
fn actual_hot_floor_ignition_restarts_the_recovery_delay_before_any_flame_damage() {
    use crate::s2sdk;
    use std::sync::atomic::Ordering::Relaxed;
    unsafe extern "C" fn now() -> f32 {
        5.0
    }
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = composed_runtime(
        r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"health":100},"combat":{"spawn_protection":false},"abilities":{"regeneration":{"delay_seconds":5},"hot_floor":{"grounded_seconds":10,"ignite_after_seconds":5,"burn_damage_fraction":0,"burn_minimum_damage":0}}}]}"#,
    );
    unsafe { s2sdk::__s2sdk_GetGameTime = Some(now) };
    let player = crate::game::LivePlayer::resolve(2).unwrap();
    let task = runtime.combat_task(player).unwrap();
    runtime.update_composed(0.0, 1);
    runtime.update_composed(5.0, 2);
    assert!(runtime.begin_afterburn_ignite(task, player, 5.0).is_some());
    assert!(runtime.record_afterburn_flame(task, player, 700, 5.0));
    runtime.settle_regeneration(5.0);
    assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 90);
    runtime.settle_regeneration(10.0);
    assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 92);
}

#[test]
fn shield_recharge_updates_both_players_without_changing_the_round() {
    use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
    static HP: [AtomicI32; 2] = [const { AtomicI32::new(90) }; 2];
    static ARMOR: [AtomicI32; 2] = [const { AtomicI32::new(100) }; 2];
    static WRITES: [AtomicI32; 2] = [const { AtomicI32::new(0) }; 2];
    fn player(slot: i32) -> usize {
        usize::from(slot == 5)
    }
    unsafe extern "C" fn health(slot: i32) -> i32 {
        HP[player(slot)].load(Relaxed)
    }
    unsafe extern "C" fn armor(slot: i32) -> i32 {
        ARMOR[player(slot)].load(Relaxed)
    }
    unsafe extern "C" fn set_health(slot: i32, target: i32) {
        WRITES[player(slot)].fetch_add(1, Relaxed);
        HP[player(slot)].store(target, Relaxed);
    }
    unsafe extern "C" fn set_armor(slot: i32, target: i32) {
        ARMOR[player(slot)].store(target, Relaxed);
    }
    unsafe extern "C" fn time() -> f32 {
        0.5
    }
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = composed_runtime(
        r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"armor":100},"combat":{"energy_shield":true}}]}"#,
    );
    add_composed_second(&mut runtime);
    for i in 0..2 {
        HP[i].store(90, Relaxed);
        ARMOR[i].store(100, Relaxed);
        WRITES[i].store(0, Relaxed);
    }
    let _shield = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetGameTime = time;
            s2sdk::__s2sdk_GetClientHealth = health; s2sdk::__s2sdk_SetClientHealth = set_health;
            s2sdk::__s2sdk_GetClientArmor = armor; s2sdk::__s2sdk_SetClientArmor = set_armor;
        }
    };
    let round = runtime.controller.generation();
    for _ in 0..4 {
        runtime.refresh_combat();
    }
    for i in 0..2 {
        assert_eq!(HP[i].load(Relaxed), 100);
        assert_eq!(ARMOR[i].load(Relaxed), 91);
        assert_eq!(WRITES[i].load(Relaxed), 1);
    }
    assert_eq!(runtime.combat.lives[&2].1.shield(), Some(91));
    assert_eq!(runtime.combat.lives[&5].1.shield(), Some(91));
    assert_eq!(runtime.faults.operation_warning_count(), 0);
    assert_eq!(runtime.controller.generation(), round);
    assert_eq!(runtime.controller.current_mode().unwrap().id, "composed");
    assert!(runtime.controller.capabilities().energy_shield);
}

#[test]
fn fall_damage_uses_the_victims_resolved_multiplier() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = composed_runtime(
        r#"{
          "schema_version": 2,
          "defaults": {"base":{"modifiers":{"damage_taken_multiplier":0.5}}},
          "modes":[{"id":"composed","enabled":true,"name":"Fall","description":"Fall fixture",
            "base":{"modifiers":{"fall_damage_scale": 0.25, "fixed_outgoing_damage": 99.0}}}]
        }"#,
    );
    add_composed_second(&mut runtime);
    let players = crate::game::DamagePlayers {
        victim: LivePlayer::resolve(2),
        attacker: LivePlayer::resolve(5),
    };
    let mut hit = crate::damage::Damage {
        victim: 200,
        attacker: 500,
        inflictor: 500,
        weapon: -1,
        weapon_kind: 1,
        hit_group: 1,
        traced_head: false,
        amount: 40.0,
        damage_type: crate::damage::DMG_FALL,
        weapon_class: None,
        skip_plugin_rules: false,
    };
    assert_eq!(runtime.personal_damage_rules(&hit, &players), (None, 0.125));
    hit.damage_type = crate::damage::DMG_BULLET;
    assert_eq!(runtime.personal_damage_rules(&hit, &players), (Some(99.0), 0.5));
}

#[test]
fn full_native_shield_absorbs_breaking_hit_and_the_next_hit_reaches_health() {
    use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
    static ARMOR: AtomicI32 = AtomicI32::new(1000);
    unsafe extern "C" fn armor(_: i32) -> i32 {
        ARMOR.load(Relaxed)
    }
    unsafe extern "C" fn write(_: i32, target: i32) {
        ARMOR.store(target, Relaxed);
    }
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = composed_runtime(
        r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C","stats":{"armor":1000},"combat":{"energy_shield":true}}]}"#,
    );
    add_composed_second(&mut runtime);
    let _shield = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientTeam = takeover_team;
            s2sdk::__s2sdk_GetClientArmor = armor; s2sdk::__s2sdk_SetClientArmor = write;
        }
    };
    ARMOR.store(1000, Relaxed);
    TAKEOVER_HEALTH.store(100, Relaxed);
    let players = crate::game::DamagePlayers {
        victim: LivePlayer::resolve(2),
        attacker: LivePlayer::resolve(5),
    };
    let mut hit = crate::damage::Damage {
        victim: 200,
        attacker: 500,
        inflictor: 500,
        weapon: -1,
        weapon_kind: 1,
        hit_group: 1,
        traced_head: false,
        amount: 150.0,
        damage_type: crate::damage::DMG_BULLET,
        weapon_class: None,
        skip_plugin_rules: false,
    };
    let round = runtime.controller.generation();
    assert!(runtime.combat_damage(&hit, &players, &mut 1.0, false, false));
    assert_eq!(ARMOR.load(Relaxed), 900);
    assert_eq!(TAKEOVER_HEALTH.load(Relaxed), 100);
    assert_eq!(runtime.combat.lives[&2].1.shield(), Some(900));

    hit.amount = 1500.0;
    assert!(
        runtime.combat_damage(&hit, &players, &mut 1.0, false, false),
        "the breaking hit is fully absorbed"
    );
    assert_eq!(runtime.combat.lives[&2].1.shield(), Some(0));
    assert_eq!(ARMOR.load(Relaxed), 0);
    hit.amount = 25.0;
    assert!(
        !runtime.combat_damage(&hit, &players, &mut 1.0, false, false),
        "an unshielded hit is not blocked"
    );
    assert_eq!(ARMOR.load(Relaxed), 0);
    assert_eq!(runtime.faults.operation_warning_count(), 0);
    assert_eq!(runtime.controller.generation(), round);
    assert!(runtime.controller.capabilities().energy_shield);
}

#[test]
fn disabled_shield_does_not_read_any_player_health_during_refresh() {
    use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
    static READS: AtomicI32 = AtomicI32::new(0);
    unsafe extern "C" fn health(_: i32) -> i32 {
        READS.fetch_add(1, Relaxed);
        100
    }
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut runtime, _imports) = composed_runtime(r#"{"modes":[{"id":"composed","enabled":true,"name":"C","description":"C"}]}"#);
    add_composed_second(&mut runtime);
    let _health = unsafe {
        mock_imports! { s2sdk::__s2sdk_GetClientHealth = health; }
    };
    READS.store(0, Relaxed);
    for _ in 0..64 {
        runtime.refresh_combat();
    }
    assert_eq!(READS.load(Relaxed), 0);
    assert_eq!(runtime.combat.lives.len(), 2);
}

#[test]
fn fall_damage_scale_owns_convar_canonicalizes_configured_players_and_preserves_host_baseline_for_unconfigured_players() {
    use plugify::Str;
    use std::sync::Mutex;
    static FALL_CVAR: Mutex<f32> = Mutex::new(0.0);
    unsafe extern "C" fn find(name: &Str) -> u64 {
        if name.as_str() == "sv_falldamage_scale" { 1 } else { u64::MAX }
    }
    unsafe extern "C" fn get(handle: u64) -> Str {
        assert_eq!(handle, 1);
        Str::from_str(&FALL_CVAR.lock().unwrap().to_string())
    }
    unsafe extern "C" fn set(handle: u64, value: &Str, _: bool, _: bool) {
        assert_eq!(handle, 1);
        *FALL_CVAR.lock().unwrap() = value.as_str().parse().unwrap();
    }
    unsafe extern "C" fn mixed_team(slot: i32) -> crate::s2sdk::CSTeam {
        if slot == 5 { crate::s2sdk::CSTeam::CT } else { crate::s2sdk::CSTeam::T }
    }

    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for host_baseline in [0.0f32, 0.5f32] {
        *FALL_CVAR.lock().unwrap() = host_baseline;
        let (mut runtime, _imports) = composed_runtime(
            r#"{
              "schema_version": 2,
              "modes": [{
                "id": "composed",
                "enabled": true,
                "name": "Fall",
                "description": "Mixed fall scale fixture",
                "teams": {
                  "t": { "modifiers": { "fall_damage_scale": { "mul": 100.0 } } }
                }
              }]
            }"#,
        );
        let _cvars = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_GetClientTeam = mixed_team;
                s2sdk::__s2sdk_FindConVar = find;
                s2sdk::__s2sdk_GetConVarValue = get;
                s2sdk::__s2sdk_SetConVarValue = set;
            }
        };
        add_composed_second(&mut runtime);
        let mode = runtime.controller.current_mode().cloned().unwrap();
        let demands = runtime.round_parameter_demands();
        assert!(demands.fall_damage_scale);
        runtime.parameters.apply(&mode, demands).unwrap();
        assert_eq!(*FALL_CVAR.lock().unwrap(), 1.0);

        let fall_t = crate::damage::Damage {
            victim: 200,
            attacker: 0,
            inflictor: 0,
            weapon: -1,
            weapon_kind: 0,
            hit_group: 0,
            traced_head: false,
            amount: 20.0,
            damage_type: crate::damage::DMG_FALL,
            weapon_class: None,
            skip_plugin_rules: false,
        };
        let t_players = crate::game::DamagePlayers {
            victim: LivePlayer::resolve(2),
            attacker: None,
        };
        assert_eq!(runtime.personal_damage_rules(&fall_t, &t_players), (None, 100.0));

        let fall_ct = crate::damage::Damage { victim: 500, ..fall_t };
        let ct_players = crate::game::DamagePlayers {
            victim: LivePlayer::resolve(5),
            attacker: None,
        };
        assert_eq!(runtime.personal_damage_rules(&fall_ct, &ct_players), (None, host_baseline));

        runtime.parameters.restore().unwrap();
        assert_eq!(*FALL_CVAR.lock().unwrap(), host_baseline);
    }
}
