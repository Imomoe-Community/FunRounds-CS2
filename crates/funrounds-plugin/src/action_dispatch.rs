// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;

pub(super) fn process_grapple_cleanup(actions: Vec<runtime::grapple::Action>) {
    for action in actions {
        let _ = runtime::grapple::execute(action, || true);
    }
}

pub(super) fn inspect_valid_action<T>(
    action: &runtime::EngineAction,
    inspect: impl FnOnce(&runtime::Runtime) -> T,
) -> Result<Option<T>, Box<dyn Error>> {
    let guard = RUNTIME.try_lock().map_err(|_| "FunRounds: runtime busy or poisoned")?;
    Ok(guard
        .as_ref()
        .filter(|runtime| callbacks_active() && runtime.action_valid(action))
        .map(inspect))
}

pub(super) fn execute_valid_action(action: runtime::EngineAction, execute: impl FnOnce() -> Result<(), fault::Fault>) -> Result<(), Box<dyn Error>> {
    if inspect_valid_action(&action, |_| ())?.is_some() {
        handle_action_result(execute());
    }
    Ok(())
}

pub(super) fn handle_action_result(result: Result<(), fault::Fault>) {
    if let Err(error) = result
        && let Some(runtime) = RUNTIME.lock().unwrap_or_else(|p| p.into_inner()).as_mut()
    {
        runtime.handle_fault(error);
    }
}

pub(super) fn engine_action_current(action: &runtime::EngineAction) -> bool {
    let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    (callbacks_active() || matches!(action, runtime::EngineAction::Rollback(..)))
        && guard
            .as_ref()
            .is_some_and(|runtime| runtime.on_game_thread() && runtime.action_valid(action))
}

pub(super) fn process_ground_knives(batch: effects::equipment::GroundKnives) -> Result<(), Box<dyn Error>> {
    {
        let mut guard = RUNTIME.try_lock().map_err(|_| "FunRounds: runtime busy or poisoned")?;
        let Some(runtime) = guard.as_mut().filter(|runtime| callbacks_active() && runtime.on_game_thread()) else {
            return Ok(());
        };
        if !runtime.begin_ground_knives(batch) {
            return Ok(());
        }
    }
    for position in batch.positions() {
        if !engine_action_current(&runtime::EngineAction::GroundKnives(batch)) {
            break;
        }
        let handle = imomoe_native_base::CreateWorldItem(batch.definition, &position, false);
        if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
            if handle == -1 {
                runtime.handle_fault(fault::Fault::mechanism(
                    fault::Mechanism::GroundKnives,
                    format!("world knife {} could not be created", batch.definition),
                ));
                break;
            }
            runtime.finish_world_item(batch.map_epoch, batch.task.round, handle);
            if logging::debug_enabled() {
                logging::event(
                    LogLevel::Debug,
                    "equipment",
                    &format!(
                        "Ground knife task={:?} itemdef={} handle={handle} position={position:?}",
                        batch.task, batch.definition,
                    ),
                );
            }
        }
    }
    Ok(())
}

pub(super) fn grenade_guidance_action_current(action: runtime::proximity::GuidanceAction) -> bool {
    RUNTIME
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_mut()
        .is_some_and(|runtime| runtime.check_grenade_guidance_action(action, callbacks_active()))
}

pub(super) fn process_random_fuse_release(action: runtime::proximity::RandomFuseRelease) {
    let current = RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|runtime| runtime.random_fuse_release_current(action));
    if !current {
        return;
    }
    let result = runtime::proximity::execute_random_fuse_release(action);
    if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        runtime.complete_random_fuse_release(action, result);
    }
}

pub(super) fn process_random_grenade_fuse(action: runtime::proximity::RandomGrenadeFuseAction) {
    handle_action_result(runtime::proximity::execute_random_grenade_fuse(
        action,
        |action| engine_action_current(&runtime::EngineAction::RandomGrenadeFuse(action)),
        |world_item_handle| {
            let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            guard
                .as_mut()
                .is_some_and(|runtime| runtime.complete_random_grenade_fuse(action, world_item_handle))
        },
    ));
}

pub(super) fn process_grenade_guidance_action(action: runtime::proximity::GuidanceAction) {
    handle_action_result(runtime::proximity::execute_guidance(action, grenade_guidance_action_current, || {
        let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.as_mut().is_some_and(|runtime| runtime.confirm_grenade_guidance_fuse_pause(action))
    }));
}

pub(super) fn grenade_guidance_fuse_restore_current(action: runtime::proximity::GuidanceFuseRestoreAction) -> bool {
    let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .as_ref()
        .is_some_and(|runtime| runtime.on_game_thread() && runtime.grenade_guidance_fuse_restore_action_valid(action))
}

pub(super) fn process_grenade_guidance_fuse_restore(mut action: runtime::proximity::GuidanceFuseRestoreAction) {
    let result = runtime::proximity::execute_guidance_fuse_restore(&mut action, grenade_guidance_fuse_restore_current);
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(runtime) = guard.as_mut() {
        match result {
            Ok(()) => runtime.complete_grenade_guidance_fuse_restore(action),
            Err(error) => {
                if matches!(error.scope, fault::Scope::Operation(_)) {
                    runtime.retry_grenade_guidance_fuse_restore(action);
                }
                runtime.handle_fault(error);
            }
        }
    }
}

pub(super) fn process_rollback_action(action: runtime::EngineAction) {
    let (map_epoch, effect) = {
        let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(runtime) = guard.as_mut().filter(|runtime| runtime.on_game_thread()) else {
            return;
        };
        (runtime.world_item_epoch(), runtime.take_rollback_effect(&action))
    };
    let Some(mut effect) = effect else { return };
    let aborted_birth = effect.birth_aborted();
    let current = || {
        if !engine_action_current(&action) {
            return false;
        }
        if !aborted_birth {
            return true;
        }
        let runtime::EngineAction::Rollback(task, _) = action else {
            return false;
        };
        RUNTIME
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .is_some_and(|runtime| runtime.birth_life_current(task))
    };
    let result =
        catch_unwind(AssertUnwindSafe(|| effect.restore_previous(current))).map_err(|_| fault::Fault::global("equipment rollback panic contained"));
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(runtime) = guard.as_mut() {
        let _ = runtime.finish_equipment_effect(map_epoch, &action, effect, result);
    }
}

