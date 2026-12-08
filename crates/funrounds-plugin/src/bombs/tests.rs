// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use funrounds_core::v2::{Capabilities, RoundController};
use rand::SeedableRng;

fn bomb_settings(source: &str) -> BombSettingsV2 {
    funrounds_core::v2::Config::parse(&format!(
        r#"{{"schema_version":2,"modes":[{{"id":"test","enabled":true,"name":"Test","description":"Test","world":{{"bomb":{source}}}}}]}}"#
    ))
    .unwrap()
    .modes
    .remove(0)
    .world
    .bomb
    .unwrap()
}

fn quickdefuse_rng() -> rand::rngs::StdRng {
    rand::rngs::StdRng::seed_from_u64(7)
}

#[test]
fn legacy_dropped_c4_bounce_defaults_on_without_mode_bomb_settings() {
    assert!(should_bounce_dropped_c4(None, true));
    assert!(should_bounce_dropped_c4(Some(true), true));
    assert!(!should_bounce_dropped_c4(Some(false), true));
    assert!(!should_bounce_dropped_c4(None, false));
}

#[test]
fn c4_bounce_targets_only_valid_unowned_untracked_weapon_entities() {
    assert!(dropped_native_c4("weapon_c4", true, false, false));
    assert!(!dropped_native_c4("weapon_c4", false, false, false));
    assert!(!dropped_native_c4("weapon_c4", true, true, false));
    assert!(!dropped_native_c4("chicken", true, false, false));
    assert!(!dropped_native_c4("planted_c4", true, false, false));
}

#[test]
fn model_scale_candidate_is_limited_to_a_natural_native_plant_and_consumed_once() {
    assert_eq!(native_model_scale_candidate(BombKind::Native, 123), Some(123));
    assert_eq!(native_model_scale_candidate(BombKind::Carry, 124), None);
    assert_eq!(native_model_scale_candidate(BombKind::Chicken, 125), None);

    let mut bombs = Bombs {
        newly_planted_native_scale: VecDeque::from([123]),
        ..Bombs::default()
    };
    assert_eq!(bombs.take_native_model_scale_candidate(), Some(123));
    assert_eq!(bombs.take_native_model_scale_candidate(), None);
    bombs.newly_planted_native_scale.push_back(126);
    bombs.begin_round_prestart_cleanup();
    assert_eq!(bombs.take_native_model_scale_candidate(), None);
}

#[test]
fn native_bomb_cleanup_returns_its_exact_handle_for_scale_restore() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _imports = install_bomb_update_imports();
    let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
    for round_end in [false, true] {
        let handle = 0x12340042;
        let mut bombs = Bombs {
            planted: BTreeMap::from([(
                handle,
                Planted {
                    handle,
                    round,
                    planted_tick: 0,
                    kind: BombKind::Native,
                    mobile_blast: Some(BombMobileBlastSettings::default()),
                    chicken_scale: None,
                    planter: None,
                    planter_slot: -1,
                    planting_side: Some(PlantingSide::Terrorist),
                    chicken: None,
                    proxy: None,
                    placement: None,
                    spawn_pending: false,
                    placement_pending: false,
                    cleanup: CleanupState::Ready,
                    quick_bomb: None,
                    instant_carrier_drop: false,
                    applied_fuse: None,
                },
            )]),
            ..Bombs::default()
        };

        if round_end {
            bombs.cleanup_after_round_end(next_round_generation(round)).unwrap();
        } else {
            bombs.cleanup().unwrap();
        }
        assert_eq!(bombs.take_native_model_scale_restores(), vec![handle]);
        assert!(bombs.take_native_model_scale_restores().is_empty());
    }
}

#[test]
fn ownerless_tracked_carry_proxy_is_not_mistaken_for_an_ordinary_dropped_c4() {
    let (mut bombs, _) = pending_helper(BombKind::Carry);
    let proxy = 0x30042;
    let planted = bombs.planted.values_mut().next().unwrap();
    planted.proxy = Some(proxy);
    planted.spawn_pending = false;
    planted.placement = Some(CarryPlacement {
        player: None,
        pose: CarryPose::World,
    });

    assert!(bombs.is_tracked_carry_proxy(proxy));
    assert!(!dropped_native_c4("weapon_c4", true, false, bombs.is_tracked_carry_proxy(proxy)));

    bombs.planted.clear();
    bombs.queue(ActionKind::RemoveEntity { handle: proxy });
    assert!(bombs.is_tracked_carry_proxy(proxy));
    assert!(!dropped_native_c4("weapon_c4", true, false, bombs.is_tracked_carry_proxy(proxy)));
}

fn pending_helper(kind: BombKind) -> (Bombs, Action) {
    let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
    let bomb = 0x11223344;
    let mut bombs = Bombs {
        planted: BTreeMap::from([(
            bomb,
            Planted {
                handle: bomb,
                round,
                planted_tick: 0,
                kind,
                mobile_blast: Some(BombMobileBlastSettings::default()),
                chicken_scale: None,
                planter: None,
                planter_slot: -1,
                planting_side: None,
                chicken: None,
                proxy: None,
                placement: None,
                spawn_pending: true,
                placement_pending: false,
                cleanup: CleanupState::Ready,
                quick_bomb: None,
                instant_carrier_drop: false,
                applied_fuse: None,
            },
        )]),
        ..Bombs::default()
    };
    let action = match kind {
        BombKind::Chicken => ActionKind::SpawnChicken { round, bomb },
        BombKind::Carry => {
            let mut players = PlayerTracker::default();
            players.connect(1);
            let player = players.spawn(1, 1, 0x1100).unwrap();
            ActionKind::SpawnProxy {
                round,
                bomb,
                carrier: PlayerTask { player, round },
            }
        }
        _ => unreachable!(),
    };
    bombs.queue(action);
    let action = bombs.take_actions().pop().unwrap();
    (bombs, action)
}

#[test]
fn prestart_removal_readiness_rejects_unconfirmed_cleanup() {
    let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
    let bomb = 0x11223344;
    let chicken = 0x22334455;
    let mut bombs = Bombs {
        planted: BTreeMap::from([(
            bomb,
            Planted {
                handle: bomb,
                round,
                planted_tick: 0,
                kind: BombKind::Chicken,
                mobile_blast: Some(BombMobileBlastSettings::default()),
                chicken_scale: None,
                planter: None,
                planter_slot: -1,
                planting_side: None,
                chicken: Some(chicken),
                proxy: None,
                placement: None,
                spawn_pending: false,
                placement_pending: false,
                cleanup: CleanupState::Ready,
                quick_bomb: None,
                instant_carrier_drop: false,
                applied_fuse: None,
            },
        )]),
        ..Bombs::default()
    };
    bombs.begin_round_prestart_cleanup();
    bombs.queue(ActionKind::Cleanup {
        round,
        bomb,
        chicken: Some(chicken),
        proxy: None,
    });
    let cleanup = bombs.take_actions().pop().unwrap();
    let error = Fault::round("helper removal was not confirmed");
    assert_eq!(bombs.action_finished(cleanup, Err(error.clone()), true), Err(error));
    bombs.finish_round_prestart_cleanup();

    assert!(!bombs.prestart_removals_ready());
    assert!(!bombs.is_clean());
}

fn next_round_generation(round: RoundGeneration) -> RoundGeneration {
    let mut controller = RoundController::new(None, Capabilities::default()).unwrap();
    assert_eq!(controller.generation(), round);
    controller.reset();
    controller.generation()
}

#[test]
fn partial_chicken_and_proxy_failures_keep_the_bomb_relationship_through_cleanup_retry() {
    for (kind, mechanism) in [(BombKind::Chicken, Mechanism::ChickenBomb), (BombKind::Carry, Mechanism::CarryBomb)] {
        let (mut bombs, spawn) = pending_helper(kind);
        let helper = 0x81002030u32 as i32;
        let fault = Fault::mechanism(mechanism, "helper setup failed after creation");
        assert_eq!(
            bombs.action_finished(
                spawn,
                Ok(ActionResult::CreationFailed {
                    created: Some(helper),
                    error: fault.clone(),
                }),
                true
            ),
            Err(fault)
        );
        let cleanup = bombs.take_actions().pop().unwrap();
        assert!(matches!(cleanup.kind, ActionKind::Cleanup { bomb: 0x11223344, .. }));
        let planted = bombs.planted.values().next().unwrap().clone();
        assert_eq!(planted.chicken.or(planted.proxy), Some(helper));
        bombs.planted.remove(&planted.handle);
        bombs.retire_bomb(Planted {
            cleanup: CleanupState::Queued,
            ..planted
        });
        let restore = Fault::round("parent release failed");
        let error = bombs.action_finished(cleanup, Err(restore.clone()), true).unwrap_err();
        assert_eq!(error, restore);
        let caps = Capabilities {
            bomb_tracking: true,
            equipment: true,
            ..Capabilities::default()
        };
        let mut faults = crate::fault::Faults::new(caps);
        assert!(faults.record(&error));
        assert_eq!(faults.recovery, crate::fault::Recovery::Recovering);
        assert!(!faults.finish_cleanup(bombs.is_clean()));
        let retry = bombs.take_actions().pop().unwrap();
        assert_ne!(cleanup.id, retry.id);
        assert_eq!(cleanup.kind, retry.kind);
        bombs.action_finished(cleanup, Ok(ActionResult::Cleaned(Vec::new())), true).unwrap();
        assert_eq!(
            bombs.retiring_bombs[&planted.handle]
                .chicken
                .or(bombs.retiring_bombs[&planted.handle].proxy),
            Some(helper)
        );
        assert!(bombs.pending_actions.contains_key(&retry.id));
        bombs.action_finished(retry, Ok(ActionResult::Cleaned(Vec::new())), true).unwrap();
        assert!(faults.finish_cleanup(bombs.is_clean()));
        assert_eq!(faults.recovery, crate::fault::Recovery::Ready);
        assert_eq!(faults.capabilities(), caps);
    }
}

