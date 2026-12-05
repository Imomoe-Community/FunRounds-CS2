// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use crate::{commands::Command, effects::Effect};
use funrounds_core::{CombatLife, NextMode, PlayerCapabilities};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

#[test]
fn zero_speed_owns_wish_axes_including_air_strafe_not_native_velocity() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut rt, _imports) = composed_runtime(
        r#"{"modes":[{"id":"composed","name":"A","description":"A","enabled":true},
        {"id":"auto","name":"B","description":"B","enabled":true,"movement":{"autostrafe":true}}]}"#,
    );
    rt.controller.set_capabilities(funrounds_core::Capabilities {
        autostrafe: true,
        ..rt.controller.capabilities()
    });
    rt.controller.force_next(NextMode::Id("auto".into())).unwrap();
    let key = rt.controller.round_key(2);
    assert!(rt.controller.start_round(key, false, &mut rt.rng));
    assert!(rt.controller.freeze_end(key));
    rt.effects.clear();
    let player = LivePlayer::resolve(2).unwrap();
    let id = rt.players.identity(2).unwrap();
    let mode = rt.controller.current_mode().unwrap();
    let attributes = CombatLife::new(mode, 0., &mut rt.rng).attributes();
    let mut effect = Effect::capture(player, id, rt.controller.generation(), mode, attributes).unwrap();
    let draw = funrounds_core::MovementScale {
        speed: Some(0.0),
        gravity: None,
    };
    // No speed setter is installed: a zero draw must not write the pawn's native modifier.
    effect.set_movement_mutators(mode, draw, false).unwrap();
    assert_eq!(effect.personal_movement().speed, Some(0.0));
    assert_eq!(crate::s2sdk::GetClientSpeed(2), 1.0);
    rt.effects.insert(2, effect);
    add_composed_second(&mut rt);
    assert_eq!(rt.pose_motion_for(2, 200, 102), Some((false, true)));
    assert!(!rt.air_strafe_allowed(2, 200, 102));
    assert!(rt.air_strafe_allowed(5, 500, 105));
}