pub(super) fn process_loadout_settlement_action(action: runtime::EngineAction) {
    let runtime::EngineAction::SettleLoadout(_, _, handle) = &action else {
        return;
    };
    let (map_epoch, mut effect) = {
        let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(runtime) = guard.as_mut().filter(|runtime| runtime.on_game_thread() && callbacks_active()) else {
            return;
        };
        let Some(effect) = runtime.take_settle_loadout_effect(&action) else {
            return;
        };
        (runtime.world_item_epoch(), effect)
    };
    let result = catch_unwind(AssertUnwindSafe(|| {
        effect.settle_pending_loadout(*handle, || engine_action_current(&action))
    }))
    .map_err(|_| fault::Fault::global("deferred equipment settlement panic contained"));
    let presentation = RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|runtime| runtime.finish_equipment_effect(map_epoch, &action, effect, result));
    if let Some(presentation) = presentation {
        process_loadout_action(presentation);
    }
}

pub(super) fn c4_grant_map_current(map_epoch: u64) -> bool {
    let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.as_ref().is_some_and(|runtime| runtime.world_item_epoch() == map_epoch)
}

pub(super) fn retain_failed_c4_grant(map_epoch: u64, handle: i32) {
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(runtime) = guard.as_mut().filter(|runtime| runtime.world_item_epoch() == map_epoch) {
        runtime.retain_failed_c4_grant(handle);
    }
}

pub(super) fn process_rule_loadout(action: runtime::EngineAction) {
    let runtime::EngineAction::RuleLoadout(task, player, items) = &action else {
        return;
    };
    for item in items {
        if !engine_action_current(&action) {
            break;
        }
        let classname = if item.starts_with("weapon_") {
            item.clone()
        } else {
            format!("weapon_{item}")
        };
        let handle = s2sdk::GiveNamedItem(player.slot, &Str::from_str(&classname));
        if !s2sdk::IsValidEntHandle(handle) || s2sdk::GetEntityOwner(handle) != player.pawn_handle {
            let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(runtime) = guard.as_mut() {
                runtime.handle_fault(fault::Fault::operation_for_slot(
                    "rule.loadout",
                    task.player.slot,
                    format!("could not give {item}"),
                ));
            }
            break;
        }
    }
}

pub(super) fn process_loadout_action(action: runtime::EngineAction) {
    let prepared = {
        let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(runtime) = guard.as_mut().filter(|runtime| runtime.on_game_thread() && callbacks_active()) else {
            return;
        };
        match runtime.take_equipment_effect(&action) {
            Ok(prepared) => prepared,
            Err(error) => {
                if let runtime::EngineAction::Loadout(task, ..) | runtime::EngineAction::OverlayLoadout(task, ..) = &action {
                    runtime.handle_fault(error.into_fault(task.player));
                }
                return;
            }
        }
    };
    let Some(runtime::PreparedEquipmentEffect {
        map_epoch,
        mut effect,
        upgrade,
        ..
    }) = prepared
    else {
        return;
    };
    let rooting =
        matches!(action, runtime::EngineAction::Presentation(..)) && matches!(effect.potato_mine, Some(runtime::potato_mine::Fuse::Requested));
    let current = || engine_action_current(&action);
    // A panic can interrupt the native equipment ownership handoff.
    let result = catch_unwind(AssertUnwindSafe(|| match &action {
        runtime::EngineAction::Loadout(_, player, equipment) => {
            random_spawn::apply(*player, effect.state.mechanisms.random_spawn, current)?;
            if effect.state.loadout.knives > 1 && current() {
                effect.ground_knife_origin = Some(s2sdk::GetEntityAbsOrigin(player.pawn_handle));
            }
            Ok(effect.apply(equipment, current))
        }
        runtime::EngineAction::OverlayLoadout(_, _, equipment) => Ok(effect.apply_overlay_loadout(equipment, current)),
        runtime::EngineAction::Presentation(..) => effect.update_presentation(current).map(Ok),
        runtime::EngineAction::Upgrade(..) => {
            let upgrade = upgrade.as_ref().expect("upgrade action is prepared with its final target and candidate");
            Ok(effect
                .replace_upgrade_weapon(upgrade.target, std::slice::from_ref(&upgrade.weapon), current)
                .map(|_| ()))
        }
        _ => unreachable!("equipment action"),
    }))
    .unwrap_or_else(|_| Err(fault::Fault::global("equipment transaction panic contained")));
    let presentation = {
        let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.as_mut().and_then(|runtime| {
            if rooting
                && matches!(&result, Ok(Ok(())))
                && effect.potato_mine.is_some_and(runtime::potato_mine::Fuse::rooted)
                && runtime.action_valid(&action)
            {
                runtime.say(effect.identity.slot, "potato_mine.rooted", &[]);
            }
            runtime.finish_equipment_effect(map_epoch, &action, effect, result)
        })
    };
    if let Some(presentation) = presentation {
        process_loadout_action(presentation);
    }
}

pub(super) fn suicide_action_current(action: suicide::Action) -> bool {
    let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    callbacks_active()
        && guard.as_ref().is_some_and(|runtime| {
            runtime.on_game_thread() && runtime.action_valid(&runtime::EngineAction::Suicide(runtime::suicide::Action::SelfDestruct(action)))
        })
}

pub(super) fn queue_feedback_cleanup(handle: i32, map_epoch: u64) {
    let mut guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(runtime) = guard.as_mut().filter(|r| r.world_item_epoch() == map_epoch) {
        runtime.queue_suicide_feedback_cleanup(handle);
    }
}

pub(crate) fn remove_tracked_feedback(handle: i32) {
    let map_epoch = RUNTIME
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .map(runtime::Runtime::world_item_epoch);
    if !game::engine_removal_acknowledged(handle) {
        suicide::remove_feedback(handle);
        if let Some(epoch) = map_epoch
            && !game::engine_removal_acknowledged(handle)
        {
            queue_feedback_cleanup(handle, epoch);
        }
    }
}