#[test]
fn cleanup_waits_for_an_in_flight_creation_and_treats_its_late_error_as_cancellation() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut bombs, spawn) = pending_helper(BombKind::Chicken);
    bombs.cleanup().unwrap();
    assert!(bombs.take_actions().is_empty());
    assert!(!bombs.is_clean());
    bombs
        .action_finished(
            spawn,
            Ok(ActionResult::CreationFailed {
                created: Some(1024),
                error: Fault::mechanism(Mechanism::ChickenBomb, "old round result"),
            }),
            false,
        )
        .unwrap();
    let cleanup = bombs.take_actions().pop().unwrap();
    assert!(matches!(cleanup.kind, ActionKind::Cleanup { chicken: Some(1024), .. }));
    bombs.action_finished(spawn, Ok(ActionResult::Chicken(2048)), true).unwrap();
    assert_eq!(bombs.retiring_bombs.values().next().unwrap().chicken, Some(1024));
    bombs.action_finished(cleanup, Ok(ActionResult::Cleaned(Vec::new())), true).unwrap();
    assert!(bombs.is_clean());
}

#[test]
fn cancelled_current_bomb_creation_preserves_global_failures_with_or_without_partial_entities() {
    for created in [None, Some(1024)] {
        let (mut bombs, spawn) = pending_helper(BombKind::Carry);
        bombs.cleanup().unwrap();
        let error = Fault::global("unknown ownership during cancelled native call");
        let fault = bombs
            .action_finished(
                spawn,
                Ok(ActionResult::CreationFailed {
                    created,
                    error: error.clone(),
                }),
                false,
            )
            .err()
            .unwrap();
        assert_eq!(fault, error);
        let mut faults = crate::fault::Faults::new(Capabilities::default());
        faults.record(&fault);
        assert_eq!(faults.recovery, crate::fault::Recovery::Stopped);
        if let Some(handle) = created {
            assert_eq!(bombs.retiring_bombs.values().next().unwrap().proxy, Some(handle));
            assert!(!bombs.is_clean());
        }
    }
}

#[test]
fn old_map_partial_creations_and_explosions_cannot_claim_reused_handles() {
    let (mut bombs, spawn) = pending_helper(BombKind::Carry);
    let explosion = Explosion {
        bomb: 0x11223344,
        map_epoch: bombs.map_epoch,
        round: bombs.planted.values().next().unwrap().round,
        position: ZERO,
        blast: BombMobileBlastSettings::default(),
    };
    bombs.active_explosion = Some(explosion.bomb);
    bombs.discard_map_state().unwrap();
    bombs
        .action_finished(
            spawn,
            Ok(ActionResult::CreationFailed {
                created: Some(1024),
                error: Fault::global("old map result"),
            }),
            true,
        )
        .unwrap();
    assert!(!bombs.finish_explosion(explosion, 1024, true));
    assert!(bombs.is_clean());
}

#[test]
fn moving_explosion_runs_once_and_suppresses_only_its_exact_native_c4() {
    let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
    let explosion = Explosion {
        bomb: 0x12340042,
        map_epoch: 0,
        round,
        position: ZERO,
        blast: BombMobileBlastSettings::default(),
    };
    let mut bombs = Bombs::default();
    bombs.remember_explosion(explosion);
    bombs.remember_explosion(Explosion {
        position: Vec3 { x: 99.0, ..ZERO },
        ..explosion
    });
    assert_eq!(bombs.pending_explosion.front().unwrap().position.x, 0.0);
    assert!(bombs.blocks_native_explosion(explosion.bomb));
    assert!(!bombs.blocks_native_explosion(0x22340042));
    bombs.active_explosion = Some(explosion.bomb);
    assert!(!bombs.blocks_native_explosion(explosion.bomb));
    bombs.active_explosion = None;
    bombs.pending_explosion.clear();
    bombs.remember_explosion(explosion);
    assert!(bombs.pending_explosion.is_empty());
    assert!(bombs.blocks_native_explosion(explosion.bomb));
    bombs.discard_map_state().unwrap();
    assert!(!bombs.blocks_native_explosion(explosion.bomb));
    assert!(bombs.is_clean());
}

#[test]
fn active_moving_explosion_survives_round_end_display_until_temporary_is_retired() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    let _imports = install_bomb_update_imports();
    let _valid = all_fixture_handles_valid();

    let previous_round = RoundController::new(None, Capabilities::default()).unwrap().generation();
    let display_round = next_round_generation(previous_round);
    let bomb_handle = 0x12340042;
    let temporary = 0x12340050;
    let explosion = Explosion {
        bomb: bomb_handle,
        map_epoch: 0,
        round: previous_round,
        position: ZERO,
        blast: BombMobileBlastSettings::default(),
    };
    let planted = Planted {
        handle: bomb_handle,
        round: previous_round,
        planted_tick: 0,
        kind: BombKind::Carry,
        mobile_blast: Some(BombMobileBlastSettings::default()),
        chicken_scale: None,
        planter: None,
        planter_slot: -1,
        planting_side: None,
        chicken: None,
        proxy: Some(0x12340045),
        placement: None,
        spawn_pending: false,
        placement_pending: false,
        cleanup: CleanupState::Ready,
        quick_bomb: None,
        instant_carrier_drop: false,
        applied_fuse: None,
    };
    let mut bombs = Bombs {
        planted: BTreeMap::from([(planted.handle, planted)]),
        active_explosion: Some(bomb_handle),
        exploded: HashSet::from([bomb_handle]),
        suppressed_explosions: HashSet::from([bomb_handle]),
        ..Bombs::default()
    };

    bombs.cleanup_after_round_end(display_round).unwrap();

    assert!(!bombs.blocks_native_explosion(bomb_handle));
    assert!(bombs.finish_explosion(explosion, temporary, true));
    assert!(bombs.retiring.contains(&temporary));
    assert!(bombs.active_explosion.is_none());
    assert!(bombs.blocks_native_explosion(bomb_handle));
}

#[test]
fn moving_explosion_does_not_cross_round_generations() {
    let mut controller = RoundController::new(None, Capabilities::default()).unwrap();
    let old_round = controller.generation();
    controller.set_enabled(false);
    let mut bombs = Bombs::default();
    bombs.remember_explosion(Explosion {
        bomb: 0x12340042,
        map_epoch: 0,
        round: old_round,
        position: ZERO,
        blast: BombMobileBlastSettings::default(),
    });
    assert!(bombs.take_explosion(controller.generation()).is_none());
    assert!(bombs.active_explosion.is_none());
    assert!(!bombs.blocks_native_explosion(0x12340042));

    // Cleanup before round_end also releases suppression for any pending replay.
    let mut active = Bombs::default();
    active.remember_explosion(Explosion {
        bomb: 0x12340042,
        map_epoch: 0,
        round: old_round,
        position: ZERO,
        blast: BombMobileBlastSettings::default(),
    });
    assert!(active.blocks_native_explosion(0x12340042));
    active.cleanup_active(false).unwrap();
    assert!(!active.blocks_native_explosion(0x12340042));
}

struct PlantImports {
    first: Option<s2sdk::_GetFirstActiveEntity>,
    valid: Option<s2sdk::_IsValidEntHandle>,
    active: Option<s2sdk::_GetClientActiveWeapon>,
    tick: Option<s2sdk::_GetGameTickCount>,
}

impl Drop for PlantImports {
    fn drop(&mut self) {
        unsafe {
            s2sdk::__s2sdk_GetFirstActiveEntity = self.first;
            s2sdk::__s2sdk_IsValidEntHandle = self.valid;
            s2sdk::__s2sdk_GetClientActiveWeapon = self.active;
            s2sdk::__s2sdk_GetGameTickCount = self.tick;
        }
    }
}

fn all_fixture_handles_valid() -> PlantImports {
    unsafe {
        let imports = PlantImports {
            first: s2sdk::__s2sdk_GetFirstActiveEntity,
            valid: s2sdk::__s2sdk_IsValidEntHandle,
            active: s2sdk::__s2sdk_GetClientActiveWeapon,
            tick: s2sdk::__s2sdk_GetGameTickCount,
        };
        s2sdk::__s2sdk_IsValidEntHandle = Some(plant_handle_valid);
        imports
    }
}

unsafe extern "C" fn no_entity() -> i32 {
    -1
}