#[test]
fn movement_draws_follow_roles_grapples_and_disconnected_winners() {
    static SPEED: [AtomicU32; 8] = [const { AtomicU32::new(1.0f32.to_bits()) }; 8];
    static GRAVITY: [AtomicU32; 8] = [const { AtomicU32::new(1.0f32.to_bits()) }; 8];
    unsafe extern "C" fn speed(slot: i32) -> f32 {
        f32::from_bits(SPEED[slot as usize].load(Relaxed))
    }
    unsafe extern "C" fn gravity(slot: i32) -> f32 {
        f32::from_bits(GRAVITY[slot as usize].load(Relaxed))
    }
    unsafe extern "C" fn set_speed(slot: i32, value: f32) {
        SPEED[slot as usize].store(value.to_bits(), Relaxed);
    }
    unsafe extern "C" fn set_gravity(slot: i32, value: f32) {
        GRAVITY[slot as usize].store(value.to_bits(), Relaxed);
    }

    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    GAME_TIME_BITS.store(0.0f32.to_bits(), Relaxed);
    let (mut rt, _imports) = composed_runtime(
        r#"{
      "mutator_pools":{"s":["speed"],"g":["gravity"]},
      "modes":[{"id":"composed","name":"Move","description":"D","enabled":true,
        "mutators":{"all":{"pool":"s","speed":0.8},"solo":{"pool":"g","gravity":0}}},
        {"id":"other","name":"Other","description":"D","enabled":true}]}"#,
    );
    let _output = TestImportsGuard;
    install_output_imports();
    let _movement = unsafe {
        mock_imports! {
            s2sdk::__s2sdk_GetClientSpeed = speed; s2sdk::__s2sdk_SetClientSpeed = set_speed;
            s2sdk::__s2sdk_GetClientGravity = gravity; s2sdk::__s2sdk_SetClientGravity = set_gravity;
            s2sdk::__s2sdk_GetClientTeam = takeover_team; s2sdk::__s2sdk_GetClientButtons = use_test_buttons;
        }
    };
    rt.preferences = Some(crate::preferences::Preferences::test_empty());
    rt.effects.clear();
    rt.controller.force_next(NextMode::Id("composed".into())).unwrap();
    let key = rt.controller.round_key(101);
    assert!(rt.prepare_round(key, false));
    rt.round = Some(key);
    let round = rt.controller.generation();
    let player = LivePlayer::resolve(2).unwrap();
    let id = rt.players.identity(2).unwrap();
    let mode = rt.controller.current_mode().unwrap();
    let attributes = CombatLife::new(mode, 0.0, &mut rt.rng).attributes();
    rt.effects.insert(2, Effect::capture(player, id, round, mode, attributes).unwrap());
    take_outputs();
    let state = rt.prepare_mutators().unwrap().unwrap();
    rt.publish_mutators(state);
    assert!(rt.controller.freeze_end(key));
    assert_eq!(unsafe { (speed(2), gravity(2)) }, (0.8, 0.0));
    let draws = rt.mutator_status();
    assert!(draws.contains("speed=0.8") && draws.contains("gravity=0@slot2"), "{draws}");
    let lines = take_outputs();
    let for_slot = |slot, key| crate::i18n::plain_text(&rt.text(slot, key, &[]));
    assert!(
        lines
            .iter()
            .any(|l| l.slot == 2 && l.message.contains(&for_slot(2, "mutator.you.gravity"))),
        "{lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.slot == 5 && (l.message.contains("特殊效果") || l.message.contains("special effect"))),
        "{lines:?}"
    );
    assert!(
        !lines
            .iter()
            .any(|l| l.slot == 5 && l.message.contains(&for_slot(5, "mutator.you.gravity")))
    );
    assert!(lines.iter().any(|l| l.message.contains(&for_slot(l.slot, "mutator.all.speed"))));

    // A late arrival gets the same global draw without repeating its announcement.
    add_composed_second(&mut rt);
    rt.sync_movement_mutators(5);
    assert_eq!(unsafe { (speed(5), gravity(5)) }, (0.8, 1.0));
    let lines = take_outputs();
    let speed_notice = crate::i18n::plain_text(&rt.text(5, "mutator.all.speed", &[]));
    assert!(!lines.iter().any(|l| l.message.contains(&speed_notice)), "{lines:?}");
    // A role composes with both draws; the grapple temporarily owns gravity.
    let task = rt.combat_task(player).unwrap();
    rt.set_player_overlay(
        task,
        PlayerCapabilities {
            speed: Some(2.0),
            gravity: Some(2.0),
            ..Default::default()
        },
        0.,
    )
    .unwrap();
    assert_eq!(unsafe { (speed(2), gravity(2)) }, (1.8, 1.));
    let target = rt.effects.get_mut(&2).unwrap();
    target
        .acquire_temporary_movement(crate::effects::TemporaryMovementOwner::Grapple, 0.001)
        .unwrap();
    assert_eq!(unsafe { gravity(2) }, 0.001);
    rt.set_player_overlay(task, PlayerCapabilities::default(), 0.).unwrap();
    assert_eq!(unsafe { gravity(2) }, 0.001);
    rt.effects.get_mut(&2).unwrap().stop_temporary_movement(0).unwrap();
    assert_eq!(unsafe { gravity(2) }, 0.);
    // One native recovery tick between the draw and a late Boss grant is still our write.
    GAME_TIME_BITS.store(0.015625f32.to_bits(), Relaxed);
    SPEED[5].store(0.80625f32.to_bits(), Relaxed);
    let mode = rt.controller.current_mode().unwrap();
    let effect = rt.effects.get_mut(&5).unwrap();
    effect
        .set_overlay(
            mode,
            PlayerCapabilities {
                speed: Some(2.0),
                ..Default::default()
            },
            0.0,
            false,
        )
        .unwrap();
    assert_eq!(unsafe { speed(5) }, 1.8);
    effect.set_overlay(mode, PlayerCapabilities::default(), 0.1, false).unwrap();
    assert_eq!(unsafe { speed(5) }, 0.8);
    rt.forget_player(2);
    rt.refresh_classic(None);
    assert_eq!(rt.controller.current_mode().unwrap().id, "composed");
    assert_eq!(rt.controller.generation(), round);
    assert_eq!(rt.mutator_status(), draws);
    assert_eq!(unsafe { (speed(5), gravity(5)) }, (0.8, 1.0));
    assert!(rt.controller.capabilities().speed && rt.controller.capabilities().gravity);
    GAME_TIME_BITS.store(0.03125f32.to_bits(), Relaxed);
    SPEED[5].store(0.80625f32.to_bits(), Relaxed);
    rt.command(Command::Enable(false), -1).unwrap();
    assert_eq!(unsafe { speed(5) }, 1.0);
    rt.command(Command::Enable(true), -1).unwrap();
    rt.controller.force_next(NextMode::Random).unwrap();
    let mut next = Vec::new();
    for n in 102..105 {
        assert!(rt.controller.start_round(rt.controller.round_key(n), false, &mut rt.rng));
        next.push(rt.controller.current_mode().unwrap().id.clone());
    }
    assert!(next.iter().any(|id| id == "composed") && next.iter().any(|id| id == "other"));
}