pub(super) fn process_teamkill_action(action: runtime::teamkill::Action) {
    let map_epoch = {
        let mut guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
        let Some(r) = guard.as_mut().filter(|r| callbacks_active() && r.on_game_thread()) else {
            return;
        };
        if !r.begin_teamkill(action) {
            return;
        }
        r.world_item_epoch()
    };
    let result = catch_unwind(AssertUnwindSafe(|| {
        let mut errors = Vec::new();
        let warn = |error| {
            fault::Fault::operation(
                "teamkill.feedback",
                format!("slot={} pawn={}: {error}", action.player.slot, action.player.pawn_handle),
            )
        };
        // Register visual lifetime before the lethal call: the resulting
        // round_end must preserve this already-started short-lived feedback.
        match suicide::spawn_blast_feedback_at_with_cleanup(
            action.player.pawn_handle,
            || s2sdk::GetEntityAbsOrigin(action.player.pawn_handle),
            suicide::EXPLOSION_PARTICLE,
            |handle| queue_feedback_cleanup(handle, map_epoch),
        ) {
            Ok(Some(handle)) => {
                let tracked = {
                    let mut guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
                    guard.as_mut().filter(|r| r.world_item_epoch() == map_epoch).is_some_and(|r| {
                        if r.track_suicide_feedback(handle, s2sdk::GetGameTime()) {
                            true
                        } else {
                            r.queue_suicide_feedback_cleanup(handle);
                            false
                        }
                    })
                };
                if !tracked {
                    errors.push(warn(format!("feedback handle={handle} lifetime registration failed")));
                }
            }
            Ok(None) => {}
            Err(error) => errors.push(warn(error)),
        }
        // Particle creation can run engine callbacks; revalidate the life and policy.
        let punish = {
            let mut guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
            guard
                .as_mut()
                .is_some_and(|r| callbacks_active() && r.on_game_thread() && r.can_punish_teamkill(action))
        };
        if punish && let Err(error) = runtime::teamkill::punish(action.player) {
            errors.push(error);
        }
        errors
    }))
    // A panic during native damage callbacks leaves shared runtime state uncertain.
    .unwrap_or_else(|_| vec![fault::Fault::global("teamkill punishment panic contained")]);
    let mut guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(runtime) = guard.as_mut() {
        runtime.finish_teamkill(action);
        for error in result {
            runtime.handle_fault(error);
        }
    }
}

pub(super) fn process_suicide_action(action: suicide::Action) {
    {
        let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(runtime) = guard.as_mut().filter(|runtime| callbacks_active() && runtime.on_game_thread()) else {
            return;
        };
        if !runtime.action_valid(&runtime::EngineAction::Suicide(runtime::suicide::Action::SelfDestruct(action))) {
            if let suicide::Action::Purchase { task, start, .. } = action {
                let command = if start { "fr_suicide" } else { "fr_c4" };
                record_purchase_failure(runtime, task.player, command, &cash::PurchaseError::Rejected("purchase.cancelled"));
            }
            return;
        }
    }
    match action {
        suicide::Action::Purchase { task, player, start, price } => {
            let (existing, map_epoch) = {
                let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                let Some(runtime) = guard.as_ref() else { return };
                (runtime.existing_suicide_c4(player), runtime.world_item_epoch())
            };
            let result = existing.map(|c4| (c4, cash::Paid::Cash(0))).ok_or(()).or_else(|()| {
                suicide::purchase(
                    player,
                    price,
                    map_epoch,
                    || suicide_action_current(action),
                    || {
                        let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                        guard.as_ref().is_some_and(|runtime| runtime.suicide_buyer_current(action))
                    },
                )
            });
            let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(runtime) = guard.as_mut() {
                if let Err(error) = &result {
                    record_purchase_failure(runtime, task.player, if start { "fr_suicide" } else { "fr_c4" }, error);
                }
                runtime.finish_suicide_purchase(action, result);
            }
        }
        suicide::Action::Start { owned, .. } => {
            if let Err(error) = owned.start(|| suicide_action_current(action)) {
                if suicide_action_current(action) {
                    suicide_fault(error);
                }
            } else {
                let is_terrorist = s2sdk::GetClientTeam(owned.player.slot) as i32 == 2;
                if is_terrorist {
                    suicide::play_start_sound(owned.player);
                }
                let key = if is_terrorist {
                    "suicide.countdown_started"
                } else {
                    "suicide.destroying_c4"
                };
                let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if let Some(runtime) = guard.as_ref() {
                    runtime.broadcast(key, &[("actor", &game::player_name(owned.player.slot))]);
                }
            }
        }
        suicide::Action::Blast { .. } => {
            suicide::stop_start_sound(action.player());
            process_player_blast(
                action.player(),
                s2sdk::GetEntityAbsOrigin(action.player().pawn_handle),
                runtime::EngineAction::Suicide(runtime::suicide::Action::SelfDestruct(action)),
                fault::Mechanism::Suicide,
                None,
            );
        }
        suicide::Action::Finish { player, .. } => {
            let amount = {
                let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if !callbacks_active() {
                    return;
                }
                guard
                    .as_ref()
                    .filter(|runtime| runtime.on_game_thread())
                    .and_then(|runtime| runtime.prepare_suicide_finish(action))
            };
            let Some(amount) = amount else { return };
            if let Err(error) = suicide::hit(player, player, amount, true) {
                suicide_fault(error);
            }
        }
    }
}

