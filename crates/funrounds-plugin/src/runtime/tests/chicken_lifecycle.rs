// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;

#[test]
fn chicken_life_tracking_includes_warmup_and_formal_phases_but_excludes_idle() {
    use funrounds_core::Phase;

    assert!(!crate::runtime::tracks_chicken_life(Phase::Idle));
    assert!(crate::runtime::tracks_chicken_life(Phase::Warmup));
    assert!(crate::runtime::tracks_chicken_life(Phase::Preparing));
    assert!(crate::runtime::tracks_chicken_life(Phase::Running));
}

#[test]
fn player_attributed_chicken_blast_uses_the_real_damage_decision_before_self_and_headshot_filters() {
    use std::sync::atomic::Ordering;
    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    unsafe {
        install_takeover_imports();
        crate::s2sdk::__s2sdk_GetClientTeam = Some(chicken_test_team);
    }
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_HELPER_VALID.store(true, Ordering::Relaxed);
    TAKEOVER_HEALTH.store(100, Ordering::Relaxed);
    let mut runtime = running_chicken_runtime(
        r#"{
    "chicken": { "revenge": { "enabled": true } },
    "modes": [
        {
            "id": "blast",
            "enabled": true,
            "name": "Blast",
            "description": "Player-attributed chicken blast in headshot-only mode",
            "combat": {
                "headshots": "only"
            }
        }
    ]
}"#,
        "blast",
    );
    capture_test_life(&mut runtime, 2);
    let round = runtime.controller.generation();
    let actor = runtime.combat_task(crate::game::LivePlayer::resolve(2).unwrap()).unwrap();
    for _ in 0..2 {
        runtime.chickens.record_chicken_harm(actor.player, &runtime.players);
    }
    assert!(crate::RUNTIME.lock().unwrap().replace(runtime).is_none());
    let was_active = crate::ACTIVE.swap(true, Ordering::AcqRel);
    let was_pending = crate::PANIC_PENDING.swap(false, Ordering::AcqRel);
    let incoming = || crate::damage::Damage {
        victim: 200,
        attacker: 200,
        inflictor: 2048,
        weapon_kind: 0,
        hit_group: 0,
        traced_head: false,
        // A nonlethal blast is still explosion damage and must carry the
        // headshot classification in a headshots-only round.
        amount: 25.0,
        damage_type: 0x40,
        weapon: -1,
        weapon_class: None,
        skip_plugin_rules: false,
    };
    let mut multiplier = 9.0;
    let mut headshot = true;
    assert_eq!(crate::damage_decision(incoming(), &mut multiplier, &mut headshot), 1);
    assert!(!headshot);
    crate::RUNTIME
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .ordinary_chickens
        .entities
        .track_explosion(2048, round, -17);
    assert_eq!(crate::damage_decision(incoming(), &mut multiplier, &mut headshot), 0);
    assert_eq!(multiplier, 1.0);
    assert!(headshot);
    let mut physical_source = incoming();
    physical_source.inflictor = -17;
    chickens::settle_harm(actor, -17, || {
        crate::damage::with_test_damage_frame_token(12, || {
            assert_eq!(crate::damage_decision(physical_source, &mut multiplier, &mut headshot), 0);
            let mut guard = crate::RUNTIME.lock().unwrap();
            let runtime = guard.as_mut().unwrap();
            // A different death in the same tick cannot consume this blast's receipt.
            crate::damage::with_test_damage_frame_token(13, || runtime.observe_chicken_death(2, 2));
            assert_eq!(runtime.chickens.grudge(actor.player, &runtime.players), 2);
            runtime.observe_chicken_death(2, 2);
            runtime.observe_chicken_death(2, 2);
        });
    });
    let previous_pawn = TAKEOVER_SECOND_PAWN.swap(500, Ordering::Relaxed);
    let bystander = {
        let mut guard = crate::RUNTIME.lock().unwrap();
        let runtime = guard.as_mut().unwrap();
        assert_eq!(
            runtime.chickens.grudge(actor.player, &runtime.players),
            1,
            "only the fatal strike is excluded"
        );
        assert!(runtime.players.connect(5));
        let bystander = runtime.players.spawn(5, 1, 500).unwrap();
        runtime.controllers.insert(5, 105);
        // A second chicken has its own explosion (for example, reached by a chain).
        assert!(runtime.ordinary_chickens.entities.track_explosion(2050, round, -18));
        bystander
    };
    for (frame, start, expected) in [(14, 2, 1), (15, 1, 0), (16, 0, 0)] {
        {
            let mut guard = crate::RUNTIME.lock().unwrap();
            let runtime = guard.as_mut().unwrap();
            if start == 2 {
                for _ in 0..2 {
                    runtime.chickens.record_chicken_harm(bystander, &runtime.players);
                }
            }
            assert_eq!(runtime.chickens.grudge(bystander, &runtime.players), start);
        }
        crate::damage::with_test_damage_frame_token(frame, || {
            let blast = crate::damage::Damage {
                victim: 500,
                inflictor: 2050,
                ..incoming()
            };
            assert_eq!(crate::damage_decision(blast, &mut multiplier, &mut headshot), 0);
            let mut guard = crate::RUNTIME.lock().unwrap();
            let runtime = guard.as_mut().unwrap();
            runtime.observe_chicken_death(5, 2);
            runtime.observe_chicken_death(5, 2);
            assert_eq!(runtime.chickens.grudge(bystander, &runtime.players), expected);
            assert_eq!(
                runtime.chickens.grudge(actor.player, &runtime.players),
                1,
                "the bystander's death does not touch the shooter"
            );
        });
    }
    TAKEOVER_SECOND_PAWN.store(previous_pawn, Ordering::Relaxed);
    assert_eq!(multiplier, 1.0);
    assert!(headshot);
    assert!(!crate::PANIC_PENDING.load(Ordering::Acquire));
    crate::RUNTIME.lock().unwrap().take();
    crate::ACTIVE.store(was_active, Ordering::Release);
    crate::PANIC_PENDING.store(was_pending, Ordering::Release);
    unsafe { clear_takeover_imports() };
    TAKEOVER_HELPER_VALID.store(false, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(false, Ordering::Relaxed);
}