#[test]
fn all_friction_uses_the_server_coefficient_and_announces_only_real_changes_without_a_pawn_write() {
    static FRICTION: AtomicU32 = AtomicU32::new(0);
    unsafe extern "C" fn find(name: &plugify::Str) -> u64 {
        if name.as_str() == "sv_friction" { 0 } else { u64::MAX }
    }
    unsafe extern "C" fn get(_: u64) -> plugify::Str {
        plugify::Str::from_str(&f32::from_bits(FRICTION.load(Relaxed)).to_string())
    }
    unsafe extern "C" fn set(_: u64, v: &plugify::Str, _: bool, _: bool) {
        FRICTION.store(v.as_str().parse::<f32>().unwrap().to_bits(), Relaxed);
    }
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for (before, key) in [(5.2_f32, Some("mutator.all.friction")), (1., None), (0.6, Some("mutator.all.friction"))] {
        let (mut rt, _imports) = composed_runtime(
            r#"{"mutator_pools":{"ice":["friction"]},"modes":[{"id":"composed","name":"Ice","description":"D","enabled":true,"mutators":{"all":{"pool":"ice","friction":1}}}]}"#,
        );
        let _output = TestImportsGuard;
        install_output_imports();
        let _io = unsafe {
            mock_imports! {
                s2sdk::__s2sdk_FindConVar=find;
                s2sdk::__s2sdk_GetConVarValue=get;
                s2sdk::__s2sdk_SetConVarValue=set;
            }
        };
        rt.preferences = Some(crate::preferences::Preferences::test_empty());
        rt.effects.clear();
        rt.faults = crate::fault::Faults::new(funrounds_core::Capabilities {
            friction: true,
            ..rt.controller.capabilities()
        });
        rt.publish_capabilities();
        FRICTION.store(before.to_bits(), Relaxed);
        let round = rt.controller.round_key(101);
        assert!(rt.prepare_round(round, false));
        rt.round = Some(round);
        take_outputs();
        let state = rt.prepare_mutators().unwrap().unwrap();
        rt.publish_mutators(state);
        assert!(rt.mutator_status().contains("mutators.all=[friction=1]"), "{}", rt.mutator_status());
        assert_eq!(f32::from_bits(FRICTION.load(Relaxed)), 1.0);
        let lines = take_outputs();
        if let Some(key) = key {
            let expected = crate::i18n::plain_text(&rt.text(2, key, &[]));
            assert!(lines.iter().any(|line| line.slot == 2 && line.message.contains(&expected)), "{lines:?}");
        } else {
            assert!(lines.is_empty(), "{lines:?}");
        }
        rt.command(Command::Enable(false), -1).unwrap();
        assert_eq!(f32::from_bits(FRICTION.load(Relaxed)), before);
    }
}