pub(super) fn process_player_blast(
    source: game::LivePlayer,
    origin: plugify::Vec3,
    action: runtime::EngineAction,
    mechanism: fault::Mechanism,
    death_settings: Option<(funrounds_core::v2::BlastSettings, bool)>,
) {
    let targets = {
        let mut guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
        let Some(runtime) = guard
            .as_mut()
            .filter(|r| callbacks_active() && r.on_game_thread() && r.action_valid(&action))
        else {
            return;
        };
        if let runtime::EngineAction::Suicide(runtime::suicide::Action::SelfDestruct(c4)) = action {
            runtime.prepare_suicide_finish_after_blast(c4);
        }
        // If native death dispatch has ended the round, preserve the recorded
        // explosion at the corpse but do not touch damage or friendly fire.
        if runtime.classic_round() {
            let Some((settings, chain)) = death_settings.or_else(|| runtime.suicide_blast_settings(source)) else {
                return;
            };
            match runtime.prepare_blast_targets(source, origin, settings, chain) {
                Ok(targets) => targets,
                Err(error) => {
                    runtime.handle_fault(if mechanism == fault::Mechanism::DeathExplosion {
                        fault::Fault::mechanism(mechanism, error.to_string())
                    } else {
                        error
                    });
                    return;
                }
            }
        } else {
            Vec::new()
        }
    };
    if mechanism == fault::Mechanism::DeathExplosion && logging::debug_enabled() {
        logging::event(
            LogLevel::Debug,
            "combat",
            &format!(
                "Death explosion detonated slot={} pawn={} origin={},{},{} targets={}",
                source.slot,
                source.pawn_handle,
                origin.x,
                origin.y,
                origin.z,
                targets.len()
            ),
        );
    }
    let mut sound_source = source.pawn_handle;
    match suicide::spawn_blast_feedback_at(source.pawn_handle, origin, suicide::EXPLOSION_PARTICLE) {
        Ok(Some(handle)) => {
            let mut guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
            let tracked = guard
                .as_mut()
                .is_some_and(|runtime| runtime.action_valid(&action) && runtime.track_suicide_feedback(handle, s2sdk::GetGameTime()));
            drop(guard);
            if tracked {
                sound_source = handle;
            } else {
                suicide::remove_feedback(handle);
            }
        }
        Ok(None) => {}
        Err(error) => logging::warning("combat", i64::from(source.slot), "blast_feedback", &error),
    }
    let feedback_current = engine_action_current(&action);
    if feedback_current {
        suicide::play_explosion_sound(sound_source);
    }
    let mut kills = 0;
    for (task, player, amount) in targets {
        if !callbacks_active() {
            break;
        }
        if mechanism == fault::Mechanism::DeathExplosion && source.pawn_controller() != Some(source.controller_handle) {
            break;
        }
        let valid = {
            let guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
            guard
                .as_ref()
                .is_some_and(|runtime| runtime.blast_target_valid(task, player) && runtime.action_valid(&action))
        };
        if valid {
            match suicide::hit(source, player, amount, false) {
                Ok(lost) if lost > 0 && game::LivePlayer::resolve_present(player.slot) == Some(player) && !s2sdk::IsClientAlive(player.slot) => {
                    kills += 1;
                }
                Ok(_) => {}
                Err(error) => {
                    logging::warning(
                        "combat",
                        i64::from(player.slot),
                        "blast_hit",
                        &format!("{mechanism:?} victim slot={}: {error}", player.slot),
                    );
                }
            }
        }
    }
    let mut guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(runtime) = guard.as_mut() {
        runtime.finish_suicide_blast();
        if feedback_current && callbacks_active() && game::LivePlayer::resolve_present(source.slot) == Some(source) {
            runtime.announce_player_blast_result(mechanism, &game::player_name(source.slot), kills);
        }
    }
}

pub(super) fn suicide_fault(error: String) {
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(runtime) = guard.as_mut() {
        runtime.handle_fault(fault::Fault::mechanism(fault::Mechanism::Suicide, error));
    }
}

pub(super) fn process_delayed_damage(mut hit: damage::DelayedDamage) {
    let Some((inflictor, weapon)) = hit.native_handles(s2sdk::IsValidEntHandle) else {
        return;
    };
    let context = damage::Damage {
        victim: hit.target_live.pawn_handle,
        attacker: hit.source_live.pawn_handle,
        inflictor,
        weapon_kind: hit.weapon_kind,
        hit_group: hit.hit_group,
        traced_head: false,
        amount: hit.amount,
        damage_type: hit.damage_type,
        weapon,
        weapon_class: hit.weapon_class.clone(),
        skip_plugin_rules: false,
    };
    let players = game::DamagePlayers {
        victim: Some(hit.target_live),
        attacker: Some(hit.source_live),
    };
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(runtime) = guard.as_mut() else { return };
    if !callbacks_active() || !runtime.delayed_damage_current(&hit) {
        return;
    }
    let mut scale = 1.0;
    if runtime.combat_damage(&context, &players, &mut scale, true, false) {
        return;
    }
    hit.amount *= scale;
    if runtime.intercept_rule_lethal(hit.recipe_receipt, &context, hit.amount) {
        return;
    }
    drop(guard);
    if let Err(error) = hit.execute(s2sdk::IsValidEntHandle) {
        let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(runtime) = guard.as_mut() {
            runtime.handle_fault(error);
        }
    }
}

pub(super) fn process_reflection(mut hit: damage::Reflection) {
    let Some((inflictor, weapon)) = hit.native_handles(s2sdk::IsValidEntHandle) else {
        return;
    };
    let context = damage::Damage {
        victim: hit.target_live.pawn_handle,
        attacker: hit.source_live.pawn_handle,
        inflictor,
        weapon_kind: 0,
        hit_group: 0,
        traced_head: false,
        amount: hit.amount,
        damage_type: hit.damage_type,
        weapon,
        weapon_class: hit.weapon_class.clone(),
        skip_plugin_rules: false,
    };
    let players = game::DamagePlayers {
        victim: Some(hit.target_live),
        attacker: Some(hit.source_live),
    };
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(runtime) = guard.as_mut() else { return };
    let action = runtime::EngineAction::Combat(runtime::combat::Action::Reflection(hit.clone()));
    if !callbacks_active() || !runtime.action_valid(&action) {
        return;
    }
    let mut scale = 1.0;
    let blocked = runtime.combat_damage(&context, &players, &mut scale, false, false);
    hit.amount *= scale;
    drop(guard);
    if !blocked && let Err(error) = hit.execute(s2sdk::IsValidEntHandle) {
        let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(runtime) = guard.as_mut() {
            runtime.handle_fault(error);
        }
    }
}

pub(super) fn process_bomb_action(action: bombs::Action) {
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(runtime) = guard.as_mut() else { return };
    if (!callbacks_active() && !action.is_cleanup()) || !runtime.action_valid(&runtime::EngineAction::Bomb(action)) {
        runtime.cancel_bomb_action(action);
        return;
    }
    let prepared = runtime.prepare_bomb_action_scales(action);
    drop(guard);

    let result = if prepared {
        bombs::execute(action)
    } else {
        Ok(bombs::ActionResult::ScaleRestorePending)
    };
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(runtime) = guard.as_mut() {
        runtime.finish_bomb_action(action, result);
    }
}

pub(super) fn process_chicken_spawn(round: funrounds_core::RoundGeneration, origin: plugify::Vec3, scale: f32) {
    let action = runtime::EngineAction::Chicken(runtime::chickens::Action::Spawn { round, origin, scale });
    let current = RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|runtime| callbacks_active() && runtime.on_game_thread() && runtime.action_valid(&action));
    if !current {
        return;
    }
    let handle = match chicken_entities::spawn(origin) {
        Ok(handle) => handle,
        Err(error) => {
            logging::emit!(Warn, "chicken", "Ordinary chicken spawn failed: {error}");
            return;
        }
    };
    let tracked = RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .is_some_and(|runtime| runtime.on_game_thread() && runtime.track_placed_chicken(round, handle, origin, scale));
    if tracked {
        if logging::debug_enabled() {
            logging::event(
                LogLevel::Debug,
                "chicken",
                &format!(
                    "Ordinary chicken spawned handle={handle} scale={scale:.2} pos=({:.1},{:.1},{:.1})",
                    origin.x, origin.y, origin.z
                ),
            );
        }
    } else {
        chicken_entities::remove(handle);
    }
}