#[test]
fn real_chicken_death_queues_one_retaliation_and_only_an_actual_revenge_death_forgives_it() {
    use std::sync::atomic::{AtomicI64, Ordering};
    static CHICKEN_HEALTH: AtomicI64 = AtomicI64::new(100);

    unsafe extern "C" fn schema(entity: usize, class: &plugify::Str, field: &plugify::Str, index: i32) -> i64 {
        match (entity, class.as_str(), field.as_str()) {
            (500 | 501, "CBaseEntity", "m_iHealth") => CHICKEN_HEALTH.load(Ordering::Relaxed),
            (500 | 501, "CBaseEntity", "m_lifeState") => i64::from(CHICKEN_HEALTH.load(Ordering::Relaxed) <= 0) * 2,
            _ => unsafe { takeover_get_schema(entity, class, field, index) },
        }
    }

    unsafe extern "C" fn retaliate(
        victim: i32,
        inflictor: i32,
        attacker: i32,
        force: &plugify::Vec3,
        position: &plugify::Vec3,
        amount: f32,
        kind: i32,
        weapon: i32,
        skip: bool,
    ) -> i32 {
        let result = unsafe { eating_damage_reentry(victim, inflictor, attacker, force, position, amount, kind, weapon, skip) };
        if TAKEOVER_HEALTH.load(Ordering::Relaxed) <= 0 {
            TAKEOVER_PLAYER_ALIVE.store(false, Ordering::Relaxed);
        }
        result
    }

    let _callbacks = crate::CALLBACK_TEST.lock().unwrap();
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _outputs = TestImportsGuard;
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    unsafe {
        install_takeover_imports();
        crate::s2sdk::__s2sdk_GetClientTeam = Some(chicken_test_team);
        crate::s2sdk::__s2sdk_GetEntSchema2 = Some(schema);
        crate::s2sdk::__s2sdk_GetEntityAbsOrigin = Some(takeover_entity_origin);
        crate::imomoe_native_base::__imomoe_native_base_TakeEntityDamageWithWeapon = Some(retaliate);
    }
    install_output_imports();
    CHICKEN_HEALTH.store(100, Ordering::Relaxed);
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_LIFE_STATE.store(0, Ordering::Relaxed);
    TAKEOVER_CHICKEN_TARGET.store(500, Ordering::Relaxed);
    TAKEOVER_HEALTH.store(150, Ordering::Relaxed);
    let was_active = crate::ACTIVE.swap(true, Ordering::AcqRel);
    let was_pending = crate::PANIC_PENDING.swap(false, Ordering::AcqRel);
    let mut runtime = running_chicken_runtime(
        r#"{
    "chicken": {
        "revenge": {
            "enabled": true,
            "kill_chance_per_grudge": 100
        }
    },
    "modes": [
        {
            "id": "anger",
            "enabled": true,
            "name": "Anger",
            "description": "Kill revenge",
            "combat": {
                "spawn_protection": false
            }
        }
    ]
}"#,
        "anger",
    );
    let round = runtime.controller.generation();
    let identity = runtime.players.identity(2).unwrap();
    runtime.chickens.record_chicken_harm(identity, &runtime.players);
    assert!(runtime.track_chicken(round, 500));
    let source = crate::chicken_entities::EntityDamageSource {
        victim: 500,
        attacker: 200,
        inflictor: -1,
        ability: -1,
        damage_type: 0,
        damage: 100.0,
    };
    assert!(!runtime.chicken_damage_blocked(source));
    assert!(runtime.poll_chickens().is_empty(), "a lethal attempt alone is not a confirmed kill");
    assert!(take_outputs().is_empty());
    CHICKEN_HEALTH.store(0, Ordering::Relaxed);
    fn strike_only(actions: Vec<EngineAction>) -> chickens::Action {
        let [
            EngineAction::Chicken(chickens::Action::ResolveDeath {
                round,
                chicken,
                attacker,
                blast: Some(_),
                strike: Some(strike),
            }),
        ] = actions.as_slice()
        else {
            panic!("expected one settlement with blast and strike")
        };
        assert_eq!(strike.damage, 100.0);
        chickens::Action::ResolveDeath {
            round: *round,
            chicken: *chicken,
            attacker: *attacker,
            blast: None,
            strike: Some(*strike),
        }
    }

    let action = strike_only(runtime.poll_chickens());
    assert_eq!(runtime.chickens.grudge(identity, &runtime.players), 1);
    assert!(runtime.poll_chickens().is_empty(), "one death may be consumed only once");
    assert!(crate::RUNTIME.lock().unwrap().replace(runtime).is_none());
    chickens::execute(action);
    assert_eq!(TAKEOVER_HEALTH.load(Ordering::Relaxed), 50);
    let outputs = take_outputs().into_iter().map(|line| line.message).collect::<Vec<_>>();
    assert_eq!(outputs, ["你打死了一只鸡。", "鸡的反击让你损失了 100 HP。"]);
    let next = {
        let mut guard = crate::RUNTIME.lock().unwrap();
        let runtime = guard.as_mut().unwrap();
        assert_eq!(runtime.chickens.grudge(identity, &runtime.players), 2);
        CHICKEN_HEALTH.store(100, Ordering::Relaxed);
        TAKEOVER_CHICKEN_TARGET.store(501, Ordering::Relaxed);
        assert!(runtime.track_chicken(round, 501));
        let damage = crate::chicken_entities::EntityDamageSource { victim: 501, ..source };
        assert!(!runtime.chicken_damage_blocked(damage));
        CHICKEN_HEALTH.store(0, Ordering::Relaxed);
        let next = runtime.poll_chickens();
        assert_eq!(runtime.chickens.grudge(identity, &runtime.players), 2);
        strike_only(next)
    };
    chickens::execute(next);
    assert!(!TAKEOVER_PLAYER_ALIVE.load(Ordering::Relaxed));
    let runtime = crate::RUNTIME.lock().unwrap().take().unwrap();
    assert_eq!(runtime.chickens.grudge(identity, &runtime.players), 1);
    crate::ACTIVE.store(was_active, Ordering::Release);
    crate::PANIC_PENDING.store(was_pending, Ordering::Release);
    unsafe {
        clear_takeover_imports();
        crate::s2sdk::__s2sdk_GetEntityAbsOrigin = None;
        crate::imomoe_native_base::__imomoe_native_base_TakeEntityDamageWithWeapon = None;
    }
    TAKEOVER_PLAYER_ALIVE.store(false, Ordering::Relaxed);
    TAKEOVER_CHICKEN_TARGET.store(-1, Ordering::Relaxed);
}