unsafe extern "C" fn plant_handle_valid(handle: i32) -> bool {
    handle != -1
}

unsafe extern "C" fn no_active_weapon(_slot: i32) -> i32 {
    -1
}

unsafe extern "C" fn plant_tick() -> i32 {
    10
}

#[test]
fn plant_snapshot_survives_missing_takeover_identity_and_missing_active_c4() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _imports = unsafe {
        let previous = PlantImports {
            first: s2sdk::__s2sdk_GetFirstActiveEntity,
            valid: s2sdk::__s2sdk_IsValidEntHandle,
            active: s2sdk::__s2sdk_GetClientActiveWeapon,
            tick: s2sdk::__s2sdk_GetGameTickCount,
        };
        s2sdk::__s2sdk_GetFirstActiveEntity = Some(no_entity);
        s2sdk::__s2sdk_IsValidEntHandle = Some(plant_handle_valid);
        s2sdk::__s2sdk_GetClientActiveWeapon = Some(no_active_weapon);
        s2sdk::__s2sdk_GetGameTickCount = Some(plant_tick);
        previous
    };
    let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
    let mut players = PlayerTracker::default();
    players.connect(1);
    let dead = players.spawn(1, 1, 0x10042).unwrap();
    players.death(1);
    let mut bombs = Bombs::default();
    let mut rng = quickdefuse_rng();
    bombs.begin_plant(round, 1, None).unwrap();
    assert!(bombs.planting[&1].arming_tick.is_none());
    assert!(bombs.planting[&1].task.is_none());
    bombs.planted(plant_completion(round, None, 2, BombKind::Native), &mut rng).unwrap();
    let pending = bombs.pending_plants[0].clone();
    assert_eq!(pending.round, round);
    assert_eq!(pending.tick, 10);
    assert_eq!(pending.planting_side, Some(PlantingSide::Terrorist));
    assert!(pending.wire.is_some());
    assert_eq!(bombs.wire_policy(round, 0x20042), WirePolicy::Unknown);

    // Losing/consuming the weapon must not lose the authoritative installation either.
    let task = PlayerTask { round, player: dead };
    bombs.begin_plant(round, 1, Some(task)).unwrap();
    assert!(bombs.planting[&1].arming_tick.is_none());
    assert!(bombs.planting[&1].weapon.is_none());
    let replacement = players.spawn(1, 2, 0x30042).unwrap();
    bombs
        .planted(
            plant_completion(round, Some(PlayerTask { round, player: replacement }), 3, BombKind::Native),
            &mut rng,
        )
        .unwrap();
    assert_eq!(bombs.pending_plants[1].planter, Some(task));
    assert_eq!(bombs.pending_plants[1].planting_side, Some(PlantingSide::CounterTerrorist));
    assert!(!players.validates(task, round, replacement.pawn_handle));

    bombs.begin_plant(round, 1, None).unwrap();
    bombs.abort_plant(1).unwrap();
    assert!(!bombs.planting.contains_key(&1));
    assert_eq!(bombs.pending_plants.len(), 2);
    bombs.discard_map_state().unwrap();
    assert!(bombs.pending_plants.is_empty());
    assert!(bombs.known_round.is_none());
}

fn plant_completion(round: RoundGeneration, task: Option<PlayerTask>, team: i32, kind: BombKind) -> PlantCompletion {
    PlantCompletion {
        slot: task.map_or(1, |task| task.player.slot),
        round,
        task,
        origin: None,
        event_handle: None,
        team,
        tick: 10,
        kind,
        chicken_scale: None,
    }
}

#[test]
fn planting_side_is_captured_once_and_survives_takeover_or_disconnect() {
    let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
    let mut players = PlayerTracker::default();
    players.connect(1);
    players.connect(2);
    let planter = players.spawn(1, 1, 0x10042).unwrap();
    let bot = players.spawn(2, 1, 0x20042).unwrap();
    let planter_task = PlayerTask { round, player: planter };
    let captured_side = PlantingSide::from_team(3).unwrap();
    let bombs = Bombs {
        planted: BTreeMap::from([(
            0x30042,
            Planted {
                handle: 0x30042,
                round,
                planted_tick: 0,
                kind: BombKind::Native,
                mobile_blast: Some(BombMobileBlastSettings::default()),
                chicken_scale: None,
                planter: Some(planter_task),
                planter_slot: 1,
                planting_side: Some(captured_side),
                chicken: None,
                proxy: None,
                placement: None,
                spawn_pending: false,
                placement_pending: false,
                cleanup: CleanupState::Ready,
                quick_bomb: None,
                instant_carrier_drop: false,
                applied_fuse: None,
            },
        )]),
        ..Bombs::default()
    };

    let takeover = players.connection_identity(1).unwrap();
    players.takeover(takeover, bot.pawn_handle).unwrap();
    assert_eq!(bombs.wire_policy(round, 0x30042), WirePolicy::Allowed);
    players.disconnect(1);
    assert_eq!(bombs.wire_policy(round, 0x30042), WirePolicy::Allowed);

    assert_eq!(bombs.wire_policy(round, 0x30043), WirePolicy::Untracked);
    let mut other_round = RoundController::new(None, Capabilities::default()).unwrap();
    other_round.reset();
    assert_eq!(bombs.wire_policy(other_round.generation(), 0x30042), WirePolicy::Untracked);
}

#[test]
fn planting_side_classification_and_unknown_wire_policy_are_explicit() {
    assert_eq!(PlantingSide::from_team(2), Some(PlantingSide::Terrorist));
    assert_eq!(PlantingSide::from_team(3), Some(PlantingSide::CounterTerrorist));
    for unknown_team in [0, 1, 4, -1] {
        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let mut bombs = Bombs::default();
        let mut rng = quickdefuse_rng();
        assert!(
            bombs
                .planted(plant_completion(round, None, unknown_team, BombKind::Native), &mut rng)
                .is_err()
        );
        assert_eq!(bombs.pending_plants[0].planting_side, None);
    }

    let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
    let bombs = Bombs {
        planted: BTreeMap::from([(
            0x30042,
            Planted {
                handle: 0x30042,
                round,
                planted_tick: 0,
                kind: BombKind::Native,
                mobile_blast: Some(BombMobileBlastSettings::default()),
                chicken_scale: None,
                planter: None,
                planter_slot: -1,
                planting_side: None,
                chicken: None,
                proxy: None,
                placement: None,
                spawn_pending: false,
                placement_pending: false,
                cleanup: CleanupState::Ready,
                quick_bomb: None,
                instant_carrier_drop: false,
                applied_fuse: None,
            },
        )]),
        ..Bombs::default()
    };
    assert_eq!(bombs.wire_policy(round, 0x30042), WirePolicy::Unknown);

    let terrorist_bomb = Bombs {
        planted: BTreeMap::from([(
            0x30043,
            Planted {
                handle: 0x30043,
                round,
                planted_tick: 0,
                kind: BombKind::Native,
                mobile_blast: Some(BombMobileBlastSettings::default()),
                chicken_scale: None,
                planter: None,
                planter_slot: -1,
                planting_side: PlantingSide::from_team(2),
                chicken: None,
                proxy: None,
                placement: None,
                spawn_pending: false,
                placement_pending: false,
                cleanup: CleanupState::Ready,
                quick_bomb: None,
                instant_carrier_drop: false,
                applied_fuse: None,
            },
        )]),
        ..Bombs::default()
    };
    assert_eq!(terrorist_bomb.wire_policy(round, 0x30043), WirePolicy::Allowed);
}

#[test]
fn quickdefuse_plant_selection_is_planter_scoped_and_closes_at_completion() {
    let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
    let mut players = PlayerTracker::default();
    players.connect(1);
    players.connect(2);
    let planter = PlayerTask {
        round,
        player: players.spawn(1, 1, 0x10042).unwrap(),
    };
    let other = PlayerTask {
        round,
        player: players.spawn(2, 1, 0x20042).unwrap(),
    };
    let mut bombs = Bombs::default();
    bombs.planting.insert(
        1,
        Planting {
            task: Some(planter),
            wire_open: true,
            ..Planting::default()
        },
    );
    assert!(bombs.select_plant_wire(round, other, WireColor::Blue).is_err());
    bombs.select_plant_wire(round, planter, WireColor::Red).unwrap();
    assert!(bombs.select_plant_wire(round, planter, WireColor::Green).is_err());
    bombs
        .planted(plant_completion(round, Some(planter), 2, BombKind::Native), &mut quickdefuse_rng())
        .unwrap();
    assert!(bombs.select_plant_wire(round, planter, WireColor::Blue).is_err());
    assert_eq!(bombs.pending_plants[0].wire, Some(WireColor::Red));

    let colors = (0..4u8).map(WireColor::from_index).collect::<Vec<_>>();
    assert_eq!(colors, [WireColor::Blue, WireColor::Yellow, WireColor::Red, WireColor::Green]);
}

