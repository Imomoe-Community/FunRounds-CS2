// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;

pub(super) unsafe extern "C" fn on_damage(
    victim: i32,
    attacker: i32,
    inflictor: i32,
    weapon_kind: i32,
    hit_group: i32,
    traced_head: bool,
    damage: f32,
    damage_type: u32,
    multiplier: &mut f32,
    mark_headshot: &mut bool,
    weapon: i32,
    skip_plugin_rules: bool,
) -> i32 {
    damage_decision(
        damage::Damage {
            victim,
            attacker,
            inflictor,
            weapon_kind,
            hit_group,
            traced_head,
            amount: damage,
            damage_type,
            weapon,
            weapon_class: None,
            skip_plugin_rules,
        },
        multiplier,
        mark_headshot,
    )
}

pub(super) fn observer_team(team: i32) -> bool {
    team == 1
}

pub(super) fn observer_slot(slot: i32) -> bool {
    let imports_available = unsafe {
        std::ptr::addr_of!(s2sdk::__s2sdk_GetMaxClients).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_IsClientInGame).read().is_some()
            && std::ptr::addr_of!(s2sdk::__s2sdk_GetClientTeam).read().is_some()
    };
    imports_available && slot >= 0 && slot < s2sdk::GetMaxClients() && s2sdk::IsClientInGame(slot) && observer_team(s2sdk::GetClientTeam(slot) as i32)
}

pub(super) fn observer_attacker_matches(attacker: i32, team: i32, controller: i32, pawn: Option<i32>) -> bool {
    observer_team(team) && (attacker == controller || pawn == Some(attacker))
}

pub(super) fn observer_attacker_handle(attacker: i32) -> bool {
    if attacker == -1 || !s2sdk::IsValidEntHandle(attacker) {
        return false;
    }
    for slot in 0..s2sdk::GetMaxClients() {
        if !s2sdk::IsClientInGame(slot) {
            continue;
        }
        let team = s2sdk::GetClientTeam(slot) as i32;
        if !observer_team(team) {
            continue;
        }
        let controller = s2sdk::PlayerSlotToEntHandle(slot);
        if !s2sdk::IsValidEntHandle(controller) {
            continue;
        }
        if observer_attacker_matches(attacker, team, controller, None) {
            return true;
        }
        let pawn = game::LivePlayer::resolve_present(slot)
            .filter(|player| player.controller_handle == controller && player.pawn_controller() == Some(controller))
            .map(|player| player.pawn_handle);
        if observer_attacker_matches(attacker, team, controller, pawn) {
            return true;
        }
    }
    false
}

pub(super) fn observer_damage_should_block(internal_attacker_is_observer: Option<bool>, native_observer_attacker: impl FnOnce() -> bool) -> bool {
    internal_attacker_is_observer.unwrap_or_else(native_observer_attacker)
}

pub(super) fn chicken_blast_action(owned_chicken_blast: bool, protected: bool, headshots: funrounds_core::v2::HeadshotsMode) -> Option<(i32, bool)> {
    owned_chicken_blast.then(|| {
        // Chicken explosions have no hit trace or weapon hitgroup. In a
        // headshots-only round classify their accepted blast damage as a
        // headshot regardless of whether that individual blast is lethal.
        // Protection remains an independent block above this classification.
        let mark_headshot = !protected && headshots == funrounds_core::v2::HeadshotsMode::Only;
        (i32::from(protected), mark_headshot)
    })
}