#[test]
fn on_event_prestart_then_round_start_submits_ordinary_chicken_disable_cleanup_before_reset() {
    use funrounds_core::{NextMode, Phase};

    const CONFIG: &str = r#"{
    "chicken": {
        "spawn": {
            "per_player": 1,
            "minimum": 1
        }
    },
    "modes": [
        {
            "id": "chicken-on",
            "enabled": true,
            "name": "Chicken on",
            "description": "Ordinary chickens are enabled"
        },
        {
            "id": "chicken-off",
            "enabled": true,
            "name": "Chicken off",
            "description": "Ordinary chickens are disabled",
            "rules": {
                "ordinary_chickens": false
            }
        }
    ]
}"#;

    let mut runtime = running_chicken_runtime(CONFIG, "chicken-on");
    assert!(runtime.ordinary_chickens.entities.track(500, runtime.controller.generation()));
    runtime.controller.force_next(NextMode::Id("chicken-off".into())).unwrap();

    let result = run_round_prestart_then_immediate_round_start(runtime);
    assert_eq!(
        result.removed_after_prestart,
        [500],
        "cleanup selected by prestart must reach the engine before it returns"
    );
    assert!(result.queued_chicken_cleanup_after_prestart.is_empty());
    assert_eq!(result.mode_after_prestart.as_deref(), Some("chicken-off"));
    assert_eq!(result.forced_next_after_prestart, None, "prestart consumed the forced mode exactly once");
    assert!(result.has_global_chicken_after_prestart);
    assert_eq!(result.mode_after_round_start.as_deref(), Some("chicken-off"));
    assert_eq!(result.forced_next_after_round_start, None);
    assert_eq!(result.phase_after_round_start, Phase::Preparing);
    assert!(
        result.effects_ready_after_round_start,
        "round-start cleanup gate must confirm the submitted removal"
    );
    assert!(result.cleanup_complete_after_round_start);
    assert!(!result.panic_pending);
}

#[test]
fn on_event_prestart_then_round_start_submits_cleanup_after_reload_removes_global_chicken() {
    use funrounds_core::{NextMode, Phase};

    const WITH_CHICKEN: &str = r#"{
    "chicken": {
        "spawn": {
            "per_player": 1,
            "minimum": 1
        }
    },
    "modes": [
        {
            "id": "chicken-on",
            "enabled": true,
            "name": "Chicken on",
            "description": "Ordinary chickens are enabled"
        }
    ]
}"#;
    const WITHOUT_CHICKEN: &str = r#"{
    "modes": [
        {
            "id": "chicken-on",
            "enabled": true,
            "name": "Chicken on",
            "description": "The pending reload removes global chicken support"
        }
    ]
}"#;

    let mut runtime = running_chicken_runtime(WITH_CHICKEN, "chicken-on");
    assert!(runtime.ordinary_chickens.entities.track(500, runtime.controller.generation()));
    runtime.controller.queue_config(super::parse_test_config(WITHOUT_CHICKEN).unwrap());
    runtime.pending_texts = Some(funrounds_core::TextBundle::embedded("zh-CN").unwrap());
    runtime.controller.force_next(NextMode::Id("chicken-on".into())).unwrap();

    let result = run_round_prestart_then_immediate_round_start(runtime);
    assert_eq!(
        result.removed_after_prestart,
        [500],
        "reload cleanup selected by prestart must reach the engine before it returns"
    );
    assert!(result.queued_chicken_cleanup_after_prestart.is_empty());
    assert_eq!(result.mode_after_prestart.as_deref(), Some("chicken-on"));
    assert_eq!(result.forced_next_after_prestart, None, "prestart consumed the forced mode exactly once");
    assert!(
        !result.has_global_chicken_after_prestart,
        "the pending configuration without [chicken] was applied"
    );
    assert_eq!(result.mode_after_round_start.as_deref(), Some("chicken-on"));
    assert_eq!(result.forced_next_after_round_start, None);
    assert_eq!(result.phase_after_round_start, Phase::Preparing);
    assert!(
        result.effects_ready_after_round_start,
        "round-start cleanup gate must confirm the submitted removal"
    );
    assert!(result.cleanup_complete_after_round_start);
    assert!(!result.panic_pending);
}