#[test]
fn quickdefuse_wrong_wire_always_explodes_and_correct_no_kit_is_exactly_half() {
    for color in [WireColor::Blue, WireColor::Yellow, WireColor::Red, WireColor::Green] {
        let different = WireColor::from_index((0..4u8).find(|index| WireColor::from_index(*index) != color).unwrap());
        assert_eq!(quick_cut_outcome(color, different, true, true), QuickCutOutcome::Exploded);
        assert_eq!(quick_cut_outcome(color, different, false, true), QuickCutOutcome::Exploded);
        assert_eq!(quick_cut_outcome(color, color, true, false), QuickCutOutcome::Defused);
        assert_eq!(quick_cut_outcome(color, color, false, false), QuickCutOutcome::Exploded);
        assert_eq!(quick_cut_outcome(color, color, false, true), QuickCutOutcome::Defused);
    }
    assert_eq!(quick_cut_deadline(QuickCutOutcome::Defused), ("m_flDefuseCountDown", 1.0));
    assert_eq!(quick_cut_deadline(QuickCutOutcome::Exploded), ("m_flC4Blow", 1.0));
}

#[test]
fn missing_timing_configuration_never_produces_plant_or_defuse_overrides() {
    let settings = bomb_settings(r#"{"kind":"native"}"#);
    assert_eq!(plant_timing(None, 100.0), None);
    assert_eq!(defuse_duration(None, false), None);
    assert_eq!(defuse_duration(None, true), None);
    assert_eq!(
        plant_timing(Some(&settings), 100.0),
        Some(PlantTiming {
            timer_length: 45.0,
            blow_time: 145.0
        })
    );
    assert_eq!(defuse_duration(Some(&settings), false), Some(10.0));
    assert_eq!(defuse_duration(Some(&settings), true), Some(5.0));
}

#[test]
fn random_plant_duration_survives_abort_and_respawn_but_not_reconnect_or_next_round() {
    use rand::{SeedableRng, rngs::StdRng};

    let mut rounds = RoundController::new(None, Capabilities::default()).unwrap();
    let round = rounds.generation();
    let mut players = PlayerTracker::default();
    let mut bombs = Bombs::default();
    let mut rng = StdRng::seed_from_u64(45);
    let mut expected = StdRng::seed_from_u64(45);
    let random = DrawValue::Range(funrounds_core::v2::DrawRange {
        min: 2.0,
        max: 4.0,
        integer: false,
    });
    for slot in [1, 2] {
        assert!(players.connect(slot));
    }
    bombs.seed_random_plant_times(
        round,
        &random,
        [1, 2].into_iter().filter_map(|slot| players.connection_identity(slot)),
        &mut rng,
    );
    let first = random.sample(&mut expected);
    let second = random.sample(&mut expected);
    let a = PlayerTask {
        round,
        player: players.spawn(1, 1, 0x30014).unwrap(),
    };
    let b = PlayerTask {
        round,
        player: players.spawn(2, 1, 0x30015).unwrap(),
    };
    assert_eq!(bombs.plant_duration(&random, a, &players, &mut rng), first);
    assert_eq!(bombs.plant_duration(&random, b, &players, &mut rng), second);
    bombs.abort_plant(1).unwrap();
    assert_eq!(bombs.plant_duration(&random, a, &players, &mut rng), first);
    assert!(players.death(1));
    let a = PlayerTask {
        round,
        player: players.spawn(1, 2, 0x40014).unwrap(),
    };
    assert_eq!(bombs.plant_duration(&random, a, &players, &mut rng), first);
    assert!(players.disconnect(1));
    assert!(players.connect(1));
    let a = PlayerTask {
        round,
        player: players.spawn(1, 3, 0x50014).unwrap(),
    };
    assert_eq!(bombs.plant_duration(&random, a, &players, &mut rng), random.sample(&mut expected));
    rounds.reset();
    let next = PlayerTask {
        round: rounds.generation(),
        ..a
    };
    let fixed = DrawValue::Fixed(0.0);
    assert_eq!(bombs.plant_duration(&fixed, next, &players, &mut rng), 0.0);
    assert_eq!(bombs.plant_duration(&random, next, &players, &mut rng), random.sample(&mut expected));
    assert_eq!(
        rng.next_u64(),
        expected.next_u64(),
        "retries and fixed durations must not consume random draws"
    );
}

const UPDATE_TEST_BOMB: i32 = 0x30042;
static UPDATE_TEST_SCHEMA: std::sync::Mutex<Vec<(String, String, i64)>> = std::sync::Mutex::new(Vec::new());
static UPDATE_TEST_WRITES: std::sync::Mutex<Vec<(String, String, i64)>> = std::sync::Mutex::new(Vec::new());

struct BombUpdateImports {
    first: Option<s2sdk::_GetFirstActiveEntity>,
    next: Option<s2sdk::_GetNextActiveEntity>,
    valid: Option<s2sdk::_IsValidEntHandle>,
    classname: Option<s2sdk::_GetEntityClassname>,
    to_pointer: Option<s2sdk::_EntHandleToEntPointer>,
    to_handle: Option<s2sdk::_EntPointerToEntHandle>,
    get_schema: Option<s2sdk::_GetEntSchema2>,
    set_schema: Option<s2sdk::_SetEntSchema2>,
    tick: Option<s2sdk::_GetGameTickCount>,
    time: Option<s2sdk::_GetGameTime>,
    get_float: Option<s2sdk::_GetEntSchemaFloat2>,
    set_float: Option<s2sdk::_SetEntSchemaFloat2>,
    print: Option<s2sdk::_PrintToServer>,
}

impl Drop for BombUpdateImports {
    fn drop(&mut self) {
        unsafe {
            s2sdk::__s2sdk_GetFirstActiveEntity = self.first;
            s2sdk::__s2sdk_GetNextActiveEntity = self.next;
            s2sdk::__s2sdk_IsValidEntHandle = self.valid;
            s2sdk::__s2sdk_GetEntityClassname = self.classname;
            s2sdk::__s2sdk_EntHandleToEntPointer = self.to_pointer;
            s2sdk::__s2sdk_EntPointerToEntHandle = self.to_handle;
            s2sdk::__s2sdk_GetEntSchema2 = self.get_schema;
            s2sdk::__s2sdk_SetEntSchema2 = self.set_schema;
            s2sdk::__s2sdk_GetGameTickCount = self.tick;
            s2sdk::__s2sdk_GetGameTime = self.time;
            s2sdk::__s2sdk_GetEntSchemaFloat2 = self.get_float;
            s2sdk::__s2sdk_SetEntSchemaFloat2 = self.set_float;
            s2sdk::__s2sdk_PrintToServer = self.print;
        }
    }
}

fn install_bomb_update_imports() -> BombUpdateImports {
    unsafe {
        let previous = BombUpdateImports {
            first: s2sdk::__s2sdk_GetFirstActiveEntity,
            next: s2sdk::__s2sdk_GetNextActiveEntity,
            valid: s2sdk::__s2sdk_IsValidEntHandle,
            classname: s2sdk::__s2sdk_GetEntityClassname,
            to_pointer: s2sdk::__s2sdk_EntHandleToEntPointer,
            to_handle: s2sdk::__s2sdk_EntPointerToEntHandle,
            get_schema: s2sdk::__s2sdk_GetEntSchema2,
            set_schema: s2sdk::__s2sdk_SetEntSchema2,
            tick: s2sdk::__s2sdk_GetGameTickCount,
            time: s2sdk::__s2sdk_GetGameTime,
            get_float: s2sdk::__s2sdk_GetEntSchemaFloat2,
            set_float: s2sdk::__s2sdk_SetEntSchemaFloat2,
            print: s2sdk::__s2sdk_PrintToServer,
        };
        s2sdk::__s2sdk_GetFirstActiveEntity = Some(update_test_first);
        s2sdk::__s2sdk_GetNextActiveEntity = Some(update_test_next);
        s2sdk::__s2sdk_IsValidEntHandle = Some(update_test_valid);
        s2sdk::__s2sdk_GetEntityClassname = Some(update_test_classname);
        s2sdk::__s2sdk_EntHandleToEntPointer = Some(update_test_to_pointer);
        s2sdk::__s2sdk_EntPointerToEntHandle = Some(update_test_to_handle);
        s2sdk::__s2sdk_GetEntSchema2 = Some(update_test_get_schema);
        s2sdk::__s2sdk_SetEntSchema2 = Some(update_test_set_schema);
        s2sdk::__s2sdk_GetGameTickCount = Some(update_test_tick);
        s2sdk::__s2sdk_GetGameTime = Some(update_test_time);
        s2sdk::__s2sdk_GetEntSchemaFloat2 = Some(update_test_get_float);
        s2sdk::__s2sdk_SetEntSchemaFloat2 = Some(update_test_set_float);
        s2sdk::__s2sdk_PrintToServer = Some(update_test_print);

        previous
    }
}

unsafe extern "C" fn update_test_first() -> i32 {
    UPDATE_TEST_BOMB
}

unsafe extern "C" fn update_test_next(_handle: i32) -> i32 {
    -1
}

unsafe extern "C" fn update_test_valid(handle: i32) -> bool {
    handle == UPDATE_TEST_BOMB
}

unsafe extern "C" fn update_test_classname(_handle: i32) -> Str {
    Str::from_str("planted_c4")
}

unsafe extern "C" fn update_test_to_pointer(handle: i32) -> usize {
    handle as usize
}

unsafe extern "C" fn update_test_to_handle(pointer: usize) -> i32 {
    pointer as i32
}

unsafe extern "C" fn update_test_get_schema(_entity: usize, class: &Str, field: &Str, _element: i32) -> i64 {
    UPDATE_TEST_SCHEMA
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|(stored_class, stored_field, _)| stored_class == class.as_str() && stored_field == field.as_str())
        .map(|(_, _, value)| *value)
        .unwrap_or_else(|| if field.as_str() == "m_bBombTicking" { 1 } else { 0 })
}