pub(super) fn chicken_purchase_action(
    task: funrounds_core::PlayerTask,
    player: game::LivePlayer,
    price: cash::PurchasePrice,
    origin: plugify::Vec3,
) -> runtime::EngineAction {
    runtime::EngineAction::Chicken(runtime::chickens::Action::Purchase { task, player, price, origin })
}

pub(super) fn chicken_buyer_identity_current(task: funrounds_core::PlayerTask, player: game::LivePlayer) -> bool {
    let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    callbacks_active() && guard.as_ref().is_some_and(|runtime| runtime.chicken_buyer_identity_current(task, player))
}

pub(super) fn record_purchase_failure(
    runtime: &mut runtime::Runtime,
    player: funrounds_core::PlayerIdentity,
    command: &'static str,
    error: &cash::PurchaseError,
) {
    use cash::PurchaseError;
    let (reason, message) = match error {
        PurchaseError::Insufficient { price, .. } => (
            Some("insufficient_funds"),
            format!("Purchase failed: insufficient funds (cash={}, score={})", price.cash, price.score),
        ),
        PurchaseError::Debit(error) => (None, format!("Purchase debit failed: {error}")),
        PurchaseError::Rejected(reason) => (Some(*reason), format!("Purchase rejected reason={reason}")),
        PurchaseError::Delivery { detail, currency, refund } => (
            None,
            format!("Purchase delivery failed: {detail}; currency={currency:?}; refund={refund:?}"),
        ),
    };
    let fault = fault::Fault::operation(command, message).for_player(player);
    runtime.record_fault(match reason {
        Some(reason) => fault.with_reason(reason),
        None => fault,
    });
}

pub(super) fn process_chicken_purchase(
    task: funrounds_core::PlayerTask,
    player: game::LivePlayer,
    price: cash::PurchasePrice,
    origin: plugify::Vec3,
) {
    let action = chicken_purchase_action(task, player, price, origin);
    let result = if !engine_action_current(&action) {
        Err(cash::PurchaseError::Rejected("purchase.cancelled"))
    } else {
        crate::cash::purchase(
            player,
            price,
            cash::PurchaseItem::Chicken,
            || chicken_buyer_identity_current(task, player),
            || {
                if !engine_action_current(&action) {
                    return Err("chicken purchase cancelled".to_owned());
                }
                let scale = 1.0;
                let current = s2sdk::GetEntityAbsOrigin(player.pawn_handle);
                let at = if current.x.is_finite() && current.y.is_finite() && current.z.is_finite() {
                    current
                } else {
                    origin
                };
                let handle = chicken_entities::spawn(at)?;
                let tracked = RUNTIME
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .as_mut()
                    .is_some_and(|runtime| {
                        callbacks_active()
                            && runtime.on_game_thread()
                            && runtime.action_valid(&action)
                            && runtime.track_fixed_scale_chicken(task.round, handle, scale)
                    });
                if !tracked {
                    chicken_entities::remove(handle);
                    return Err("chicken purchase invalidated after creation".to_owned());
                }
                Ok(handle)
            },
        )
    };
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(runtime) = guard.as_mut() {
        runtime.finish_chicken_purchase(task);
        if let Err(error) = &result {
            record_purchase_failure(runtime, task.player, "fr_chicken", error);
        }
    }
    drop(guard);
    if callbacks_active() && game::LivePlayer::resolve_present(player.slot) == Some(player) {
        let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(runtime) = guard.as_ref() {
            let message = match result {
                Ok((_, paid)) => i18n::Message::new(match paid {
                    cash::Paid::Cash(_) => "chicken.purchased",
                    cash::Paid::Score(_) => "chicken.purchased_score",
                })
                .arg("price", paid.amount()),
                Err(error) => runtime.purchase_error(player.slot, error),
            };
            runtime.say_message(player.slot, message);
        }
    }
}

pub(super) fn healthshot_buyer_current(task: funrounds_core::PlayerTask, player: game::LivePlayer) -> bool {
    let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    callbacks_active() && guard.as_ref().is_some_and(|runtime| runtime.healthshot_buyer_current(task, player))
}

pub(super) fn process_healthshot_purchase(task: funrounds_core::PlayerTask, player: game::LivePlayer, price: cash::PurchasePrice) {
    let action = runtime::EngineAction::Healthshot(runtime::healthshot::Action::Purchase { task, player, price });
    let result = if !engine_action_current(&action) {
        Err(cash::PurchaseError::Rejected("purchase.cancelled"))
    } else {
        crate::cash::purchase(
            player,
            price,
            cash::PurchaseItem::Healthshot,
            || healthshot_buyer_current(task, player),
            || {
                if !engine_action_current(&action) {
                    return Err("healthshot purchase cancelled".to_owned());
                }
                let before = s2sdk::GetClientWeapons(player.slot).to_vec();
                let handle = s2sdk::GiveNamedItem(player.slot, &Str::from_str("weapon_healthshot"));
                let created = s2sdk::IsValidEntHandle(handle) && !before.contains(&handle);
                let delivered = healthshot_buyer_current(task, player)
                    && created
                    && s2sdk::GetEntityClassname(handle).as_str() == "weapon_healthshot"
                    && s2sdk::GetEntityOwner(handle) == player.pawn_handle
                    && s2sdk::GetClientWeapons(player.slot).iter().any(|owned| *owned == handle);
                if delivered {
                    return Ok(handle);
                }
                if created && s2sdk::IsValidEntHandle(handle) {
                    if s2sdk::GetEntityOwner(handle) == player.pawn_handle
                        && s2sdk::GetClientWeapons(player.slot).iter().any(|owned| *owned == handle)
                    {
                        s2sdk::RemoveWeapon(player.slot, handle);
                    }
                    if s2sdk::IsValidEntHandle(handle) {
                        s2sdk::RemoveEntity(handle);
                    }
                }
                Err("healthshot delivery failed".to_owned())
            },
        )
    };
    if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        runtime.finish_healthshot_purchase(task);
        if let Err(error) = &result {
            record_purchase_failure(runtime, task.player, "fr_healthshot", error);
        }
    }
    if callbacks_active() && game::LivePlayer::resolve_present(player.slot) == Some(player) {
        let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(runtime) = guard.as_ref() {
            let message = match result {
                Ok((_, paid)) => i18n::Message::new(match paid {
                    cash::Paid::Cash(_) => "healthshot.purchased",
                    cash::Paid::Score(_) => "healthshot.purchased_score",
                })
                .arg("price", paid.amount()),
                Err(error) => runtime.purchase_error(player.slot, error),
            };
            runtime.say_message(player.slot, message);
        }
    }
}