#[test]
fn ordinary_chicken_exit_restores_its_scale_without_retaking_external_ownership() {
    use crate::s2sdk;
    use funrounds_core::{NextMode, Phase};
    use std::sync::atomic::Ordering;
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    const CONFIG: &str = r#"{
    "chicken": {},
    "modes": [
        {
            "id": "on",
            "enabled": true,
            "name": "On",
            "description": "On"
        },
        {
            "id": "off",
            "enabled": true,
            "name": "Off",
            "description": "Off",
            "rules": {
                "ordinary_chickens": false
            }
        }
    ]
}"#;
    for (remove_config, external_scale) in [(false, None), (true, Some(1.6_f32))] {
        LIFECYCLE_REMOVED_HANDLES.lock().unwrap().clear();
        TAKEOVER_TICK.store(2, Ordering::Relaxed);
        DROP_SCALE.store(1.4f32.to_bits(), Ordering::Relaxed);
        unsafe {
            install_takeover_imports();
            s2sdk::__s2sdk_GetMaxClients = Some(lifecycle_empty_clients);
            s2sdk::__s2sdk_IsValidEntHandle = Some(lifecycle_entity_valid);
            s2sdk::__s2sdk_GetEntityClassname = Some(lifecycle_entity_class);
            s2sdk::__s2sdk_GetEntSchema2 = Some(lifecycle_entity_schema);
            s2sdk::__s2sdk_FindConVar = Some(lifecycle_find_convar);
            s2sdk::__s2sdk_RemoveEntity = Some(lifecycle_remove_entity);
            s2sdk::__s2sdk_GetEntityModelScale = Some(drop_test_scale);
            s2sdk::__s2sdk_SetEntityModelScale = Some(drop_test_set_scale);
        }
        let mut runtime = running_chicken_runtime(CONFIG, "on");
        assert!(runtime.ordinary_chickens.entities.discover(500, runtime.controller.generation()));
        runtime.public_properties.scale_model(
            500,
            public_properties::ScaleKind::OrdinaryChicken,
            Some(&funrounds_core::v2::DrawValue::Fixed(0.75)),
            &mut runtime.rng,
        );
        assert_eq!(runtime.public_properties.model_scale_snapshot(500), Some((1.4, 0.75)));
        assert_eq!(f32::from_bits(DROP_SCALE.load(Ordering::Relaxed)), 0.75);
        if let Some(scale) = external_scale {
            DROP_SCALE.store(scale.to_bits(), Ordering::Relaxed);
        }
        if remove_config {
            runtime
                .controller
                .queue_config(super::parse_test_config(CONFIG.replace(r#""chicken": {},"#, "").as_str()).unwrap());
            runtime.pending_texts = Some(funrounds_core::TextBundle::embedded("zh-CN").unwrap());
        }
        runtime
            .controller
            .force_next(NextMode::Id(if remove_config { "on" } else { "off" }.into()))
            .unwrap();
        runtime.event("round_prestart", 0);
        let context = runtime.take_prestart_context().unwrap();
        runtime.finish_round_prestart(context);
        runtime.event("round_start", 0);
        assert!(runtime.controller.enabled());
        assert_eq!(runtime.controller.phase(), Phase::Preparing);
        assert_eq!(
            runtime.controller.current_mode().map(|mode| mode.id.as_str()),
            Some(if remove_config { "on" } else { "off" })
        );
        assert!(runtime.effects_ready);
        assert!(runtime.cleanup_complete_for_round_transition_without_bombs());
        assert!(runtime.public_properties.is_restored());
        assert!(runtime.ordinary_chickens.entities.is_empty());
        assert!(LIFECYCLE_REMOVED_HANDLES.lock().unwrap().is_empty(), "external chicken is never deleted");
        let status = runtime.command(crate::commands::Command::Status, -1).unwrap();
        assert!(status.contains("recovery=Ready cleanup_pending=false"), "{status}");
        assert_eq!(f32::from_bits(DROP_SCALE.load(Ordering::Relaxed)), external_scale.unwrap_or(1.4));
        unsafe {
            clear_takeover_imports();
            s2sdk::__s2sdk_GetEntityModelScale = None;
            s2sdk::__s2sdk_SetEntityModelScale = None;
            s2sdk::__s2sdk_RemoveEntity = None;
        }
    }
}

#[test]
fn chicken_follow_blocking_remains_enabled_when_eating_is_disabled() {
    let source = r#"{
    "chicken": {
        "eating": {
            "enabled": true
        }
    },
    "modes": [
        {
            "id": "no-eating",
            "enabled": true,
            "name": "No eating",
            "description": "Native chicken following is blocked independently from eating",
            "abilities": {
                "chicken_eating": false
            }
        }
    ]
}"#;
    let mut runtime = running_chicken_runtime(source, "no-eating");
    assert!(!runtime.controller.current_mode().unwrap().world.chicken_eating.unwrap_or(false));
    assert!(runtime.chicken_follow_block_supported());
    assert!(runtime.chicken_follow_block_desired());

    runtime.controller.set_enabled(false);
    assert!(!runtime.chicken_follow_block_desired());
}

#[test]
fn chicken_callbacks_reserve_one_entity_before_spending_press_stomach_or_rng() {
    use rand::{RngExt, SeedableRng, rngs::StdRng};
    use std::sync::atomic::Ordering;
    unsafe extern "C" fn pawns(slot: i32) -> usize {
        match slot {
            2 => 200,
            5 => 300,
            _ => 0,
        }
    }
    unsafe extern "C" fn valid(handle: i32) -> bool {
        matches!(handle, 102 | 105 | 200 | 300 | 500 | 501)
    }
    unsafe extern "C" fn controller(pawn: usize, _: &plugify::Str, _: &plugify::Str, _: i32) -> i32 {
        match pawn {
            200 => 102,
            300 => 105,
            _ => -1,
        }
    }
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    unsafe {
        install_takeover_imports();
        crate::s2sdk::__s2sdk_GetClientPawn = Some(pawns);
        crate::s2sdk::__s2sdk_IsValidEntHandle = Some(valid);
        crate::s2sdk::__s2sdk_GetEntSchemaEnt2 = Some(controller);
    }
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_HEALTH.store(100, Ordering::Relaxed);
    TAKEOVER_CHICKEN_TARGET.store(500, Ordering::Relaxed);
    let mut runtime = running_chicken_runtime(
        r#"{
    "chicken": {
        "spawn": {
            "per_player": 1
        }
    },
    "modes": [
        {
            "id": "eat",
            "enabled": true,
            "name": "Eat",
            "description": "Reservation"
        }
    ]
}"#,
        "eat",
    );
    runtime.players.connect(5);
    runtime.players.spawn(5, 1, 300);
    runtime.controllers.insert(5, 105);
    let round = runtime.controller.generation();
    let task = |slot| funrounds_core::PlayerTask {
        round,
        player: runtime.players.identity(slot).unwrap(),
    };
    let first = task(2);
    let second = task(5);
    runtime.chickens.observe_life(first, 100);
    runtime.chickens.observe_life(second, 100);
    assert!(runtime.track_chicken(round, 500));

    runtime.observe_chicken_use_target(200, 500, true);
    assert_eq!(runtime.chickens.undigested(first), Ok(1));
    runtime.rng = StdRng::seed_from_u64(1984);
    let mut expected_rng = StdRng::seed_from_u64(1984);
    // Both selectors run before update can remove the first eater's reserved entity.
    runtime.observe_chicken_use_target(300, 500, true);
    assert_eq!(runtime.chickens.undigested(second), Ok(0));
    assert!(!runtime.ordinary_chickens.use_buttons.contains_key(&5));
    assert_eq!(runtime.rng.random::<u64>(), expected_rng.random::<u64>());
    assert_eq!(
        runtime
            .engine_actions
            .iter()
            .filter(|action| matches!(action, EngineAction::Chicken(chickens::Action::Eat { .. })))
            .count(),
        1
    );

    // A different valid target on that same unspent press remains consumable.
    TAKEOVER_CHICKEN_TARGET.store(501, Ordering::Relaxed);
    assert!(runtime.track_chicken(round, 501));
    runtime.observe_chicken_use_target(300, 501, true);
    assert_eq!(runtime.chickens.undigested(second), Ok(1));
    assert_eq!(
        runtime
            .engine_actions
            .iter()
            .filter(|action| matches!(action, EngineAction::Chicken(chickens::Action::Eat { .. })))
            .count(),
        2
    );
    TAKEOVER_CHICKEN_TARGET.store(-1, Ordering::Relaxed);
    unsafe { clear_takeover_imports() };
}