unsafe extern "C" fn update_test_set_schema(_entity: usize, class: &Str, field: &Str, value: i64, _change_state: bool, _element: i32) {
    let class = class.as_str().to_owned();
    let field = field.as_str().to_owned();
    UPDATE_TEST_WRITES.lock().unwrap().push((class.clone(), field.clone(), value));
    let mut schema = UPDATE_TEST_SCHEMA.lock().unwrap();
    if let Some((_, _, stored)) = schema
        .iter_mut()
        .find(|(stored_class, stored_field, _)| *stored_class == class && *stored_field == field)
    {
        *stored = value;
    } else {
        schema.push((class, field, value));
    }
}

unsafe extern "C" fn update_test_tick() -> i32 {
    11
}

unsafe extern "C" fn update_test_time() -> f32 {
    120.0
}

static UPDATE_TEST_FLOATS: std::sync::Mutex<Vec<(String, f64)>> = std::sync::Mutex::new(Vec::new());

unsafe extern "C" fn update_test_get_float(_entity: usize, _class: &Str, field: &Str, _element: i32) -> f64 {
    UPDATE_TEST_FLOATS
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|(name, _)| name == field.as_str())
        .map_or(0.0, |(_, value)| *value)
}

unsafe extern "C" fn update_test_set_float(_entity: usize, _class: &Str, field: &Str, value: f64, _change: bool, _element: i32) {
    UPDATE_TEST_FLOATS.lock().unwrap().push((field.as_str().to_owned(), value));
}

unsafe extern "C" fn update_test_print(_: &Str) {}