pub(super) fn process_afterburn_ignite(task: funrounds_core::PlayerTask, player: game::LivePlayer) {
    if !callbacks_active() {
        return;
    }
    let now = f64::from(s2sdk::GetGameTime());
    let Some(remaining) = (|| {
        let mut guard = RUNTIME.try_lock().ok()?;
        let runtime = guard.as_mut()?;
        runtime
            .on_game_thread()
            .then(|| runtime.begin_afterburn_ignite(task, player, now))
            .flatten()
    })() else {
        return;
    };

    if let Some(attached) = afterburn::attached_effect(player) {
        let removals = {
            let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.as_mut().map_or_else(Vec::new, |runtime| {
                runtime.afterburn_attachment_seen(task, player, now, Some(attached));
                runtime.take_afterburn_cleanup()
            })
        };
        for handle in removals {
            afterburn::remove_flame(handle);
        }
        return;
    }

    let flame = imomoe_native_base::TryIgnitePlayer(player.pawn_handle, remaining);
    if flame == -1 {
        if let Some(attached) = afterburn::attached_effect(player) {
            let removals = {
                let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.as_mut().map_or_else(Vec::new, |runtime| {
                    runtime.afterburn_attachment_seen(task, player, f64::from(s2sdk::GetGameTime()), Some(attached));
                    runtime.take_afterburn_cleanup()
                })
            };
            for handle in removals {
                afterburn::remove_flame(handle);
            }
            return;
        }
        if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
            runtime.afterburn_ignition_failed(player.slot, "native TryIgnitePlayer failed to attach a verified player flame");
        }
        return;
    }

    if !s2sdk::IsValidEntHandle(flame) || s2sdk::GetEntityClassname(flame).as_str() != "entityflame" {
        afterburn::remove_flame(flame);
        if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
            runtime.afterburn_ignition_failed(player.slot, "native TryIgnitePlayer returned an invalid entityflame handle");
        }
        return;
    }
    let recorded = RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .is_some_and(|runtime| runtime.record_afterburn_flame(task, player, flame, f64::from(s2sdk::GetGameTime())));
    if !recorded {
        // The callback is still outside the runtime lock; remove only the full handle returned by our native call.
        afterburn::remove_flame(flame);
    }
}

pub(super) fn process_chicken_eat(
    task: funrounds_core::PlayerTask,
    player: game::LivePlayer,
    chicken: i32,
    outcome: funrounds_core::ChickenEatOutcome,
) {
    let action = runtime::EngineAction::Chicken(runtime::chickens::Action::Eat {
        task,
        player,
        chicken,
        outcome,
    });
    if engine_action_current(&action) {
        runtime::chickens::settle_harm(task, chicken, || match outcome {
            funrounds_core::ChickenEatOutcome::Heal { healed, .. } => {
                let health = player.add_health(healed);
                chicken_feedback(
                    player,
                    "chicken.eat_heal",
                    "funrounds.tactical.chicken_eat_heal",
                    &[("health", &health.to_string()), ("amount", &healed.to_string())],
                );
            }
            funrounds_core::ChickenEatOutcome::Damage { amount } => {
                apply_chicken_eating_damage(task, player, chicken, outcome, amount.max(1));
            }
            funrounds_core::ChickenEatOutcome::Death => {
                let amount = s2sdk::GetClientHealth(player.slot)
                    .saturating_add(s2sdk::GetClientArmor(player.slot))
                    .max(1);
                apply_chicken_eating_damage(task, player, chicken, outcome, amount);
            }
            funrounds_core::ChickenEatOutcome::RiskBlast(config) => {
                let headshot = RUNTIME
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .as_ref()
                    .is_some_and(|runtime| runtime.headshots_for(Some(player)).mode == funrounds_core::v2::HeadshotsMode::Only);
                if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_ref() {
                    runtime.broadcast("chicken.announce.switch", &[("player", &game::player_name(player.slot))]);
                }
                if let Some(origin) = chicken_entities::position(chicken) {
                    sounds::tactical("funrounds.tactical.chicken_eat_switch", player.pawn_handle, 0.0);
                    process_chicken_blast(task.round, chicken, Some(player.pawn_handle), origin, config, false);
                }
                finish_chicken_risk_blast(task, player, chicken, headshot);
            }
        });
    }
    chicken_entities::remove(chicken);
    if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        runtime.finish_chicken_use(task.round, chicken);
    }
}

pub(super) fn process_chicken_retaliation(task: funrounds_core::PlayerTask, player: game::LivePlayer, chicken: i32, amount: f32) {
    if !RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|runtime| callbacks_active() && runtime.on_game_thread() && runtime.chicken_retaliation_current(task, player, chicken))
    {
        return;
    }
    let headshot = RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|runtime| runtime.headshots_for(Some(player)).mode == funrounds_core::v2::HeadshotsMode::Only)
        && amount >= s2sdk::GetClientHealth(player.slot).saturating_add(s2sdk::GetClientArmor(player.slot)) as f32;
    let zero = plugify::Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    let result = damage::with_chicken_damage(
        damage::InternalDamageContext {
            victim: player.pawn_handle,
            attacker: player.pawn_handle,
            inflictor: player.pawn_handle,
            weapon: -1,
            victim_slot: player.slot,
            attacker_slot: player.slot,
            headshot,
            check_protection: true,
            suppress_lifesteal: true,
            random_heal: None,
            death_weapon: Some("chicken".into()),
        },
        damage::ChickenDamage {
            task,
            source: chicken,
            kind: damage::ChickenDamageKind::Retaliation,
        },
        || {
            damage::apply_native_damage(
                damage::NativeDamageCall {
                    victim: player.pawn_handle,
                    inflictor: player.pawn_handle,
                    attacker: player.pawn_handle,
                    force: &zero,
                    position: &zero,
                    amount,
                    damage_type: 0,
                    weapon: -1,
                    skip_plugin_rules: true,
                },
                fault::Mechanism::ChickenEating,
                "chicken retaliation damage rejected",
            )
        },
    );
    match result {
        Ok(applied) if applied > 0 => {
            chicken_feedback(
                player,
                "chicken.retaliated",
                "funrounds.tactical.chicken_revenge",
                &[("amount", &applied.to_string())],
            );
        }
        Ok(_) => {}
        Err(error) => logging::emit!(Warn, "chicken", "Chicken retaliation failed slot={}: {error}", player.slot),
    }
}