#[test]
fn rejected_chicken_consumption_releases_reservation_and_leaves_the_press_unspent() {
    use std::sync::atomic::Ordering;
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    unsafe { install_takeover_imports() };
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    TAKEOVER_HEALTH.store(0, Ordering::Relaxed);
    TAKEOVER_CHICKEN_TARGET.store(500, Ordering::Relaxed);
    let mut runtime = running_chicken_runtime(
        r#"{
    "chicken": {
        "spawn": {
            "per_player": 1
        }
    },
    "modes": [
        {
            "id": "eat",
            "enabled": true,
            "name": "Eat",
            "description": "Rejected reservation"
        }
    ]
}"#,
        "eat",
    );
    let round = runtime.controller.generation();
    let task = funrounds_core::PlayerTask {
        round,
        player: runtime.players.identity(2).unwrap(),
    };
    runtime.chickens.observe_life(task, 100);
    assert!(runtime.track_chicken(round, 500));
    runtime.observe_chicken_use_target(200, 500, true);
    assert!(runtime.ordinary_chickens.entities.owned_handles(round).contains(&500));
    assert_eq!(runtime.chickens.undigested(task), Ok(0));
    assert!(!runtime.ordinary_chickens.use_buttons.contains_key(&2));
    assert!(runtime.engine_actions.is_empty());

    TAKEOVER_HEALTH.store(100, Ordering::Relaxed);
    runtime.observe_chicken_use_target(200, 500, true);
    assert_eq!(runtime.chickens.undigested(task), Ok(1));
    assert_eq!(runtime.engine_actions.len(), 1);
    TAKEOVER_CHICKEN_TARGET.store(-1, Ordering::Relaxed);
    unsafe { clear_takeover_imports() };
}

#[test]
fn chicken_risk_finish_survives_round_end_but_not_death_or_identity_changes() {
    use std::sync::atomic::Ordering;
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_OBSERVER.store(false, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    TAKEOVER_HEALTH.store(5000, Ordering::Relaxed);
    unsafe {
        install_takeover_imports();
    }
    let mut runtime = running_chicken_runtime(
        r#"{
    "chicken": {
        "spawn": {
            "per_player": 1
        }
    },
    "modes": [
        {
            "id": "risk",
            "enabled": true,
            "name": "Risk",
            "description": "Risk"
        }
    ]
}"#,
        "risk",
    );
    let player = crate::game::LivePlayer {
        slot: 2,
        controller_handle: 102,
        pawn_handle: 200,
    };
    let task = runtime.combat_task(player).unwrap();
    assert!(runtime.chicken_risk_finish_current(task, player));
    runtime.event("round_end", 0);
    assert_ne!(runtime.controller.generation(), task.round);
    assert!(runtime.chicken_risk_finish_current(task, player));
    TAKEOVER_PLAYER_ALIVE.store(false, Ordering::Relaxed);
    TAKEOVER_HEALTH.store(0, Ordering::Relaxed);
    assert!(!runtime.chicken_risk_finish_current(task, player));
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_HEALTH.store(100, Ordering::Relaxed);
    TAKEOVER_PAWN.store(201, Ordering::Relaxed);
    assert!(!runtime.chicken_risk_finish_current(task, player));
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    assert!(runtime.players.spawn(2, 2, 200).is_some());
    assert!(!runtime.chicken_risk_finish_current(task, player));
    let new_task = funrounds_core::PlayerTask {
        round: task.round,
        player: runtime.players.identity(2).unwrap(),
    };
    assert!(runtime.chicken_risk_finish_current(new_task, player));
    runtime.close_ended_chickens();
    assert!(!runtime.chicken_risk_finish_current(new_task, player));
    unsafe {
        clear_takeover_imports();
    }
}

#[test]
fn chicken_consumption_rearms_from_polled_release_without_a_selector_release_callback() {
    use std::sync::atomic::Ordering;
    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_OBSERVER.store(false, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    TAKEOVER_HEALTH.store(100, Ordering::Relaxed);
    unsafe {
        install_takeover_imports();
        crate::s2sdk::__s2sdk_GetClientButtons = Some(use_test_buttons);
    }
    let mut runtime = running_chicken_runtime(
        r#"{
    "chicken": {
        "spawn": {
            "per_player": 1
        }
    },
    "modes": [
        {
            "id": "use-test",
            "enabled": true,
            "name": "Use",
            "description": "Use"
        }
    ]
}"#,
        "use-test",
    );
    let round = runtime.controller.generation();
    let task = funrounds_core::PlayerTask {
        round,
        player: runtime.players.identity(2).unwrap(),
    };
    assert!(runtime.chickens.observe_life(task, 100));
    assert!(runtime.track_chicken(round, 500));
    TAKEOVER_CHICKEN_TARGET.store(500, Ordering::Relaxed);
    USE_BUTTONS.store(1 << 5, Ordering::Relaxed);
    runtime.observe_chicken_use_target(200, -1, true);
    assert!(!runtime.ordinary_chickens.use_buttons.contains_key(&2));
    runtime.observe_chicken_use_target(200, 500, true);
    assert_eq!(
        runtime
            .engine_actions
            .iter()
            .filter(|action| matches!(
                action,
                crate::runtime::EngineAction::Chicken(crate::runtime::chickens::Action::Eat { .. })
            ))
            .count(),
        1
    );
    assert!(runtime.track_chicken(round, 501));
    TAKEOVER_CHICKEN_TARGET.store(501, Ordering::Relaxed);
    runtime.release_chicken_use_buttons();
    runtime.observe_chicken_use_target(200, 501, true);
    assert_eq!(
        runtime
            .engine_actions
            .iter()
            .filter(|action| matches!(
                action,
                crate::runtime::EngineAction::Chicken(crate::runtime::chickens::Action::Eat { .. })
            ))
            .count(),
        1
    );

    USE_BUTTONS.store(0, Ordering::Relaxed);
    runtime.release_chicken_use_buttons();
    assert!(!runtime.ordinary_chickens.use_buttons.contains_key(&2));
    USE_BUTTONS.store(1 << 5, Ordering::Relaxed);
    runtime.observe_chicken_use_target(200, 501, true);
    assert_eq!(
        runtime
            .engine_actions
            .iter()
            .filter(|action| matches!(
                action,
                crate::runtime::EngineAction::Chicken(crate::runtime::chickens::Action::Eat { .. })
            ))
            .count(),
        2
    );
    unsafe {
        clear_takeover_imports();
        crate::s2sdk::__s2sdk_GetClientButtons = None;
    }
    TAKEOVER_PLAYER_ALIVE.store(false, Ordering::Relaxed);
}