#[test]
fn round_end_keeps_only_the_existing_live_bombs_fuse_until_engine_or_plugin_cleanup() {
    use rand::SeedableRng;

    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    let _imports = install_bomb_update_imports();
    let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
    let idle = next_round_generation(round);
    let mut rng = rand::rngs::StdRng::seed_from_u64(7);
    let settings = bomb_settings(r#"{"kind":"native","explode_time":90.0}"#);
    let read = |field| float(UPDATE_TEST_BOMB, PLANTED, field);

    for terminal in [
        None,
        Some(("m_bBombTicking", 0)),
        Some(("m_bCannotBeDefused", 1)),
        Some(("m_bBombDefused", 1)),
    ] {
        UPDATE_TEST_SCHEMA.lock().unwrap().clear();
        *UPDATE_TEST_FLOATS.lock().unwrap() = vec![("m_flTimerLength".into(), 50.0), ("m_flC4Blow".into(), 170.0)];
        let mut bombs = Bombs {
            known_round: Some(round),
            pending_plants: vec![PendingPlant {
                pending_id: 1,
                planter_origin: None,
                event_handle: None,
                saw_multiple_handles: false,
                round,
                tick: 10,
                planter: None,
                planter_slot: -1,
                planting_side: Some(PlantingSide::Terrorist),
                kind: BombKind::Native,
                chicken_scale: None,
                wire: None,
            }],
            ..Bombs::default()
        };
        assert!(
            bombs
                .update(Some(&settings), false, round, &PlayerTracker::default(), &mut rng)
                .faults
                .is_empty()
        );
        assert_eq!(bombs.planted.values().next().unwrap().handle, UPDATE_TEST_BOMB);
        assert_eq!((read("m_flTimerLength"), read("m_flC4Blow")), (90.0, 210.0));
        bombs.cleanup_after_round_end(idle).unwrap();
        assert!(bombs.display_generation.is_none());
        assert!(!bombs.is_clean());
        let action = bombs.take_actions().pop().unwrap();
        bombs.action_finished(action, Ok(ActionResult::Cleaned(Vec::new())), true).unwrap();
        assert_eq!((read("m_flTimerLength"), read("m_flC4Blow")), (90.0, 210.0));

        if let Some((field, value)) = terminal {
            UPDATE_TEST_SCHEMA.lock().unwrap().push((PLANTED.into(), field.into(), value));
            assert!(bombs.update(None, false, idle, &PlayerTracker::default(), &mut rng).faults.is_empty());
            assert_eq!((read("m_flTimerLength"), read("m_flC4Blow")), (90.0, 210.0));
            assert!(bombs.is_clean(), "terminal engine state releases the fuse without rewriting C4");
        } else {
            assert!(bombs.update(None, false, idle, &PlayerTracker::default(), &mut rng).faults.is_empty());
            assert_eq!((read("m_flTimerLength"), read("m_flC4Blow")), (90.0, 210.0));
            // Another owner can change the deadline while the old length is still ours.
            UPDATE_TEST_FLOATS.lock().unwrap().push(("m_flC4Blow".into(), 240.0));
            bombs.cleanup().unwrap();
            assert_eq!((read("m_flTimerLength"), read("m_flC4Blow")), (50.0, 240.0));
            assert!(bombs.is_clean());
        }
    }
    UPDATE_TEST_SCHEMA.lock().unwrap().clear();
}

#[test]
fn shutdown_releases_retired_chicken_blocks_and_map_reset_releases_the_rest() {
    static RELEASED: std::sync::Mutex<Vec<i32>> = std::sync::Mutex::new(Vec::new());
    unsafe extern "C" fn unmark(handle: i32, blocked: bool) -> bool {
        if blocked {
            return false;
        }
        RELEASED.lock().unwrap().push(handle);
        true
    }
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _imports = install_bomb_update_imports();
    let previous = unsafe {
        let previous = native::__imomoe_native_base_SetChickenUseBlocked;
        native::__imomoe_native_base_SetChickenUseBlocked = Some(unmark);
        previous
    };
    let retired = 0x12340010;
    let mut bombs = Bombs {
        chicken_use_blocks: [(retired, false), (UPDATE_TEST_BOMB, false)].into(),
        ..Bombs::default()
    };
    bombs.acknowledge_shutdown_removals().unwrap();
    assert_eq!(*RELEASED.lock().unwrap(), [retired]);
    bombs.discard_map_state().unwrap();
    unsafe { native::__imomoe_native_base_SetChickenUseBlocked = previous };
    assert_eq!(*RELEASED.lock().unwrap(), [retired, UPDATE_TEST_BOMB]);
    assert!(bombs.is_clean());
}

#[test]
fn tracking_without_bomb_settings_leaves_the_native_bomb_unmodified() {
    use rand::SeedableRng;

    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    let _imports = install_bomb_update_imports();

    let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
    for team in [2, 3] {
        UPDATE_TEST_SCHEMA.lock().unwrap().clear();
        UPDATE_TEST_WRITES.lock().unwrap().clear();
        let mut bombs = Bombs {
            known_round: Some(round),
            pending_plants: vec![PendingPlant {
                pending_id: 1,
                planter_origin: None,
                event_handle: None,
                saw_multiple_handles: false,
                round,
                tick: 10,
                planter: None,
                planter_slot: -1,
                planting_side: PlantingSide::from_team(team),
                kind: BombKind::Native,
                chicken_scale: None,
                wire: None,
            }],
            ..Bombs::default()
        };
        let mut rng = rand::rngs::StdRng::seed_from_u64(7);
        assert!(bombs.update(None, false, round, &PlayerTracker::default(), &mut rng).faults.is_empty());

        assert_eq!(bombs.planted.values().next().unwrap().kind, BombKind::Native);
        assert_eq!(bombs.wire_policy(round, UPDATE_TEST_BOMB), WirePolicy::Allowed);
        assert!(UPDATE_TEST_WRITES.lock().unwrap().is_empty());
        assert!(bombs.properties.is_empty());
    }
}

#[test]
fn defused_or_stopped_native_bomb_returns_scale_handle_while_entity_is_still_valid() {
    use rand::SeedableRng;

    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    let _imports = install_bomb_update_imports();

    let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
    for (field, terminal_value) in [("m_bBombDefused", 1), ("m_bBombTicking", 0)] {
        UPDATE_TEST_SCHEMA.lock().unwrap().clear();
        UPDATE_TEST_SCHEMA
            .lock()
            .unwrap()
            .push((PLANTED.to_owned(), field.to_owned(), terminal_value));
        let mut bombs = Bombs {
            planted: BTreeMap::from([(
                UPDATE_TEST_BOMB,
                Planted {
                    handle: UPDATE_TEST_BOMB,
                    round,
                    planted_tick: 0,
                    kind: BombKind::Native,
                    mobile_blast: Some(BombMobileBlastSettings::default()),
                    chicken_scale: None,
                    planter: None,
                    planter_slot: -1,
                    planting_side: Some(PlantingSide::Terrorist),
                    chicken: None,
                    proxy: None,
                    placement: None,
                    spawn_pending: false,
                    placement_pending: false,
                    cleanup: CleanupState::Ready,
                    quick_bomb: None,
                    instant_carrier_drop: false,
                    applied_fuse: None,
                },
            )]),
            ..Bombs::default()
        };
        let mut rng = rand::rngs::StdRng::seed_from_u64(7);
        assert!(bombs.update(None, false, round, &PlayerTracker::default(), &mut rng).faults.is_empty());

        assert!(s2sdk::IsValidEntHandle(UPDATE_TEST_BOMB));
        assert_eq!(bombs.take_native_model_scale_restores(), vec![UPDATE_TEST_BOMB]);
        assert!(
            bombs
                .take_actions()
                .iter()
                .any(|action| matches!(action.kind, ActionKind::Cleanup { bomb, .. } if bomb == UPDATE_TEST_BOMB))
        );
    }
}

#[test]
fn prestart_removals_wait_for_active_bomb_tracking_and_properties() {
    let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
    let mut readiness = Bombs::default();
    readiness.retiring.insert(0x40042);
    readiness.prestart_retiring.insert(0x40042);
    assert!(readiness.prestart_removals_ready());
    readiness.pending_plants.push(PendingPlant {
        pending_id: 1,
        planter_origin: None,
        event_handle: None,
        saw_multiple_handles: false,
        round,
        tick: 10,
        planter: None,
        planter_slot: -1,
        planting_side: Some(PlantingSide::CounterTerrorist),
        kind: BombKind::Native,
        chicken_scale: None,
        wire: None,
    });
    assert!(!readiness.prestart_removals_ready());
    readiness.pending_plants.clear();
    readiness.seed_round_end_display_fixture(round, 0x30042, 0x50042);
    assert!(!readiness.prestart_removals_ready());
    readiness.planted.clear();
    readiness.properties.push(OwnedProperty {
        handle: 0x30042,
        class: PLANTED,
        field: "m_flTimerLength",
        previous: PropertyValue::Float(40.0),
        written: PropertyValue::Float(40.0),
    });
    assert!(!readiness.prestart_removals_ready());
}

#[test]
fn carry_placement_tracks_world_hand_and_back_as_distinct_states() {
    let player = LivePlayer {
        slot: 2,
        controller_handle: 22,
        pawn_handle: 33,
    };
    let world = CarryPlacement {
        player: None,
        pose: CarryPose::World,
    };
    let held = CarryPlacement {
        player: Some(player),
        pose: CarryPose::Hand,
    };
    let back = CarryPlacement {
        player: Some(player),
        pose: CarryPose::Back,
    };
    assert_ne!(world, held);
    assert_ne!(held, back);
}

#[test]
fn defuse_snapshot_selector_scopes_each_bomb_and_pawn() {
    fn begin_attempt(properties: &mut Vec<OwnedProperty>, bomb: i32, pawn: i32) {
        properties.push(OwnedProperty {
            handle: bomb,
            class: PLANTED,
            field: "m_flDefuseCountDown",
            previous: PropertyValue::Float(12.0),
            written: PropertyValue::Float(12.0),
        });
        properties.push(OwnedProperty {
            handle: pawn,
            class: "CCSPlayerPawn",
            field: "m_iProgressBarDuration",
            previous: PropertyValue::Integer(5),
            written: PropertyValue::Integer(5),
        });
    }
    let mut properties = Vec::new();
    begin_attempt(&mut properties, 10, 20);
    properties.retain(|property| !is_defuse_property(property, 10, 20));
    begin_attempt(&mut properties, 10, 21);
    assert_eq!(properties.len(), 2);
    assert_eq!(properties[0].handle, 10);
    assert_eq!(properties[1].handle, 21);
    assert!(is_defuse_property(&properties[1], 10, 21));
}

#[test]
fn completed_defuse_consumes_only_its_bomb_and_exact_pawn_snapshots() {
    let bomb = 0x11220010;
    let pawn = 0x33440020;
    for (handle, class, field, consumed) in [
        (bomb, PLANTED, "m_flC4Blow", true),
        (bomb, PLANTED, "m_flTimerLength", true),
        (bomb, PLANTED, "m_flDefuseLength", true),
        (bomb, PLANTED, "m_flDefuseCountDown", true),
        (bomb, "CBaseEntity", "m_fEffects", true),
        (pawn, "CCSPlayerPawn", "m_iProgressBarDuration", true),
        (pawn, "CCSPlayerPawn", "m_flProgressBarStartTime", true),
        (pawn, "CBaseEntity", "m_fEffects", false),
        (0x55660020, "CCSPlayerPawn", "m_iProgressBarDuration", false),
        (0x77880010, PLANTED, "m_flDefuseCountDown", false),
        (0x77880010, "CBaseEntity", "m_fEffects", false),
        (0x99000030u32 as i32, C4, "m_fArmedTime", false),
    ] {
        let property = OwnedProperty {
            handle,
            class,
            field,
            previous: PropertyValue::Integer(5),
            written: PropertyValue::Integer(5),
        };
        assert_eq!(is_consumed_defuse_property(&property, bomb, Some(pawn)), consumed, "{class}.{field}");
        assert_eq!(is_consumed_defuse_property(&property, bomb, None), handle == bomb);
    }
}

#[test]
fn chicken_action_cycle_tracks_bomb_round_cleanup_and_entity_ownership() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let mut rounds = RoundController::new(None, Capabilities::default()).unwrap();
    let round = rounds.generation();
    let bomb = 0x11223344;
    let mut bombs = Bombs {
        planted: BTreeMap::from([(
            bomb,
            Planted {
                handle: bomb,
                round,
                planted_tick: 0,
                kind: BombKind::Chicken,
                mobile_blast: Some(BombMobileBlastSettings::default()),
                chicken_scale: None,
                planter: None,
                planter_slot: -1,
                planting_side: None,
                chicken: None,
                proxy: None,
                placement: None,
                spawn_pending: true,
                placement_pending: false,
                cleanup: CleanupState::Ready,
                quick_bomb: None,
                instant_carrier_drop: false,
                applied_fuse: None,
            },
        )]),
        ..Bombs::default()
    };
    let spawn_id = bombs.queue(ActionKind::SpawnChicken { round, bomb });
    let spawn = bombs.take_actions().pop().unwrap();
    assert_eq!(spawn.id, spawn_id);
    assert!(bombs.action_valid(spawn, round, &PlayerTracker::default()));
    let wrong_handle = Action {
        kind: ActionKind::SpawnChicken { round, bomb: bomb + 1 },
        ..spawn
    };
    assert!(!bombs.action_valid(wrong_handle, round, &PlayerTracker::default()));
    rounds.reset();
    assert!(!bombs.action_valid(spawn, rounds.generation(), &PlayerTracker::default()));
    assert!(bombs.action_valid(spawn, round, &PlayerTracker::default()));

    let chicken = 0x22334455;
    bombs.action_finished(spawn, Ok(ActionResult::Chicken(chicken)), true).unwrap();
    assert_eq!(bombs.planted.values().next().unwrap().chicken, Some(chicken));
    assert!(!bombs.planted.values().next().unwrap().spawn_pending);
    assert_eq!(bombs.take_chicken_model_scale_candidate(), Some((bomb, chicken, None)));
    assert_eq!(bombs.take_chicken_model_scale_candidate(), None);
    bombs.cleanup().unwrap();
    assert_eq!(bombs.take_native_model_scale_restores(), [chicken]);
    let cleanup = bombs.take_actions().pop().unwrap();
    assert!(bombs.action_valid(cleanup, round, &PlayerTracker::default()));
    let retiring = std::mem::take(&mut bombs.retiring_bombs);
    assert!(bombs.is_carrier_chicken(chicken), "queued cleanup keeps its special classification");
    bombs.retiring_bombs = retiring;
    bombs.action_finished(cleanup, Ok(ActionResult::Cleaned(Vec::new())), true).unwrap();
    assert!(bombs.is_clean());
    bombs.retiring.insert(chicken);
    assert!(bombs.is_carrier_chicken(chicken), "deferred deletion cannot enter ordinary ecology");
    bombs.discard_map_state().unwrap();
    assert!(!bombs.is_carrier_chicken(chicken));
}

#[test]
fn chicken_bomb_mount_is_lowered_from_the_floating_offset() {
    assert!((0.0..15.0).contains(&C4_BACK_OFFSET.z));
}