pub(super) fn damage_decision(mut context: damage::Damage, multiplier: &mut f32, mark_headshot: &mut bool) -> i32 {
    *multiplier = 1.0;
    *mark_headshot = false;
    catch_unwind(AssertUnwindSafe(|| {
        if !callbacks_active() {
            return 0;
        }
        let internal_observer = damage::internal_damage_attacker_slot(&context).map(observer_slot);
        if observer_damage_should_block(internal_observer, || observer_attacker_handle(context.attacker)) {
            return 1;
        }
        if let Some(action) = damage::apply_internal_damage(&context, mark_headshot, || {
            let mut guard = RUNTIME.try_lock().expect("FunRounds damage runtime busy or poisoned");
            guard.as_mut().is_some_and(|runtime| {
                assert!(runtime.on_game_thread(), "FunRounds damage callback is not on game thread");
                let players = game::DamagePlayers::resolve(context.victim, context.attacker);
                if runtime.devour_victim_protected(context.victim, context.attacker)
                    || runtime.blocks_boss_friendly_damage(&players)
                    || runtime.damage_protected(&players)
                {
                    return true;
                }
                if let (Some(victim), Some(attacker)) = (players.victim, players.attacker)
                    && context.amount.is_finite()
                    && context.amount > 0.0
                    && damage::parry_return_frame(victim.slot, attacker.slot)
                {
                    let remaining = runtime.absorb_parry_return(victim, context.amount);
                    if remaining == 0.0 {
                        return true;
                    }
                    *multiplier = remaining / context.amount;
                }
                false
            })
        }) {
            return action;
        }
        let mut guard = RUNTIME.try_lock().expect("FunRounds damage runtime busy or poisoned");
        let Some(runtime) = guard.as_mut() else { return 0 };
        assert!(runtime.on_game_thread(), "FunRounds damage callback is not on game thread");
        runtime.mark_grenade_guidance_detonated(context.inflictor, context.damage_type, context.skip_plugin_rules);
        context.weapon_class = damage::capture_weapon_class(context.weapon, context.inflictor, context.weapon_kind);
        runtime::shooting::attribute_damage(&mut context);
        if runtime.blocks_native_bomb_damage(context.inflictor) || runtime.blocks_chrono_damage(&context) {
            return 1;
        }
        if !s2sdk::IsValidEntHandle(context.victim) || !context.amount.is_finite() || context.amount < 0.0 {
            return 1;
        }
        let players = game::DamagePlayers::resolve(context.victim, context.attacker);
        if runtime.blocks_boss_friendly_damage(&players) || runtime.devour_victim_protected(context.victim, context.attacker) {
            return 1;
        }
        let native_he = runtime.classifies_native_he() && context.is_native_he();
        if native_he {
            runtime.observe_he_blast(&context, players.victim);
        }
        runtime.observe_chicken_blast_player_damage(&context, &players);
        let Some((projectile_scale, projectile_head)) = runtime.projectile_damage(&mut context) else {
            return 1;
        };
        // A physical player hit is not a miss even when a later configured rule
        // blocks it, defers it, or changes its amount to zero.
        runtime.record_native_player_hit(&context, &players);
        if runtime.convert_friendly_shot(&context, &players) {
            return 1;
        }
        let headshots = runtime.headshots_for(players.attacker.or(players.victim));
        if runtime.chicken_blast_damage(&context)
            && let Some((action, is_headshot)) = chicken_blast_action(true, runtime.damage_protected(&players), headshots.mode)
        {
            if action == 0
                && let Some(victim) = players.victim
            {
                runtime.observe_chicken_blast_frame(&context, victim);
            }
            *mark_headshot = is_headshot;
            return action;
        }
        if headshots.mode == funrounds_core::v2::HeadshotsMode::Normal && !runtime.classic_round() {
            if !runtime.combat_protected(&players) && runtime.blocks_knife_parried_bullet(&context, &players, context.amount) {
                return 1;
            }
            let receipt = runtime.recipe_hurt_receipt(&context, &players);
            runtime.observe_recipe_hurt(receipt);
            *mark_headshot = projectile_head;
            return 0;
        }
        if runtime.suppress_hit_native_self_damage(&context, &players) {
            return 1;
        }
        if runtime.damage_protected(&players) {
            return 1;
        }
        if context.weapon_kind == 2
            && unsafe { imomoe_native_base::__imomoe_native_base_HasCurrentDirectKnifeContact.is_some_and(|contact| contact()) }
            && runtime.try_devour_knife_hit(&players)
        {
            return 1;
        }
        let (action, scale, headshot) = context.headshot_policy(headshots, players.attacker.is_some(), runtime.classic_round());
        if action != 0 {
            return action;
        }
        let Some(common) = runtime.classic_damage_scale(&context, &players, native_he) else {
            return 1;
        };
        let combined_scale = common * scale * projectile_scale;
        let (fixed_damage, incoming_scale) = runtime.personal_damage_rules(&context, &players);
        let combined_scale = fixed_damage
            .filter(|_| context.amount > 0.0)
            .map_or(combined_scale, |amount| amount / context.amount)
            * incoming_scale;
        if combined_scale == 0.0 || context.amount == 0.0 {
            return 1;
        }
        if runtime.blocks_knife_parried_bullet(&context, &players, context.amount * combined_scale)
            || (runtime.classic_round() && runtime.helmet_blocks_headshot(&context, &players))
        {
            return 1;
        }
        let afterburn_damage = fixed_damage
            .is_none()
            .then(|| runtime.afterburn_flame_damage(&context, &players))
            .flatten();
        let mut effective_damage = afterburn_damage.unwrap_or(context.amount) * combined_scale;
        let mut damage_scale = if afterburn_damage.is_some() {
            effective_damage / context.amount
        } else {
            combined_scale
        };
        let mut random_heal = 0;
        if fixed_damage.is_none()
            && let Some(result) = runtime.random_damage_roll(&context, &players, effective_damage)
        {
            effective_damage = result.amount;
            random_heal = result.attacker_heal;
            damage_scale = effective_damage / context.amount;
        }
        if !effective_damage.is_finite() || effective_damage <= 0.0 {
            if effective_damage.is_finite() && effective_damage < 0.0 {
                runtime.heal_negative_damage(&context, &players, effective_damage);
            }
            return 1;
        }
        if !damage_scale.is_finite() {
            return 1;
        }
        let recipe_receipt = runtime.recipe_hurt_receipt(&context, &players);
        if let Some(mut delayed_hit) =
            runtime.prepare_delayed_damage_with_heal(&context, &players, effective_damage, headshot || projectile_head, random_heal)
        {
            // Record the genuine source tick before the delayed hit is deferred. The
            // internal skip-rules replay cannot recreate this ground-burn contact.
            runtime.queue_afterburn_ground_tick(&context, &players);
            delayed_hit.recipe_receipt = recipe_receipt;
            runtime.defer_damage(delayed_hit);
            return 1;
        }
        if runtime.combat_damage(&context, &players, &mut damage_scale, true, native_he) {
            return 1;
        }
        let damage_scale = runtime
            .target_knife_strike_scale(&context, &players, damage_scale)
            .unwrap_or(damage_scale);
        if runtime.intercept_rule_lethal(recipe_receipt, &context, context.amount * damage_scale) {
            return 1;
        }
        if let Some(victim) = players.victim
            && let Err(error) = runtime.interrupt_movement_for_impulse(victim)
        {
            runtime.handle_fault(error.context("accepted damage interrupted temporary movement"));
        }
        if let Err(error) = runtime.queue_random_heal(&players, random_heal) {
            runtime.handle_fault(error);
            return 1;
        }
        runtime.queue_afterburn_ground_tick(&context, &players);
        runtime.observe_recipe_hurt(recipe_receipt);
        *multiplier = damage_scale;
        *mark_headshot = headshot || projectile_head;
        action
    }))
    .unwrap_or_else(|payload| {
        crate::contain_panic("damage callback panic contained", payload);
        1
    })
}