#[test]
fn ordinary_chicken_policy_gates_population_purchase_and_eating_and_cleans_owned_entities() {
    use funrounds_core::{ChickenBlastConfig, PlayerTask};
    use std::sync::atomic::Ordering;

    const CONFIG: &str = r#"{
    "chicken": {
        "spawn": {
            "per_player": 1,
            "minimum": 1
        }
    },
    "modes": [
        {
            "id": "chicken-on",
            "enabled": true,
            "name": "Chicken on",
            "description": "Ordinary chickens are enabled by default"
        },
        {
            "id": "chicken-off",
            "enabled": true,
            "name": "Chicken off",
            "description": "Ordinary chickens are disabled",
            "rules": {
                "ordinary_chickens": false
            }
        },
        {
            "id": "eating-off",
            "enabled": true,
            "name": "Eating off",
            "description": "Only E eating is disabled",
            "rules": {
                "ordinary_chickens": true
            },
            "abilities": {
                "chicken_eating": false
            }
        }
    ]
}"#;
    const NO_GLOBAL_CHICKEN: &str = r#"{
    "schema_version": 2,
    "modes": [
        {
            "id": "chicken-on",
            "enabled": true,
            "name": "Chicken on",
            "description": "Without top-level chicken settings the mode cannot opt in"
        }
    ]
}"#;

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    TAKEOVER_HEALTH.store(100, Ordering::Relaxed);
    TAKEOVER_CHICKEN_TARGET.store(-1, Ordering::Relaxed);
    unsafe {
        install_takeover_imports();
        crate::s2sdk::__s2sdk_GetClientTeam = Some(chicken_test_team);
        crate::s2sdk::__s2sdk_GetEntityAbsOrigin = Some(chicken_test_origin);
    }

    let _ground = crate::runtime::chickens::placement::mock_ground_traces();
    let mut runtime = running_chicken_runtime(CONFIG, "chicken-on");
    let first_round = runtime.controller.generation();
    assert!(runtime.controller.current_mode().unwrap().world.ordinary_chickens);
    assert!(runtime.ordinary_chickens_enabled());

    // Exercise the real population and purchase request paths using a single live T slot.
    runtime.queue_chicken_population();
    assert_eq!(
        runtime
            .engine_actions
            .iter()
            .filter(|action| matches!(
                action,
                crate::runtime::EngineAction::Chicken(crate::runtime::chickens::Action::Spawn { .. })
            ))
            .count(),
        1
    );
    assert!(runtime.track_chicken(first_round, 500));
    let identity = runtime.players.identity(2).expect("connected test player");
    let task = PlayerTask {
        round: first_round,
        player: identity,
    };
    assert!(runtime.chickens.observe_life(task, 100));
    runtime
        .command(crate::commands::Command::Chicken, 2)
        .expect("ordinary chicken purchase request");
    let purchase = runtime
        .engine_actions
        .iter()
        .find_map(|action| match action {
            crate::runtime::EngineAction::Chicken(crate::runtime::chickens::Action::Purchase { task, player, price, origin }) => {
                assert_eq!(*origin, plugify::Vec3 { x: 10.0, y: 20.0, z: 30.0 });
                Some(crate::runtime::EngineAction::Chicken(crate::runtime::chickens::Action::Purchase {
                    task: *task,
                    player: *player,
                    price: *price,
                    origin: *origin,
                }))
            }
            _ => None,
        })
        .expect("purchase is queued");
    assert!(runtime.action_valid(&purchase));

    // A committed E target for an owned chicken enters the ordinary eating path.
    TAKEOVER_CHICKEN_TARGET.store(500, Ordering::Relaxed);
    runtime.observe_chicken_use_target(200, 500, true);
    let eat = runtime
        .engine_actions
        .iter()
        .find(|action| {
            matches!(
                action,
                crate::runtime::EngineAction::Chicken(crate::runtime::chickens::Action::Eat { .. })
            )
        })
        .expect("enabled ordinary chicken E use queues an eat");
    assert!(runtime.action_valid(eat));
    runtime
        .engine_actions
        .push(crate::runtime::EngineAction::Chicken(crate::runtime::chickens::Action::ResolveDeath {
            round: first_round,
            chicken: 500,
            attacker: None,
            blast: Some((plugify::Vec3 { x: 10.0, y: 20.0, z: 30.0 }, ChickenBlastConfig::default())),
            strike: None,
        }));

    // Selecting a mode with ordinary_chickens=false retires only owned handles and drops
    // every queued ordinary-chicken side effect without treating cleanup as a kill.
    runtime.controller.force_next(funrounds_core::NextMode::Id("chicken-off".into())).unwrap();
    let next_round = runtime.controller.round_key(2);
    assert!(runtime.select_round(next_round, false, true));
    let second_round = runtime.controller.generation();
    assert!(!runtime.ordinary_chickens_enabled());
    assert!(!runtime.chicken_follow_block_desired(), "ordinary opt-out releases the follow veto too");
    assert_eq!(runtime.take_chicken_cleanup(), [500]);
    assert!(!runtime.action_valid(&purchase));
    assert!(!runtime.engine_actions.iter().any(|action| {
        matches!(
            action,
            crate::runtime::EngineAction::Chicken(crate::runtime::chickens::Action::Spawn { .. })
                | crate::runtime::EngineAction::Chicken(crate::runtime::chickens::Action::Purchase { .. })
                | crate::runtime::EngineAction::Chicken(crate::runtime::chickens::Action::Eat { .. })
                | crate::runtime::EngineAction::Chicken(crate::runtime::chickens::Action::ResolveDeath { .. })
        )
    }));
    assert!(!runtime.track_chicken(second_round, 900));
    assert!(runtime.command(crate::commands::Command::Chicken, 2).is_err());

    // Even a stale owned target cannot be eaten when ordinary chickens are disabled.
    runtime.ordinary_chickens.entities.track(501, second_round);
    assert!(runtime.chickens.observe_life(
        PlayerTask {
            round: second_round,
            player: identity
        },
        100
    ));
    TAKEOVER_CHICKEN_TARGET.store(501, Ordering::Relaxed);
    runtime.observe_chicken_use_target(200, 501, true);
    assert!(runtime.ordinary_chickens.entities.contains(501, second_round));
    assert!(!runtime.engine_actions.iter().any(|action| matches!(
        action,
        crate::runtime::EngineAction::Chicken(crate::runtime::chickens::Action::Eat { .. })
    )));
    runtime.queue_chicken_population();
    assert_eq!(runtime.take_chicken_cleanup(), [501]);
    assert!(!runtime.ordinary_chickens.entities.contains(501, second_round));
    assert!(!runtime.engine_actions.iter().any(|action| matches!(
        action,
        crate::runtime::EngineAction::Chicken(crate::runtime::chickens::Action::Spawn { .. })
    )));

    // chicken_eating=false remains an E-only switch; it does not disable chickens.
    let mut eating_off = running_chicken_runtime(CONFIG, "eating-off");
    let eating_round = eating_off.controller.generation();
    assert!(eating_off.ordinary_chickens_enabled());
    assert!(eating_off.track_chicken(eating_round, 502));
    let eating_identity = eating_off.players.identity(2).expect("connected test player");
    assert!(eating_off.chickens.observe_life(
        PlayerTask {
            round: eating_round,
            player: eating_identity
        },
        100
    ));
    TAKEOVER_CHICKEN_TARGET.store(502, Ordering::Relaxed);
    eating_off.observe_chicken_use_target(200, 502, true);
    assert!(eating_off.ordinary_chickens.entities.contains(502, eating_round));
    assert!(!eating_off.engine_actions.iter().any(|action| matches!(
        action,
        crate::runtime::EngineAction::Chicken(crate::runtime::chickens::Action::Eat { .. })
    )));
    eating_off.cleanup_ordinary_chickens();

    // Map/external chickens count toward the same threshold without becoming ours.
    let mut external = running_chicken_runtime(CONFIG, "chicken-on");
    let external_round = external.controller.generation();
    TAKEOVER_CHICKEN_TARGET.store(500, Ordering::Relaxed);
    unsafe {
        crate::s2sdk::__s2sdk_FindEntityByClassname = Some(one_external_chicken);
    }
    external.queue_chicken_population();
    assert_eq!(external.ordinary_chickens.entities.active_handles(external_round), [500]);
    assert!(external.ordinary_chickens.entities.owned_handles(external_round).is_empty());
    assert_eq!(
        external
            .engine_actions
            .iter()
            .filter(|action| matches!(
                action,
                crate::runtime::EngineAction::Chicken(crate::runtime::chickens::Action::Spawn { .. })
            ))
            .count(),
        1,
        "one external chicken remains below the existing ceil(1.5 * target) refill threshold"
    );
    external.engine_actions.clear();
    assert!(
        !external.track_chicken(external_round, 500),
        "discovery never acquires creation ownership"
    );
    let external_task = PlayerTask {
        round: external_round,
        player: external.players.identity(2).unwrap(),
    };
    assert!(external.chickens.observe_life(external_task, 100));
    external.observe_chicken_use_target(200, 500, true);
    assert!(external.engine_actions.iter().any(|action| matches!(
        action,
        crate::runtime::EngineAction::Chicken(crate::runtime::chickens::Action::Eat { chicken: 500, .. })
    )));
    external.cleanup_ordinary_chickens();
    assert!(
        external.take_chicken_cleanup().is_empty(),
        "even a reserved external chicken is not lifecycle-deleted"
    );
    assert!(external.ordinary_chickens.entities.is_empty());
    unsafe {
        crate::s2sdk::__s2sdk_FindEntityByClassname = Some(no_external_chickens);
    }

    let mut crowded = running_chicken_runtime(CONFIG, "chicken-on");
    let crowded_round = crowded.controller.generation();
    for handle in 500..504 {
        assert!(crowded.ordinary_chickens.entities.discover(handle, crowded_round));
    }
    assert!(crowded.ordinary_chickens.entities.track(504, crowded_round));
    crowded.queue_chicken_population();
    assert_eq!(
        crowded.take_chicken_cleanup(),
        [504],
        "trim only the created chicken, even if external population alone exceeds the maximum"
    );
    assert_eq!(crowded.ordinary_chickens.entities.active_handles(crowded_round), [500, 501, 502, 503]);
    assert!(crowded.engine_actions.is_empty());
    crowded.ordinary_chickens.spawn_round = None;
    crowded.queue_chicken_population();
    assert!(crowded.take_chicken_cleanup().is_empty());
    assert!(crowded.engine_actions.is_empty(), "remaining external excess neither deletes nor refills");

    // No top-level chicken settings means no population, use or purchase.
    let mut no_global = running_chicken_runtime(NO_GLOBAL_CHICKEN, "chicken-on");
    assert!(!no_global.controller.current_mode().unwrap().world.ordinary_chickens);
    assert!(!no_global.ordinary_chickens_enabled());
    let no_global_round = no_global.controller.generation();
    let no_global_identity = no_global.players.identity(2).expect("connected test player");
    no_global.ordinary_chickens.entities.track(901, no_global_round);
    assert!(no_global.chickens.observe_life(
        PlayerTask {
            round: no_global_round,
            player: no_global_identity,
        },
        100
    ));
    TAKEOVER_CHICKEN_TARGET.store(901, Ordering::Relaxed);
    no_global.observe_chicken_use_target(200, 901, true);
    assert!(no_global.ordinary_chickens.entities.contains(901, no_global_round));
    assert!(!no_global.engine_actions.iter().any(|action| matches!(
        action,
        crate::runtime::EngineAction::Chicken(crate::runtime::chickens::Action::Eat { .. })
    )));
    no_global.queue_chicken_population();
    assert_eq!(no_global.take_chicken_cleanup(), [901]);
    assert!(no_global.engine_actions.is_empty());
    assert!(!no_global.track_chicken(no_global_round, 900));
    assert!(no_global.command(crate::commands::Command::Chicken, 2).is_err());

    let before_reload = no_global.controller.generation();
    no_global.ordinary_chickens.entities.track(902, before_reload);
    no_global
        .controller
        .force_next(funrounds_core::NextMode::Id("chicken-on".into()))
        .unwrap();
    assert!(no_global.select_round(no_global.controller.round_key(2), false, true));
    assert_eq!(
        no_global.take_chicken_cleanup(),
        [902],
        "a selected mode without global [chicken] retires existing entities"
    );

    let mut reload_off = running_chicken_runtime(CONFIG, "chicken-on");
    let reload_round = reload_off.controller.generation();
    reload_off.ordinary_chickens.entities.track(903, reload_round);
    reload_off.controller.queue_config(super::parse_test_config(NO_GLOBAL_CHICKEN).unwrap());
    reload_off.pending_texts = Some(funrounds_core::TextBundle::embedded("zh-CN").unwrap());
    reload_off
        .controller
        .force_next(funrounds_core::NextMode::Id("chicken-on".into()))
        .unwrap();
    assert!(reload_off.select_round(reload_off.controller.round_key(2), false, true));
    assert_eq!(
        reload_off.take_chicken_cleanup(),
        [903],
        "removing global [chicken] on reload clears existing owned entities"
    );

    TAKEOVER_CHICKEN_TARGET.store(-1, Ordering::Relaxed);
    unsafe { clear_takeover_imports() };
}