#[test]
fn completed_chicken_survives_round_end_and_retires_through_owned_cleanup() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut bombs, spawn) = pending_helper(BombKind::Chicken);
    let chicken = 0x81223345u32 as i32;
    bombs.action_finished(spawn, Ok(ActionResult::Chicken(chicken)), true).unwrap();
    let completed = bombs.planted.pop_first().unwrap().1;
    bombs.completed_display.insert(completed.handle, completed.clone());

    bombs.cleanup_after_round_end(next_round_generation(completed.round)).unwrap();
    assert!(bombs.take_actions().is_empty());
    assert!(!bombs.is_clean());
    assert_eq!(bombs.completed_display.values().next().unwrap().chicken, Some(chicken));

    bombs.retire_completed_display(|handle| {
        assert_eq!(handle, chicken);
        true
    });
    assert!(bombs.completed_display.is_empty());
    let cleanup = bombs.take_actions().pop().unwrap();
    assert_eq!(
        cleanup.kind,
        ActionKind::Cleanup {
            round: completed.round,
            bomb: completed.handle,
            chicken: Some(chicken),
            proxy: None,
        }
    );
    assert!(bombs.action_valid(cleanup, completed.round, &PlayerTracker::default()));
    let fault = Fault::round("completed chicken parent cleanup failed");
    assert_eq!(bombs.action_finished(cleanup, Err(fault.clone()), true), Err(fault));
    let retry = bombs.take_actions().pop().unwrap();
    assert!(!bombs.is_clean());
    bombs.action_finished(retry, Ok(ActionResult::Cleaned(vec![chicken])), true).unwrap();
    bombs.retain_unacknowledged_removals(|_| false);
    assert!(!bombs.is_clean());
    bombs.retain_unacknowledged_removals(|handle| handle == chicken);
    assert!(bombs.is_clean());
}

#[test]
fn native_round_cleanup_of_completed_chicken_does_not_delay_the_next_round() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut bombs, spawn) = pending_helper(BombKind::Chicken);
    let chicken = 0x81223345u32 as i32;
    bombs.action_finished(spawn, Ok(ActionResult::Chicken(chicken)), true).unwrap();
    bombs.completed_display = std::mem::take(&mut bombs.planted);

    bombs.retire_completed_display(|handle| {
        assert_eq!(handle, chicken);
        assert_ne!(handle, 0x91223345u32 as i32);
        false
    });
    assert!(bombs.take_actions().is_empty());
    assert!(bombs.is_clean());
}

#[test]
fn completed_chicken_query_panic_keeps_ownership_for_cleanup_retry() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut bombs, spawn) = pending_helper(BombKind::Chicken);
    let chicken = 0x81223345u32 as i32;
    bombs.action_finished(spawn, Ok(ActionResult::Chicken(chicken)), true).unwrap();
    bombs.completed_display = std::mem::take(&mut bombs.planted);
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        bombs.retire_completed_display(|_| panic!("native handle query failed"));
    }));
    assert!(failed.is_err());
    assert_eq!(bombs.completed_display.values().next().and_then(|bomb| bomb.chicken), Some(chicken));
    assert!(bombs.take_actions().is_empty());
    assert!(!bombs.is_clean());

    bombs.retire_completed_display(|_| true);
    let cleanup = bombs.take_actions().pop().unwrap();
    assert!(bombs.completed_display.is_empty());
    assert!(!bombs.is_clean());
    bombs.action_finished(cleanup, Ok(ActionResult::Cleaned(Vec::new())), true).unwrap();
    assert!(bombs.is_clean());
}

#[test]
fn completed_chicken_cleanup_panic_reports_global_fault_and_requeues_owned_action() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut bombs, spawn) = pending_helper(BombKind::Chicken);
    let chicken = 0x81223345u32 as i32;
    bombs.action_finished(spawn, Ok(ActionResult::Chicken(chicken)), true).unwrap();
    bombs.completed_display = std::mem::take(&mut bombs.planted);
    bombs.retire_completed_display(|_| true);
    let cleanup = bombs.take_actions().pop().unwrap();

    let result = cleanup_result(|| panic!("native cleanup failed after queue drain"));
    let error = bombs.action_finished(cleanup, result, true).err().unwrap();
    let mut faults = crate::fault::Faults::new(Capabilities::default());
    faults.record(&error);
    assert_eq!(faults.recovery, crate::fault::Recovery::Stopped);
    assert!(!bombs.is_clean());
    let retry = bombs.take_actions().pop().unwrap();
    assert_ne!(retry.id, cleanup.id);
    assert_eq!(retry.kind, cleanup.kind);
    bombs.action_finished(retry, Ok(ActionResult::Cleaned(Vec::new())), true).unwrap();
    assert!(bombs.is_clean());
}

#[test]
fn round_end_keeps_carry_proxy_until_prestart_then_cleans_it() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    let _imports = install_bomb_update_imports();
    let _valid = all_fixture_handles_valid();
    let (mut carry, spawn) = pending_helper(BombKind::Carry);
    let previous_round = carry.planted.values().next().unwrap().round;
    let display_round = next_round_generation(previous_round);
    carry.action_finished(spawn, Ok(ActionResult::Proxy(1024)), true).unwrap();
    carry.cleanup_after_round_end(display_round).unwrap();
    assert!(carry.take_actions().is_empty());
    assert!(carry.display_generation.is_some());
    assert_eq!(carry.completed_display.values().next().unwrap().proxy, Some(1024));
    assert_eq!(carry.completed_display.values().next().unwrap().round, previous_round);

    let planted = carry.completed_display.values().next().unwrap().clone();
    carry.queue(ActionKind::PlaceCarry {
        round: display_round,
        bomb: planted.handle,
        proxy: planted.proxy.unwrap(),
        target: CarryPlacement {
            player: None,
            pose: CarryPose::World,
        },
        previous_owner: None,
    });
    let placement = carry.take_actions().pop().unwrap();
    carry.completed_display.values_mut().next().unwrap().placement_pending = true;
    assert!(carry.action_valid(placement, display_round, &PlayerTracker::default()));
    carry
        .action_finished(
            placement,
            Ok(ActionResult::Placed(CarryPlacement {
                player: None,
                pose: CarryPose::World,
            })),
            true,
        )
        .unwrap();

    // round_prestart calls cleanup(); the engine-owned planted C4 stays
    // untouched while its plugin-owned carry proxy is released here.
    carry.cleanup().unwrap();
    assert!(!carry.display_generation.is_some());
    let cleanup = carry.take_actions().pop().unwrap();
    assert!(matches!(
        cleanup.kind,
        ActionKind::Cleanup {
            proxy: Some(1024),
            chicken: None,
            ..
        }
    ));
    carry.action_finished(cleanup, Ok(ActionResult::Cleaned(Vec::new())), true).unwrap();
    assert!(carry.is_clean());
}

#[test]
fn round_end_keeps_spawned_and_in_flight_chicken_until_prestart() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let _imports = install_bomb_update_imports();
    let (mut chicken, spawn) = pending_helper(BombKind::Chicken);
    let old_round = chicken.planted.values().next().unwrap().round;
    let display_round = next_round_generation(old_round);
    chicken.cleanup_after_round_end(display_round).unwrap();
    assert!(chicken.take_actions().is_empty());
    assert!(chicken.display_generation.is_some());
    assert!(!chicken.action_valid(spawn, display_round, &PlayerTracker::default()));
    chicken.action_cancelled(spawn);
    assert!(!chicken.completed_display.values().next().unwrap().spawn_pending);

    chicken.queue(ActionKind::SpawnChicken {
        round: display_round,
        bomb: chicken.completed_display.values().next().unwrap().handle,
    });
    chicken.completed_display.values_mut().next().unwrap().spawn_pending = true;
    let display_spawn = chicken.take_actions().pop().unwrap();
    assert!(chicken.action_valid(display_spawn, display_round, &PlayerTracker::default()));

    chicken.action_finished(display_spawn, Ok(ActionResult::Chicken(2048)), true).unwrap();
    assert_eq!(chicken.completed_display.values().next().unwrap().chicken, Some(2048));
    assert!(chicken.take_actions().is_empty());

    let _valid = all_fixture_handles_valid();
    chicken.cleanup().unwrap();
    assert!(!chicken.display_generation.is_some());
    let cleanup = chicken.take_actions().pop().unwrap();
    assert!(matches!(cleanup.kind, ActionKind::Cleanup { chicken: Some(2048), .. }));
    chicken.action_finished(cleanup, Ok(ActionResult::Cleaned(Vec::new())), true).unwrap();
    assert!(chicken.is_clean());
}

#[test]
fn finished_special_bomb_enters_display_phase_without_retiring_helpers() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    for kind in [BombKind::Chicken, BombKind::Carry] {
        let (mut bombs, spawn) = pending_helper(kind);
        let bomb = bombs.planted.values().next().unwrap().clone();
        let helper = 0x81112233u32 as i32;
        let result = match kind {
            BombKind::Chicken => ActionResult::Chicken(helper),
            BombKind::Carry => ActionResult::Proxy(helper),
            BombKind::Native => unreachable!(),
        };
        bombs.action_finished(spawn, Ok(result), true).unwrap();
        bombs.finish_planted_bomb(bomb.handle, false, true).unwrap();

        assert!(bombs.planted.is_empty());
        assert_eq!(
            bombs.completed_display[&bomb.handle]
                .chicken
                .or(bombs.completed_display[&bomb.handle].proxy),
            Some(helper)
        );
        assert!(bombs.take_actions().is_empty());
    }
}

#[test]
fn only_defused_carry_returns_to_the_existing_round_end_cleanup_path() {
    assert!(should_keep_special_display(BombKind::Chicken, true));
    assert!(should_keep_special_display(BombKind::Chicken, false));
    assert!(should_keep_special_display(BombKind::Carry, false));
    assert!(!should_keep_special_display(BombKind::Carry, true));
    assert!(!should_keep_special_display(BombKind::Native, false));
}