// Synchronous continuation: the blast may end the round, but not cancel this
// accepted eater's forced death. Never carry it over to another pawn or life.
pub(super) fn finish_chicken_risk_blast(task: funrounds_core::PlayerTask, player: game::LivePlayer, chicken: i32, headshot: bool) {
    let current = RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|runtime| callbacks_active() && runtime.on_game_thread() && runtime.chicken_risk_finish_current(task, player));
    if !current {
        return;
    }
    let amount = (s2sdk::GetClientHealth(player.slot).max(0) as f32 + s2sdk::GetClientArmor(player.slot).max(0) as f32) * 10.0;
    let zero = plugify::Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    let result = damage::with_chicken_damage(
        damage::InternalDamageContext {
            victim: player.pawn_handle,
            attacker: player.pawn_handle,
            inflictor: player.pawn_handle,
            weapon: -1,
            victim_slot: player.slot,
            attacker_slot: player.slot,
            headshot,
            check_protection: false,
            suppress_lifesteal: true,
            random_heal: None,
            death_weapon: Some("chicken".into()),
        },
        damage::ChickenDamage {
            task,
            source: chicken,
            kind: damage::ChickenDamageKind::RiskFinish,
        },
        || {
            damage::apply_native_damage(
                damage::NativeDamageCall {
                    victim: player.pawn_handle,
                    inflictor: player.pawn_handle,
                    attacker: player.pawn_handle,
                    force: &zero,
                    position: &zero,
                    amount: amount.max(1.0),
                    damage_type: 0,
                    weapon: -1,
                    skip_plugin_rules: true,
                },
                fault::Mechanism::ChickenEating,
                "chicken risk forced death rejected",
            )
        },
    );
    if let Err(error) = result {
        logging::emit!(Warn, "chicken", "Chicken risk forced death failed slot={}: {error}", player.slot);
    }
}

pub(super) fn apply_chicken_eating_damage(
    task: funrounds_core::PlayerTask,
    player: game::LivePlayer,
    chicken: i32,
    outcome: funrounds_core::ChickenEatOutcome,
    amount: i32,
) {
    let action = runtime::EngineAction::Chicken(runtime::chickens::Action::Eat {
        task,
        player,
        chicken,
        outcome,
    });
    if !engine_action_current(&action) {
        return;
    }
    let headshot = RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|runtime| runtime.headshots_for(Some(player)).mode == funrounds_core::v2::HeadshotsMode::Only)
        && amount >= s2sdk::GetClientHealth(player.slot).saturating_add(s2sdk::GetClientArmor(player.slot));
    let zero = plugify::Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    // The native skip flag identifies the call; only this exact scoped replay
    // bypasses ordinary self/headshot/combination rules in the damage callback.
    let result = damage::with_chicken_damage(
        damage::InternalDamageContext {
            victim: player.pawn_handle,
            attacker: player.pawn_handle,
            inflictor: player.pawn_handle,
            weapon: -1,
            victim_slot: player.slot,
            attacker_slot: player.slot,
            headshot,
            check_protection: matches!(outcome, funrounds_core::ChickenEatOutcome::Damage { .. }),
            suppress_lifesteal: true,
            random_heal: None,
            death_weapon: Some("chicken".into()),
        },
        damage::ChickenDamage {
            task,
            source: chicken,
            kind: damage::ChickenDamageKind::Eating,
        },
        || {
            damage::apply_native_damage(
                damage::NativeDamageCall {
                    victim: player.pawn_handle,
                    inflictor: player.pawn_handle,
                    attacker: player.pawn_handle,
                    force: &zero,
                    position: &zero,
                    amount: amount.max(1) as f32,
                    damage_type: 0,
                    weapon: -1,
                    skip_plugin_rules: true,
                },
                fault::Mechanism::ChickenEating,
                "chicken eating damage rejected after identity validation",
            )
        },
    );
    match result {
        Ok(lost) if lost > 0 && s2sdk::IsClientAlive(player.slot) => {
            chicken_feedback(
                player,
                "chicken.eat_overfull",
                "funrounds.tactical.chicken_eat_overfull",
                &[("amount", &lost.to_string())],
            );
        }
        Ok(_) => {}
        Err(error) => logging::emit!(Warn, "chicken", "Chicken eating damage failed slot={}: {error}", player.slot),
    }
}

pub(super) fn chicken_feedback(player: game::LivePlayer, key: &'static str, cue: &str, args: &[(&str, &str)]) {
    if game::LivePlayer::resolve_present(player.slot) != Some(player) {
        return;
    }
    sounds::tactical(cue, player.pawn_handle, 0.0);
    if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_ref() {
        runtime.say(player.slot, key, args);
    }
}

pub(super) fn process_chicken_blast(
    round: funrounds_core::RoundGeneration,
    chicken: i32,
    attacker: Option<i32>,
    origin: plugify::Vec3,
    config: funrounds_core::ChickenBlastConfig,
    play_cue: bool,
) {
    let current = || {
        callbacks_active()
            && RUNTIME
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .as_ref()
                .is_some_and(|runtime| runtime.on_game_thread() && runtime.chicken_blast_current(round, chicken))
    };
    if !current() {
        return;
    }
    let (effect, credited_attacker) =
        match chicken_entities::prepare_explosion(chicken, attacker, origin, config, chicken_entities::BlastInflictor::Source) {
            Ok(prepared) => prepared,
            Err(error) => {
                logging::emit!(Warn, "chicken", "Ordinary chicken blast setup failed chicken={chicken}: {error}");
                return;
            }
        };
    let tracked = RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .is_some_and(|runtime| runtime.on_game_thread() && runtime.track_chicken_explosion(round, effect, chicken));
    if !tracked {
        chicken_entities::remove(effect);
        return;
    }
    if current() {
        // Pure visual feedback is registered before damage can synchronously end
        // the round. It shares the existing short-lived, round-end-safe lease.
        let mut sound_source = effect;
        match suicide::spawn_blast_feedback_at(chicken, origin, chicken_entities::EXPLOSION_PARTICLE) {
            Ok(Some(handle)) => {
                let now = s2sdk::GetGameTime();
                let tracked = RUNTIME
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .as_mut()
                    .is_some_and(|runtime| runtime.track_suicide_feedback(handle, now));
                if tracked {
                    sound_source = handle;
                } else {
                    suicide::remove_feedback(handle);
                }
            }
            Ok(None) => {}
            Err(error) => logging::emit!(Warn, "chicken", "Chicken blast particle failed chicken={chicken}: {error}"),
        }
        if play_cue && callbacks_active() {
            sounds::tactical("funrounds.tactical.chicken_explosion", sound_source, config.radius);
        }
        if catch_unwind(AssertUnwindSafe(|| chicken_entities::detonate_blast(effect, chicken, credited_attacker))).is_err() {
            contain_failure("chicken blast callback panic contained");
        }
    }
    chicken_entities::remove(effect);
    if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        runtime.finish_chicken_explosion(round, effect);
    }
    if logging::debug_enabled() {
        logging::event(
            LogLevel::Debug,
            "chicken",
            &format!(
                "Ordinary chicken blast chicken={chicken} damage={} radius={}",
                config.damage, config.radius
            ),
        );
    }
}