#[test]
fn ordinary_chicken_cleanup_paths_preserve_healthshot_base() {
    use funrounds_core::PlayerTask;
    use std::sync::atomic::Ordering;

    const HEALTHSHOT_ONLY: &str = r#"{
    "healthshot": {
        "heal_base_fraction": 0.5,
        "cap_base_multiple": 3
    },
    "modes": [
        {
            "id": "healthshot-only",
            "enabled": true,
            "name": "Healthshot only",
            "description": "Ordinary chickens are globally absent"
        }
    ]
}"#;
    const ORDINARY_CHICKENS_OFF: &str = r#"{
    "chicken": {
        "eating": {
            "enabled": true
        }
    },
    "healthshot": {
        "heal_base_fraction": 0.5,
        "cap_base_multiple": 3
    },
    "modes": [
        {
            "id": "chicken-off",
            "enabled": true,
            "name": "Chicken off",
            "description": "The mode disables ordinary chickens",
            "rules": {
                "ordinary_chickens": false
            }
        }
    ]
}"#;

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    TAKEOVER_HEALTH.store(100, Ordering::Relaxed);
    TAKEOVER_HEALTHSHOT_WEAPON.store(124, Ordering::Relaxed);
    unsafe { install_takeover_imports() };

    let mut runtime = running_chicken_runtime(HEALTHSHOT_ONLY, "healthshot-only");
    runtime.healthshot = healthshot::State::active_fixture();
    runtime.spawn(2, 2, false);
    capture_test_life(&mut runtime, 2);
    let task = PlayerTask {
        round: runtime.controller.generation(),
        player: runtime.players.identity(2).expect("spawn captures the current life"),
    };
    assert_eq!(runtime.chickens.base_health(task), Ok(100));
    assert!(!runtime.ordinary_chickens_enabled());

    // Runtime::update polls dead owned chickens, then queues population. With no global
    // [chicken], both real composition paths perform ordinary-chicken cleanup.
    assert!(runtime.poll_chickens().is_empty());
    runtime.queue_chicken_population();

    assert_eq!(runtime.chickens.base_health(task), Ok(100));
    assert!(!runtime.engine_actions.iter().any(|action| matches!(
        action,
        crate::runtime::EngineAction::Chicken(crate::runtime::chickens::Action::Spawn { .. })
    )));
    assert!(!runtime.reject_healthshot_use(200, 124));

    let mut ordinary_off = running_chicken_runtime(ORDINARY_CHICKENS_OFF, "chicken-off");
    ordinary_off.healthshot = healthshot::State::active_fixture();
    ordinary_off.spawn(2, 3, false);
    capture_test_life(&mut ordinary_off, 2);
    let task = PlayerTask {
        round: ordinary_off.controller.generation(),
        player: ordinary_off.players.identity(2).expect("spawn captures the current life"),
    };
    assert!(!ordinary_off.ordinary_chickens_enabled());
    assert_eq!(ordinary_off.chickens.base_health(task), Ok(100));
    assert!(ordinary_off.poll_chickens().is_empty());
    ordinary_off.queue_chicken_population();
    assert_eq!(ordinary_off.chickens.base_health(task), Ok(100));
    assert!(!ordinary_off.reject_healthshot_use(200, 124));

    TAKEOVER_HEALTHSHOT_WEAPON.store(-1, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(false, Ordering::Relaxed);
    TAKEOVER_PAWN.store(0, Ordering::Relaxed);
    unsafe { clear_takeover_imports() };
}