#[cfg(test)]
mod damage_decision_tests {
    use super::*;

    #[test]
    fn observer_damage_filter_matches_only_player_attributed_observer_sources() {
        // Native damage may attribute the observer through its controller or its
        // validated current pawn. Dead T/CT projectile owners and map sources stay legal.
        assert!(observer_attacker_matches(-880_574_160, 1, -901, Some(-880_574_160)));
        assert!(observer_attacker_matches(-901, 1, -901, None));
        assert!(!observer_attacker_matches(-880_574_160, 2, -901, Some(-880_574_160)));
        assert!(!observer_attacker_matches(-880_574_160, 3, -901, Some(-880_574_160)));
        assert!(!observer_attacker_matches(-1, 1, -901, None));
        assert!(!observer_attacker_matches(2048, 1, -901, None));
        assert!(observer_team(1));
        assert!(!observer_team(2));
        assert!(!observer_team(3));
    }

    #[test]
    fn observer_damage_uses_internal_attacker_slot_or_native_handle_path() {
        assert!(observer_damage_should_block(Some(true), || false));
        assert!(!observer_damage_should_block(Some(false), || true));
        assert!(observer_damage_should_block(None, || true));
        assert!(!observer_damage_should_block(None, || false));
    }

    #[test]
    fn owned_chicken_explosion_preserves_protection_and_marks_headshots_only_damage() {
        // This is the decision branch used by damage_decision after observer
        // filtering, and before self-damage and damage-scaling rules.
        use funrounds_core::v2::HeadshotsMode as Headshots;
        assert_eq!(chicken_blast_action(false, false, Headshots::Only), None);
        assert_eq!(chicken_blast_action(true, true, Headshots::Only), Some((1, false)));
        assert_eq!(chicken_blast_action(true, false, Headshots::Only), Some((0, true)));
        assert_eq!(chicken_blast_action(true, false, Headshots::Normal), Some((0, false)));
    }
}