pub(super) fn process_equipment_action(action: effects::equipment::Action) {
    let result = effects::equipment::execute(action, || {
        let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.as_ref().is_some_and(|runtime| {
            assert!(runtime.on_game_thread(), "FunRounds equipment action is not on the game thread");
            (callbacks_active() || matches!(action, effects::equipment::Action::Remove { .. }))
                && runtime.action_valid(&runtime::EngineAction::Equipment(action))
        })
    });
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(runtime) = guard.as_mut() {
        runtime.finish_equipment_action(action, result);
    }
}

pub(super) fn apply_pending_bomb_explosion() {
    if !callbacks_active() {
        return;
    }
    loop {
        let explosion = RUNTIME
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
            .and_then(|runtime| {
                assert!(runtime.on_game_thread(), "FunRounds bomb explosion is not on the game thread");
                runtime.take_bomb_explosion()
            });
        let Some(explosion) = explosion else { break };
        let (temporary, result) = bombs::explode(explosion);
        if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
            runtime.finish_bomb_explosion(explosion, temporary, result);
        }
    }
}

pub(super) fn process_football_action(action: runtime::football::Action) {
    {
        let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(runtime) = guard.as_mut() else { return };
        let allowed = callbacks_active() || matches!(action, runtime::football::Action::Remove { .. });
        if !allowed || !runtime.on_game_thread() || !runtime.action_valid(&runtime::EngineAction::Football(action)) {
            runtime.cancel_football_action(action);
            return;
        }
    }
    let result = runtime::football::execute(action, || engine_action_current(&runtime::EngineAction::Football(action)));
    if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        runtime.finish_football_action(action, result);
    }
}

pub(super) fn process_team_conversion_work() {
    let slots = {
        let guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
        guard.as_ref().map(runtime::Runtime::team_conversion_slots).unwrap_or_default()
    };
    for slot in slots {
        let work = {
            let mut guard = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
            guard.as_mut().and_then(|runtime| runtime.prepare_team_switch(slot))
        };
        let Some(work) = work else { continue };
        // SwitchClientTeam can synchronously re-enter player_team.
        runtime::team_conversion::switch_team(work);
        if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
            runtime.finish_team_switch(work);
        }
    }
}

pub(super) fn process_boss_battle_work() {
    use runtime::boss_battle::Work;
    loop {
        let work = {
            let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(runtime) = guard.as_mut() else { return };
            match runtime.take_boss_battle_work() {
                Ok(Some(work)) => work,
                Ok(None) => return,
                Err(fault) => {
                    runtime.handle_fault(fault);
                    return;
                }
            }
        };
        match work {
            Work::Switch(switch) => {
                runtime::boss_battle::switch_team(switch);
                let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if let Some(runtime) = guard.as_mut()
                    && let Err(fault) = runtime.finish_boss_team_switch(switch)
                {
                    runtime.handle_fault(fault);
                    return;
                }
            }
            Work::Settle(reason) => {
                finish_team_round(reason, fault::Mechanism::BossBattle);
                return;
            }
        }
    }
}

pub(super) fn finish_team_round(reason: s2sdk::CSRoundEndReason, mechanism: fault::Mechanism) {
    if let Err(error) = game::finish_team_round(reason) {
        let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(runtime) = guard.as_mut() {
            runtime.handle_fault(fault::Fault::mechanism(mechanism, error));
        }
    }
}

pub(super) fn process_projectile_chicken_impact(impact: projectiles::ChickenImpact) {
    let current = RUNTIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .filter(|runtime| callbacks_active() && runtime.on_game_thread())
        .is_some_and(|runtime| runtime.chicken_impact_current(impact));
    let result = if current { projectiles::apply_chicken_impact(impact) } else { Ok(0) };
    if let Some(runtime) = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        runtime.finish_chicken_impact(impact, result);
    }
}

pub(super) fn process_hostage_rescue(action: compat::hostage_rescue::ForwardAction) {
    let input = Str::from_str("OnRescueZoneTouch");
    let value = plugify::Var::new(&plugify::Any::Invalid);
    let _ = execute_valid_action(runtime::EngineAction::HostageRescue(action), || {
        s2sdk::AcceptEntityInput(action.hostage, &input, -1, -1, &value, s2sdk::FieldType::Auto, 0);
        Ok(())
    });
}

pub(super) fn process_projectile_action(action: projectiles::Action) {
    let result = projectiles::execute(action, || {
        let guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.as_ref().is_some_and(|runtime| {
            assert!(runtime.on_game_thread(), "FunRounds projectile action is not on the game thread");
            (callbacks_active() || matches!(action.kind, projectiles::ActionKind::Remove { .. }))
                && runtime.action_valid(&runtime::EngineAction::Projectile(action))
        })
    });
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(runtime) = guard.as_mut() {
        runtime.finish_projectile_action(action, result);
    }
}

pub(super) fn apply_projectile_impact(impact: projectiles::Impact) {
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let diagnostics = logging::debug_enabled();
    let prepared = guard.as_mut().and_then(|runtime| runtime.prepare_impact(impact));
    drop(guard);
    let result = prepared.map(projectiles::apply_impact);
    if diagnostics && let Some(Ok(applied)) = result.as_ref() {
        let prepared = prepared.expect("prepared impact produced a result");
        logging::event(
            LogLevel::Debug,
            "combat",
            &format!(
                "Projectile {:?} entity={} attacker={} victim={} base={} head={} applied={applied}",
                prepared.kind, prepared.projectile, prepared.task.player.slot, prepared.victim.slot, prepared.amount, prepared.headshot
            ),
        );
    }
    let mut guard = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(runtime) = guard.as_mut() {
        runtime.finish_impact(prepared.unwrap_or(impact));
        if let Some(Err(error)) = result {
            runtime.handle_fault(error);
        }
    }
}