#[test]
fn completed_chicken_ownership_does_not_cross_maps() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let (mut bombs, spawn) = pending_helper(BombKind::Chicken);
    bombs.action_finished(spawn, Ok(ActionResult::Chicken(1024)), true).unwrap();
    bombs.completed_display = std::mem::take(&mut bombs.planted);
    bombs.discard_map_state().unwrap();
    assert!(bombs.completed_display.is_empty());
    assert!(bombs.is_clean());
    bombs.retire_completed_display(|_| panic!("old map handles must not be queried"));
}

#[test]
fn carry_state_machine_moves_from_world_to_hand_back_and_world() {
    let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
    let bomb = 0x11223344;
    let proxy = 0x22334455;
    let player = LivePlayer {
        slot: 2,
        controller_handle: 22,
        pawn_handle: 33,
    };
    let mut bombs = Bombs {
        planted: BTreeMap::from([(
            bomb,
            Planted {
                handle: bomb,
                round,
                planted_tick: 0,
                kind: BombKind::Carry,
                mobile_blast: Some(BombMobileBlastSettings::default()),
                chicken_scale: None,
                planter: None,
                planter_slot: -1,
                planting_side: None,
                chicken: None,
                proxy: Some(proxy),
                placement: Some(CarryPlacement {
                    player: None,
                    pose: CarryPose::World,
                }),
                spawn_pending: false,
                placement_pending: false,
                cleanup: CleanupState::Ready,
                quick_bomb: None,
                instant_carrier_drop: false,
                applied_fuse: None,
            },
        )]),
        ..Bombs::default()
    };
    for (target, previous_owner) in [
        (
            CarryPlacement {
                player: Some(player),
                pose: CarryPose::Hand,
            },
            None,
        ),
        (
            CarryPlacement {
                player: Some(player),
                pose: CarryPose::Back,
            },
            None,
        ),
        (
            CarryPlacement {
                player: None,
                pose: CarryPose::World,
            },
            Some(player),
        ),
    ] {
        bombs.planted.values_mut().next().unwrap().placement_pending = true;
        let id = bombs.queue(ActionKind::PlaceCarry {
            round,
            bomb,
            proxy,
            target,
            previous_owner,
        });
        let action = bombs.take_actions().pop().unwrap();
        assert_eq!(action.id, id);
        assert!(bombs.action_valid(action, round, &PlayerTracker::default()));
        bombs.action_finished(action, Ok(ActionResult::Placed(target)), true).unwrap();
        assert_eq!(bombs.planted.values().next().unwrap().placement, Some(target));
        assert!(!bombs.planted.values().next().unwrap().placement_pending);
    }
    assert_eq!(bombs.planted.values().next().unwrap().placement.unwrap().pose, CarryPose::World);
}

#[test]
fn pre_disconnect_release_matches_full_pawn_and_round_and_runs_once() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    crate::test_support::init_plugify_strings();
    let _imports = install_bomb_update_imports();
    let _valid = all_fixture_handles_valid();
    let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
    let player = LivePlayer {
        slot: 2,
        controller_handle: 22,
        pawn_handle: 0x10033,
    };
    let mut bombs = Bombs {
        planted: BTreeMap::from([(
            44,
            Planted {
                handle: 44,
                round,
                planted_tick: 0,
                kind: BombKind::Carry,
                mobile_blast: Some(BombMobileBlastSettings::default()),
                chicken_scale: None,
                planter: None,
                planter_slot: -1,
                planting_side: None,
                chicken: None,
                proxy: Some(55),
                placement: Some(CarryPlacement {
                    player: Some(player),
                    pose: CarryPose::Back,
                }),
                spawn_pending: false,
                placement_pending: false,
                cleanup: CleanupState::Ready,
                quick_bomb: None,
                instant_carrier_drop: false,
                applied_fuse: None,
            },
        )]),
        ..Bombs::default()
    };
    let mut next_round = RoundController::new(None, Capabilities::default()).unwrap();
    next_round.reset();
    assert!(
        bombs
            .queue_carrier_release(next_round.generation(), 44, player, player.pawn_handle)
            .is_none()
    );
    let mut players = PlayerTracker::default();
    players.connect(player.slot);
    players.spawn(player.slot, 1, player.pawn_handle as u32);
    players.death(player.slot);
    assert!(players.identity(player.slot).is_none());
    assert!(players.connection_identity(player.slot).is_some());
    let reused = LivePlayer {
        pawn_handle: 0x20033,
        ..player
    };
    assert!(bombs.queue_carrier_release(round, 44, reused, player.pawn_handle).is_none());
    let action = bombs.queue_carrier_release(round, 44, player, player.pawn_handle).unwrap();
    assert!(bombs.take_actions().is_empty());
    assert!(bombs.action_valid(action, round, &PlayerTracker::default()));
    assert!(bombs.queue_carrier_release(round, 44, player, player.pawn_handle).is_none());
    let ActionKind::PlaceCarry { target, previous_owner, .. } = action.kind else {
        panic!("world release required")
    };
    assert_eq!(
        target,
        CarryPlacement {
            player: None,
            pose: CarryPose::World
        }
    );
    assert_eq!(previous_owner, Some(player));
    bombs.action_finished(action, Ok(ActionResult::Placed(target)), true).unwrap();
    assert_eq!(bombs.planted.values().next().unwrap().placement, Some(target));

    let display_round = next_round_generation(round);
    bombs.cleanup_after_round_end(display_round).unwrap();
    let display_release = bombs
        .queue_carrier_release(display_round, 44, player, player.pawn_handle)
        .expect("disconnect during round-end display must release the proxy");
    assert!(bombs.action_valid(display_release, display_round, &players));
    assert!(bombs.queue_carrier_release(display_round, 44, player, player.pawn_handle).is_none());
    let ActionKind::PlaceCarry { target, previous_owner, .. } = display_release.kind else {
        panic!("display disconnect must queue a world release")
    };
    assert_eq!(previous_owner, Some(player));
    assert_eq!(target.pose, CarryPose::World);
    bombs.action_finished(display_release, Ok(ActionResult::Placed(target)), true).unwrap();
    assert_eq!(bombs.completed_display.values().next().unwrap().placement, Some(target));
}

#[test]
fn shutdown_deletion_ack_keeps_unmarked_entities_and_pending_actions() {
    let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
    let marked = 0x10001;
    let unmarked = 0x10002;
    let reused_index = 0x20001;
    let mut bombs = Bombs {
        retiring: HashSet::from([marked, unmarked]),
        retiring_pending: HashSet::from([marked]),
        ..Bombs::default()
    };
    bombs.queue(ActionKind::RemoveEntity { handle: marked });
    let action = bombs.take_actions().pop().unwrap();
    assert!(bombs.action_valid(action, round, &PlayerTracker::default()));
    assert!(!bombs.is_clean());
    bombs.retain_unacknowledged_removals(|handle| {
        assert_ne!(handle, reused_index);
        handle == marked
    });
    assert_eq!(bombs.retiring, HashSet::from([unmarked]));
    assert!(bombs.retiring_pending.is_empty());
    assert!(!bombs.action_valid(action, round, &PlayerTracker::default()));
    assert!(!bombs.is_clean());
    bombs.action_cancelled(action);
    assert!(!bombs.is_clean());
    bombs.retain_unacknowledged_removals(|_| false);
    assert!(!bombs.is_clean());
    bombs.retain_unacknowledged_removals(|handle| handle == unmarked);
    assert!(bombs.is_clean());
}

#[test]
fn map_discard_forgets_old_handle_snapshots_and_in_flight_actions() {
    let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
    let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
    let mut bombs = Bombs {
        planted: BTreeMap::from([(
            0x11223344,
            Planted {
                handle: 0x11223344,
                round,
                planted_tick: 0,
                kind: BombKind::Chicken,
                mobile_blast: Some(BombMobileBlastSettings::default()),
                chicken_scale: None,
                planter: None,
                planter_slot: -1,
                planting_side: None,
                chicken: Some(0x22334455),
                proxy: None,
                placement: None,
                spawn_pending: true,
                placement_pending: false,
                cleanup: CleanupState::Ready,
                quick_bomb: None,
                instant_carrier_drop: false,
                applied_fuse: None,
            },
        )]),
        properties: vec![OwnedProperty {
            handle: 0x11223344,
            class: PLANTED,
            field: "m_flC4Blow",
            previous: PropertyValue::Float(40.0),
            written: PropertyValue::Float(40.0),
        }],
        ..Bombs::default()
    };
    bombs.queue(ActionKind::SpawnChicken { round, bomb: 0x11223344 });
    let stale = bombs.take_actions().pop().unwrap();
    bombs.discard_map_state().unwrap();

    assert!(bombs.is_clean());
    assert!(!bombs.action_valid(stale, round, &PlayerTracker::default()));
    bombs.action_finished(stale, Ok(ActionResult::Chicken(0x33445566)), true).unwrap();
    assert!(bombs.retiring.is_empty());
    assert!(bombs.properties.is_empty());
}