#[test]
fn chicken_purchase_refunds_same_identity_after_ordinary_opt_out_invalidates_delivery() {
    use funrounds_core::{NextMode, PlayerTask};
    use std::{cell::RefCell, sync::atomic::Ordering};

    const CONFIG: &str = r#"{
    "chicken": {
        "eating": {
            "enabled": true
        }
    },
    "modes": [
        {
            "id": "chicken-on",
            "enabled": true,
            "name": "Chicken on",
            "description": "Ordinary chickens are enabled"
        },
        {
            "id": "chicken-off",
            "enabled": true,
            "name": "Chicken off",
            "description": "Ordinary chickens are disabled",
            "rules": {
                "ordinary_chickens": false
            }
        }
    ]
}"#;

    let _imports = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    crate::test_support::init_plugify_int32_vectors();
    TAKEOVER_PAWN.store(200, Ordering::Relaxed);
    TAKEOVER_PLAYER_ALIVE.store(true, Ordering::Relaxed);
    TAKEOVER_CONTROLLER_HANDLE.store(102, Ordering::Relaxed);
    TAKEOVER_PAWN_CONTROLLER.store(102, Ordering::Relaxed);
    TAKEOVER_CASH.store(1_000, Ordering::Relaxed);
    unsafe { install_takeover_imports() };

    let mut runtime = running_chicken_runtime(CONFIG, "chicken-on");
    let task = PlayerTask {
        round: runtime.controller.generation(),
        player: runtime.players.identity(2).expect("connected test player"),
    };
    let player = crate::game::LivePlayer {
        slot: 2,
        controller_handle: 102,
        pawn_handle: 200,
    };
    runtime.ordinary_chickens.purchases.insert(2, task);
    let action = crate::runtime::EngineAction::Chicken(crate::runtime::chickens::Action::Purchase {
        task,
        player,
        price: crate::cash::PurchasePrice::cash_only(100),
        origin: plugify::Vec3 { x: 10.0, y: 20.0, z: 30.0 },
    });
    assert!(runtime.action_valid(&action));
    let runtime = RefCell::new(runtime);

    let result = crate::cash::purchase(
        player,
        crate::cash::PurchasePrice::cash_only(100),
        crate::cash::PurchaseItem::Chicken,
        || runtime.borrow().chicken_buyer_identity_current(task, player),
        || {
            let mut runtime = runtime.borrow_mut();
            runtime.controller.force_next(NextMode::Id("chicken-off".into())).unwrap();
            let next_round = runtime.controller.round_key(2);
            assert!(runtime.select_round(next_round, false, true));
            assert!(!runtime.action_valid(&action));
            assert!(runtime.chicken_buyer_identity_current(task, player));
            Err::<(), _>("普通鸡在模式切换后不可交付".into())
        },
    );

    assert_eq!(
        result,
        Err(crate::cash::PurchaseError::Delivery {
            detail: "普通鸡在模式切换后不可交付".into(),
            currency: crate::cash::Currency::Cash,
            refund: crate::cash::RefundStatus::Refunded
        })
    );
    assert_eq!(TAKEOVER_CASH.load(Ordering::Relaxed), 1_000);
    TAKEOVER_PLAYER_ALIVE.store(false, Ordering::Relaxed);
    TAKEOVER_PAWN.store(0, Ordering::Relaxed);
    unsafe { clear_takeover_imports() };
}
