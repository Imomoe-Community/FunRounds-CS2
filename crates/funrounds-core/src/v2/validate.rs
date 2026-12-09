// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::grants::{GrantChannel, GrantDelivery, GrantLifecycle, GrantSelect, PoolEntry};
use super::load::{Config, Mode, OriginMap};
use super::pack::{CapabilityPack, OverlayPriority, OverlayStack, Preset, ResolvedPlayerState};
use super::primitives::MutatorKey;
use super::rules::{EventRule, RuleAction, RuleTrigger, SelfOrEnemyTarget};
use super::runtime::{WorldCandidate, grant_is_active, pool_candidates, world_candidates};
use crate::jsonc::ErrorBag;
use crate::{RoundRespawn, WinCondition};
use rand::{SeedableRng, rngs::StdRng};
use std::collections::{BTreeMap, BTreeSet};

pub fn validate_config(config: &Config) -> Result<(), String> {
    validate_config_with_origins(config, &OriginMap::default())
}

pub(crate) fn validate_config_with_origins(config: &Config, origins: &OriginMap) -> Result<(), String> {
    let mut errors = ErrorBag::default();
    if !config.modes.iter().any(|m| m.enabled) {
        errors.push("at least one mode must be enabled");
    }
    for preset in config.presets.values() {
        if let Err(e) = validate_dynamic_pack(&preset.pack, config, &format!("presets.{}", preset.id)) {
            errors.extend_prefixed(origins.presets.get(&preset.id).map(String::as_str), e);
        }
    }
    if let Err(e) = validate_apply_preset_refs(&config.defaults_base, config, "defaults.base", 0) {
        errors.extend_prefixed(origins.defaults.as_deref(), e);
    }

    if let Some(warmup) = &config.warmup {
        validate_warmup(&warmup.mode, config, origins.warmup.as_deref(), &mut errors);
    }
    for mode in &config.modes {
        let origin = origins.modes.get(&mode.id).map(String::as_str);
        validate_mode_inner(mode, config, false, origin, &mut errors);
    }
    errors.finish()
}

fn validate_apply_preset_refs(pack: &CapabilityPack, config: &Config, owner: &str, depth: usize) -> Result<(), String> {
    for rule in &pack.rules {
        for action in rule.iter_actions() {
            if let RuleAction::ApplyPreset { preset, .. } = action {
                let target = config
                    .presets
                    .get(preset.as_str())
                    .ok_or_else(|| format!("{owner}: apply_preset references unknown preset '{preset}'"))?;
                if depth > 0 {
                    return Err(format!("{owner}: nested apply_preset -> '{preset}' is forbidden"));
                }
                validate_apply_preset_refs(&target.pack, config, &format!("presets.{preset}"), depth + 1)?;
            }
        }
    }
    Ok(())
}

fn validate_dynamic_pack(pack: &CapabilityPack, config: &Config, owner: &str) -> Result<(), String> {
    if pack.loadout.allow_full_magazine_reload.is_some() {
        return Err(format!(
            "{owner}.loadout.allow_full_magazine_reload: allowed only in a uniform base (defaults, mode or warmup)"
        ));
    }
    if pack.mechanisms.no_team_flash.is_some() {
        return Err(format!(
            "{owner}.mechanisms.no_team_flash: allowed only in a uniform base (defaults, mode or warmup)"
        ));
    }
    validate_apply_preset_refs(pack, config, owner, 0)
}

fn validate_mode_inner(mode: &Mode, config: &Config, is_warmup: bool, origin: Option<&str>, errors: &mut ErrorBag) {
    if let Err(e) = validate_apply_preset_refs(&mode.base, config, &format!("{}.base", mode.id), 0) {
        errors.extend_prefixed(origin, e);
    }
    if let Some(ref t) = mode.teams.t
        && let Err(e) = validate_dynamic_pack(t, config, &format!("{}.teams.t", mode.id))
    {
        errors.extend_prefixed(origin, e);
    }
    if let Some(ref ct) = mode.teams.ct
        && let Err(e) = validate_dynamic_pack(ct, config, &format!("{}.teams.ct", mode.id))
    {
        errors.extend_prefixed(origin, e);
    }

    let w = &mode.world;
    if w.ordinary_chickens && config.chicken.is_none() {
        errors.extend_prefixed(origin, format!("{}: world.ordinary_chickens requires top-level chicken config", mode.id));
    }
    if w.football.is_some() && w.win_condition != WinCondition::Native {
        errors.extend_prefixed(origin, format!("{}: world.football requires win_condition=native", mode.id));
    }
    if w.win_condition == WinCondition::TeamDeathmatch && w.teammates_as_enemies == Some(true) {
        errors.extend_prefixed(
            origin,
            format!("{}: team_deathmatch cannot be combined with teammates_as_enemies=true", mode.id),
        );
    }
    if w.boss_evolution.is_some() && w.boss_battle.is_some() {
        errors.extend_prefixed(origin, format!("{}: boss_evolution and boss_battle cannot coexist", mode.id));
    }
    if w.boss_battle.is_some()
        && (w.win_condition != WinCondition::Native || w.football.is_some() || w.bomb.is_some() || w.round_respawn != RoundRespawn::Disabled)
    {
        errors.extend_prefixed(
            origin,
            format!(
                "{}: boss_battle forbids non-native win_condition, football, bomb, and round_respawn",
                mode.id
            ),
        );
    }

    // Check `boss_evolution.random_damage` vs static `modifiers.random_damage`
    if let Some(ref be) = w.boss_evolution
        && be.random_damage.is_some()
    {
        for is_t in [true, false] {
            if static_team_state(mode, is_t).modifiers.random_damage.is_some() {
                errors.extend_prefixed(
                    origin,
                    format!("{}: boss_evolution.random_damage conflicts with static modifiers.random_damage", mode.id),
                );
                break;
            }
        }
    }

    // Mutators & boss pools must resolve at least one positive-weight candidate
    if let Some(ref muts) = w.mutators {
        let (mut_presets, mut_world_count) = expand_mutator_candidates(muts, config);
        if mut_presets.is_empty() && mut_world_count == 0 {
            errors.extend_prefixed(origin, format!("{}: world.mutators has no positive-weight reachable entries", mode.id));
        }
    }
    if let Some(ref bb) = w.boss_battle
        && !bb.boss_pool.is_empty()
        && expand_pool_positive(&bb.boss_pool, config).is_empty()
    {
        errors.extend_prefixed(origin, format!("{}: world.boss_battle.boss_pool has no positive-weight entries", mode.id));
    }
    if let Some(ref be) = w.boss_evolution
        && !be.boss_pool.is_empty()
        && expand_pool_positive(&be.boss_pool, config).is_empty()
    {
        errors.extend_prefixed(
            origin,
            format!("{}: world.boss_evolution.boss_pool has no positive-weight entries", mode.id),
        );
    }

    // Validate grant pools and inline apply_preset chains
    for grant in &mode.grants {
        if matches!(grant.select, GrantSelect::PeriodicLeader {}) && w.boss_evolution.is_none() {
            errors.extend_prefixed(
                origin,
                format!("{}.grants.{}: periodic_leader requires world.boss_evolution", mode.id, grant.id),
            );
        }
        if matches!(grant.select, GrantSelect::ClutchUnderdog { .. }) && grant.lifecycle == GrantLifecycle::IncumbentHandoff {
            errors.extend_prefixed(
                origin,
                format!(
                    "{}.grants.{}: clutch_underdog does not support incumbent_handoff lifecycle",
                    mode.id, grant.id
                ),
            );
        }
        for entry in grant.payload.self_pool.iter().chain(&grant.payload.team_aura_pool) {
            if let PoolEntry::Inline { pack, .. } = entry
                && let Err(e) = validate_dynamic_pack(pack, config, &format!("{}.grants.{}", mode.id, grant.id))
            {
                errors.extend_prefixed(origin, e);
            }
        }
        let self_positive = expand_entries_for_grant(grant, &grant.payload.self_pool, config).len();
        if let GrantDelivery::ChoiceCard { offer_count, .. } = grant.delivery
            && self_positive < usize::from(offer_count)
        {
            errors.extend_prefixed(
                origin,
                format!(
                    "{}.grants.{}: choice_card needs >= {} positive-weight entries in self_pool, found {}",
                    mode.id, grant.id, offer_count, self_positive
                ),
            );
        }
        if self_positive == 0 {
            errors.extend_prefixed(
                origin,
                format!("{}.grants.{}: self_pool has no positive-weight entries", mode.id, grant.id),
            );
        }
        if !grant.payload.team_aura_pool.is_empty() && expand_entries_for_grant(grant, &grant.payload.team_aura_pool, config).is_empty() {
            errors.extend_prefixed(
                origin,
                format!("{}.grants.{}: team_aura_pool has no positive-weight entries", mode.id, grant.id),
            );
        }
    }
    for entry in w
        .boss_battle
        .iter()
        .flat_map(|b| &b.boss_pool)
        .chain(w.boss_evolution.iter().flat_map(|b| &b.boss_pool))
    {
        if let PoolEntry::Inline { pack, .. } = entry
            && let Err(e) = validate_dynamic_pack(pack, config, &format!("{}.boss_pool", mode.id))
        {
            errors.extend_prefixed(origin, e);
        }
    }

    // Static per-player reachability & co-reachability checks separately for T and CT
    let mut any_taser = false;
    for is_t in [true, false] {
        match validate_team_reachability(mode, config, is_t, is_warmup) {
            Ok(has_taser) => any_taser |= has_taser,
            Err(e) => errors.extend_prefixed(origin, e),
        }
    }
    if w.taser_charge.is_some() && !any_taser {
        errors.extend_prefixed(origin, format!("{}: world.taser_charge requires a 'taser' weapon candidate", mode.id));
    }
}

fn validate_warmup(mode: &Mode, config: &Config, origin: Option<&str>, errors: &mut ErrorBag) {
    let w = &mode.world;
    if w.football.is_some()
        || w.boss_battle.is_some()
        || w.boss_evolution.is_some()
        || w.death_explosion.is_some()
        || w.win_condition != WinCondition::Native
        || w.round_respawn != RoundRespawn::Disabled
    {
        errors.extend_prefixed(
            origin,
            "warmup forbids football, boss modes, death_explosion, non-native win_condition, and round_respawn".into(),
        );
    }
    validate_mode_inner(mode, config, true, origin, errors);
}

fn static_team_state(mode: &Mode, is_t: bool) -> ResolvedPlayerState {
    let stack = OverlayStack::team_base(mode, is_t);
    let mut rng = StdRng::seed_from_u64(0);
    stack.resolve(&mut rng)
}

fn state_has_taser(state: &ResolvedPlayerState, is_t: bool) -> bool {
    state.loadout.weapons.contains_candidate("taser")
        || state.rules.iter().filter(|r| r.is_active_for_team(is_t)).any(|r| {
            r.iter_actions().into_iter().any(|a| {
                matches!(
                    a,
                    RuleAction::GrantLoadout { weapons: Some(w), .. } if w.contains_candidate("taser")
                )
            })
        })
}

struct ChannelItem<'a> {
    label: String,
    mutator_key: Option<MutatorKey>,
    pack: &'a CapabilityPack,
}

struct ReachChannel<'a> {
    prefix: String,
    prio: OverlayPriority,
    items: Vec<ChannelItem<'a>>,
    intra_pair: bool,
    mutator_pair_dedup: bool,
    non_overlap_group: Option<usize>,
    single_owner_group: Option<usize>,
    is_boss_pool: bool,
}

fn validate_team_reachability(mode: &Mode, config: &Config, is_t: bool, is_warmup: bool) -> Result<bool, String> {
    let base_stack = OverlayStack::team_base(mode, is_t);
    let mut rng = StdRng::seed_from_u64(0);
    let mut any_taser = false;

    check_stack_and_apply(&base_stack, mode, config, is_t, is_warmup, "base/team", &mut any_taser, &mut rng)?;

    let mut channels: Vec<ReachChannel<'_>> = Vec::new();

    if let Some(ref muts) = mode.world.mutators
        && muts.chance > 0.0
    {
        let (mut_presets, _) = expand_mutator_candidates(muts, config);
        if !mut_presets.is_empty() {
            let items = mut_presets
                .into_iter()
                .map(|p| ChannelItem {
                    label: p.id.clone(),
                    mutator_key: p.mutator_key,
                    pack: &p.pack,
                })
                .collect();
            channels.push(ReachChannel {
                prefix: "world.mutators".into(),
                prio: OverlayPriority::WorldMutator,
                items,
                intra_pair: muts.count >= 2,
                mutator_pair_dedup: true,
                non_overlap_group: None,
                single_owner_group: None,
                is_boss_pool: false,
            });
        }
    }

    if let Some(ref bb) = mode.world.boss_battle
        && !bb.boss_pool.is_empty()
    {
        channels.push(ReachChannel {
            prefix: "world.boss_battle.boss_pool".into(),
            prio: OverlayPriority::Boss,
            items: expand_pool_positive(&bb.boss_pool, config),
            intra_pair: false,
            mutator_pair_dedup: false,
            non_overlap_group: None,
            single_owner_group: None,
            is_boss_pool: true,
        });
    }
    if let Some(ref be) = mode.world.boss_evolution
        && !be.boss_pool.is_empty()
    {
        channels.push(ReachChannel {
            prefix: "world.boss_evolution.boss_pool".into(),
            prio: OverlayPriority::Boss,
            items: expand_pool_positive(&be.boss_pool, config),
            intra_pair: false,
            mutator_pair_dedup: false,
            non_overlap_group: None,
            single_owner_group: None,
            is_boss_pool: true,
        });
    }

    for (gid, grant) in mode.grants.iter().enumerate() {
        if !grant_is_active(grant) {
            continue;
        }
        let prio = grant.layer.overlay_priority();
        let self_items = expand_entries_for_grant(grant, &grant.payload.self_pool, config);
        let single_owner = match grant.select {
            GrantSelect::PerTeam { count } | GrantSelect::RandomPlayers { count, .. } => count <= 1,
            GrantSelect::PeriodicLeader {} => true,
            GrantSelect::PerDrawnEntry { count, .. } => count <= 1 || self_items.len() <= 1,
            GrantSelect::ClutchUnderdog { max_alive, .. } => max_alive <= 1,
            GrantSelect::AllPlayers {} => false,
        };
        let non_overlap = !grant.payload.aura_include_self && single_owner;
        let non_overlap_group = non_overlap.then_some(gid);
        let single_owner_group = single_owner.then_some(gid);

        let per_drawn_multi = matches!(grant.select, GrantSelect::PerDrawnEntry { count, .. } if count >= 2) && self_items.len() >= 2;
        if !self_items.is_empty() {
            channels.push(ReachChannel {
                prefix: format!("grants.{}", grant.id),
                prio,
                items: self_items,
                intra_pair: per_drawn_multi,
                mutator_pair_dedup: false,
                non_overlap_group,
                single_owner_group,
                is_boss_pool: false,
            });
        }

        let aura_items = expand_entries_for_grant(grant, &grant.payload.team_aura_pool, config);
        if !aura_items.is_empty() {
            channels.push(ReachChannel {
                prefix: format!("grants.{}.aura", grant.id),
                prio: OverlayPriority::TeamAura,
                intra_pair: aura_items.len() >= 2
                    && match grant.select {
                        GrantSelect::AllPlayers {} => true,
                        GrantSelect::PerTeam { count } | GrantSelect::RandomPlayers { count, .. } => count >= 2,
                        GrantSelect::PerDrawnEntry { .. } => per_drawn_multi,
                        GrantSelect::ClutchUnderdog { max_alive, .. } => max_alive >= 2,
                        GrantSelect::PeriodicLeader {} => false,
                    },
                items: aura_items,
                mutator_pair_dedup: false,
                non_overlap_group,
                single_owner_group,
                is_boss_pool: false,
            });
        }
    }

    // Deduplicate identical conflict signatures per channel so large pools stay fast.
    for ch in &mut channels {
        dedup_channel_items(&mut ch.items, is_t);
    }

    // 1) Check every single-channel entry + intra-channel pairs (e.g. world.mutators count >= 2)
    for ch in &channels {
        for (i, item) in ch.items.iter().enumerate() {
            let mut stack = base_stack.clone();
            stack.push(ch.prio, item.pack);
            check_stack_and_apply(
                &stack,
                mode,
                config,
                is_t,
                is_warmup,
                &format!("{}.{}", ch.prefix, item.label),
                &mut any_taser,
                &mut rng,
            )?;

            if ch.intra_pair {
                for other in &ch.items[i + 1..] {
                    if ch.mutator_pair_dedup && item.mutator_key.is_some() && item.mutator_key == other.mutator_key {
                        continue;
                    }
                    for (first, second) in [(item, other), (other, item)] {
                        let mut pair_stack = base_stack.clone();
                        pair_stack.push(ch.prio, first.pack);
                        pair_stack.push(ch.prio, second.pack);
                        check_stack_and_apply(
                            &pair_stack,
                            mode,
                            config,
                            is_t,
                            is_warmup,
                            &format!("{}.{}+{}", ch.prefix, first.label, second.label),
                            &mut any_taser,
                            &mut rng,
                        )?;
                    }
                }
            }
        }
    }

    // 2) Check all co-reachable cross-channel pairs (i < j)
    for i in 0..channels.len() {
        for j in (i + 1)..channels.len() {
            let a = &channels[i];
            let b = &channels[j];
            if a.is_boss_pool && b.is_boss_pool {
                continue;
            }
            if let (Some(ga), Some(gb)) = (a.non_overlap_group, b.non_overlap_group)
                && ga == gb
            {
                continue;
            }
            // For a single owner, the runtime applies self (order * 2) before aura (order * 2 + 1).
            let same_single_owner_pair = a.single_owner_group.is_some() && a.single_owner_group == b.single_owner_group;
            let order_count = if a.prio == b.prio && !same_single_owner_pair { 2 } else { 1 };
            for ia in &a.items {
                for ib in &b.items {
                    for ((first, x), (second, y)) in [((a, ia), (b, ib)), ((b, ib), (a, ia))].into_iter().take(order_count) {
                        let mut stack = base_stack.clone();
                        stack.push(first.prio, x.pack);
                        stack.push(second.prio, y.pack);
                        let ctx = format!("{}.{}+{}.{}", first.prefix, x.label, second.prefix, y.label);
                        check_stack_and_apply(&stack, mode, config, is_t, is_warmup, &ctx, &mut any_taser, &mut rng)?;
                    }
                }
            }
        }
    }

    Ok(any_taser)
}

#[allow(clippy::too_many_arguments)]
fn check_stack_and_apply(
    stack: &OverlayStack<'_>,
    mode: &Mode,
    config: &Config,
    is_t: bool,
    is_warmup: bool,
    ctx: &str,
    any_taser: &mut bool,
    rng: &mut StdRng,
) -> Result<(), String> {
    let state = stack.clone().resolve(rng);
    *any_taser |= state_has_taser(&state, is_t);
    check_self_state(&state, mode, is_t, is_warmup, ctx)?;

    // Also validate timed `apply_preset` (target = self) overlays on top of this state,
    // checking secondary timed buffs only if their granting rule remains reachable after
    // applying the first timed preset.
    let mut first_grants: Vec<(&super::pack::Preset, Option<&EventRule>)> = Vec::new();
    for rule in state.rules.iter().filter(|r| r.is_active_for_team(is_t)) {
        for action in rule.iter_actions() {
            if let RuleAction::ApplyPreset {
                target: SelfOrEnemyTarget::Actor,
                preset,
                duration_seconds,
            } = action
                && let Some(p) = config.presets.get(preset.as_str())
            {
                let cannot_reenter = rule.uses_per_life == Some(1)
                    || rule.cooldown_seconds >= *duration_seconds
                    || matches!(rule.when, RuleTrigger::OnSpawn {})
                    || matches!(rule.when, RuleTrigger::OnInterval { interval_seconds, .. } if interval_seconds >= *duration_seconds);
                let spent = cannot_reenter.then_some(rule);
                if let Some((_, existing_spent)) = first_grants.iter_mut().find(|(ep, _)| ep.id == p.id) {
                    if spent.is_none() || existing_spent.as_ref().is_some_and(|es| *es != rule) {
                        *existing_spent = None;
                    }
                } else {
                    first_grants.push((p, spent));
                }
            }
        }
    }

    let mut seen_first_keys = BTreeSet::new();
    for (p, spent_rule) in first_grants {
        if spent_rule.is_none() && !seen_first_keys.insert(PackConflictKey::from_pack(&p.pack, is_t)) {
            continue;
        }
        let mut timed_stack = stack.clone();
        timed_stack.push(OverlayPriority::TimedBuff, &p.pack);
        let timed_state = timed_stack.clone().resolve(rng);
        *any_taser |= state_has_taser(&timed_state, is_t);
        check_self_state(&timed_state, mode, is_t, is_warmup, &format!("{ctx}+apply_preset({})", p.id))?;

        let mut skipped_spent = false;
        let mut seen_second_ids = BTreeSet::new();
        let mut seen_second_keys = BTreeSet::new();
        for rule in timed_state.rules.iter().filter(|r| r.is_active_for_team(is_t)) {
            if !skipped_spent && spent_rule.is_some_and(|sr| sr == rule) {
                skipped_spent = true;
                continue;
            }
            for action in rule.iter_actions() {
                if let RuleAction::ApplyPreset {
                    target: SelfOrEnemyTarget::Actor,
                    preset: q_id,
                    ..
                } = action
                    && q_id != &p.id
                    && seen_second_ids.insert(q_id.as_str())
                    && let Some(q) = config.presets.get(q_id.as_str())
                    && seen_second_keys.insert(PackConflictKey::from_pack(&q.pack, is_t))
                {
                    let mut pair_stack = timed_stack.clone();
                    pair_stack.push(OverlayPriority::TimedBuff, &q.pack);
                    let pair_state = pair_stack.resolve(rng);
                    *any_taser |= state_has_taser(&pair_state, is_t);
                    check_self_state(
                        &pair_state,
                        mode,
                        is_t,
                        is_warmup,
                        &format!("{ctx}+apply_preset({})+apply_preset({})", p.id, q.id),
                    )?;
                }
            }
        }
    }
    Ok(())
}

fn check_self_state(state: &ResolvedPlayerState, mode: &Mode, is_t: bool, is_warmup: bool, ctx: &str) -> Result<(), String> {
    let m = &state.mechanisms;
    let v = &state.visual;
    let has_translucent_rgba = v.rgba.is_some_and(|c| c[3] < 255);
    let active_ghost = v.ghost.filter(|g| g.team_filter.matches_cs_team(is_t));
    let active_rules = || state.rules.iter().filter(|r| r.is_active_for_team(is_t));
    let has_on_inspect = active_rules().any(|r| matches!(r.when, RuleTrigger::OnInspect { .. }));
    let has_invis_rule = active_rules().any(|r| r.iter_actions().into_iter().any(|a| matches!(a, RuleAction::VisualInvisibility { .. })));
    let has_timed_body_scale_rule = active_rules().any(|r| r.iter_actions().into_iter().any(|a| matches!(a, RuleAction::BodyScale(_))));

    if has_translucent_rgba {
        if active_ghost.is_some() {
            return Err(format!("{}: {} combines translucent rgba with active ghost", mode.id, ctx));
        }
        if m.chicken_pose.is_some() {
            return Err(format!("{}: {} combines translucent rgba with chicken_pose", mode.id, ctx));
        }
        if m.potato_mine.is_some() {
            return Err(format!("{}: {} combines translucent rgba with potato_mine", mode.id, ctx));
        }
    }
    if v.third_person.is_some() && (m.chicken_pose.is_some() || m.potato_mine.is_some()) {
        return Err(format!("{}: {} third_person conflicts with chicken_pose or potato_mine", mode.id, ctx));
    }
    if m.chicken_pose.is_some() && (m.autostrafe || mode.world.ground_reverse.is_some() || active_ghost.is_some() || m.potato_mine.is_some()) {
        return Err(format!(
            "{}: {} chicken_pose conflicts with autostrafe, ground_reverse, ghost, or potato_mine",
            mode.id, ctx
        ));
    }
    if m.chicken_pose.is_some() && state.modifiers.headshots.mode == crate::v2::HeadshotsMode::Only {
        return Err(format!("{}: {} chicken_pose conflicts with headshots=only", mode.id, ctx));
    }
    if m.potato_mine.is_some()
        && (m.wood_build.is_some()
            || has_on_inspect
            || active_ghost.is_some()
            || m.suicide.is_some()
            || mode.world.death_explosion.is_some()
            || has_invis_rule
            || has_timed_body_scale_rule
            || state.modifiers.body_scale.is_some())
    {
        return Err(format!("{}: {} potato_mine conflicts with another exclusive state", mode.id, ctx));
    }
    if m.wood_build.is_some() && (m.knife_fan.is_some() || has_on_inspect) {
        return Err(format!("{}: {} wood_build conflicts with knife_fan or on_inspect", mode.id, ctx));
    }
    if m.grenade_launcher.is_some() && has_on_inspect {
        return Err(format!("{}: {} grenade_launcher conflicts with on_inspect", mode.id, ctx));
    }
    if m.devour.is_some() && (mode.world.win_condition != WinCondition::Native || mode.world.boss_battle.is_some() || m.potato_mine.is_some()) {
        return Err(format!(
            "{}: {} devour requires win_condition=native and cannot coexist with boss_battle or potato_mine",
            mode.id, ctx
        ));
    }
    if m.silent_footsteps && (m.chicken_pose.is_some() || mode.world.bomb.as_ref().is_some_and(|b| b.carrier_chicken.is_some())) {
        return Err(format!(
            "{}: {} silent_footsteps conflicts with self chicken form or carrier_chicken",
            mode.id, ctx
        ));
    }

    // Effective resolved rule mode-compatibility checks
    if mode.world.boss_battle.is_some() && active_rules().any(|r| r.iter_actions().into_iter().any(|a| matches!(a, RuleAction::Revive { .. }))) {
        return Err(format!("{}: {} boss_battle forbids revive rules", mode.id, ctx));
    }
    if active_rules().any(|r| {
        r.iter_actions()
            .into_iter()
            .any(|a| matches!(a, RuleAction::TemporaryTeamConversion { .. }))
    }) && (mode.world.win_condition != WinCondition::Native || mode.world.boss_battle.is_some() || mode.world.teammates_as_enemies == Some(true))
    {
        return Err(format!(
            "{}: {} temporary_team_conversion requires win_condition=native, no boss_battle, and teammates_as_enemies != true",
            mode.id, ctx
        ));
    }

    if is_warmup {
        if state.loadout.knives > 1 {
            return Err(format!("warmup ({ctx}) forbids loadout.knives > 1"));
        }
        if m.potato_mine.is_some() || m.chrono.is_some() || m.devour.is_some() {
            return Err(format!("warmup ({ctx}) forbids potato_mine, chrono, and devour"));
        }
        if m.big_head.is_some_and(|bh| matches!(bh.target, crate::BigHeadTarget::Solo { .. })) {
            return Err(format!("warmup ({ctx}) forbids big_head.target = solo"));
        }
        if active_rules().any(|r| r.iter_actions().into_iter().any(|a| a.is_warmup_forbidden_recipe_action())) {
            return Err(format!("warmup ({ctx}) forbids recipe event actions"));
        }
    }

    // Dependency checks (§7.4)
    if let Some(ref c) = m.chrono {
        let has_taser = state_has_taser(state, is_t);
        if c.stasis.is_some() && !has_taser {
            return Err(format!("{}: {} chrono.stasis requires 'taser' weapon candidate", mode.id, ctx));
        }
        if c.teleport.is_some() && (!has_taser || mode.world.taser_charge.is_none_or(|t| t <= 0.0)) {
            return Err(format!(
                "{}: {} chrono.teleport requires 'taser' candidate and world.taser_charge > 0",
                mode.id, ctx
            ));
        }
    }
    if m.dodgeball.is_some() && !state.loadout.weapons.contains_candidate("decoy") {
        return Err(format!("{}: {} dodgeball requires 'decoy' weapon candidate", mode.id, ctx));
    }
    if m.throwing_knives.is_some() && state.loadout.knives == 0 {
        return Err(format!("{}: {} throwing_knives requires loadout.knives >= 1", mode.id, ctx));
    }
    if active_rules().any(|r| {
        r.iter_actions().into_iter().any(|a| {
            matches!(
                a,
                RuleAction::GrantLoadout {
                    mode: super::rules::GrantLoadoutMode::UpgradeOne,
                    weapons: None,
                }
            )
        })
    }) && state.loadout.weapons.is_empty()
    {
        return Err(format!(
            "{}: {} grant_loadout(mode='upgrade_one') without inline weapons requires at least 1 spawn weapon candidate",
            mode.id, ctx
        ));
    }

    Ok(())
}

fn dedup_channel_items<'a>(items: &mut Vec<ChannelItem<'a>>, is_t: bool) {
    let mut seen: BTreeSet<(Option<MutatorKey>, PackConflictKey)> = BTreeSet::new();
    items.retain(|item| seen.insert((item.mutator_key, PackConflictKey::from_pack(item.pack, is_t))));
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct PackConflictKey {
    loadout_clear: Option<bool>,
    loadout_weapons_policy: u8,
    loadout_weapons_state: Option<Option<(bool, Vec<String>)>>,
    loadout_knives: Option<u8>,
    mod_body_scale_set: bool,
    mod_random_damage: u8,
    vis_translucent: u8,
    vis_ghost: u8,
    vis_third_person: u8,
    mechs: [u8; 12],
    chrono_state: Option<Option<(bool, bool)>>,
    big_head_solo: Option<bool>,
    rules_policy: u8,
    rules_cleared: bool,
    rule_entries: Vec<(Option<String>, u8, Vec<String>)>,
}

impl PackConflictKey {
    fn from_pack(pack: &CapabilityPack, is_t: bool) -> Self {
        use super::primitives::OptionalOverride;

        let loadout_weapons_policy = match pack.loadout.weapons_policy {
            super::loadout::WeaponsPolicy::Merge => 0,
            super::loadout::WeaponsPolicy::Replace => 1,
        };
        let loadout_weapons_state = pack.loadout.weapons.as_ref().map(|opt| {
            opt.as_ref().map(|plan| {
                let mut cands: Vec<String> = plan.candidates().map(str::to_owned).collect();
                cands.sort_unstable();
                cands.dedup();
                (plan.is_empty(), cands)
            })
        });
        let mod_body_scale_set = pack.modifier_layers.iter().any(|l| l.body_scale.is_some());
        let mod_random_damage = pack.modifier_layers.iter().fold(0u8, |acc, l| match l.random_damage {
            OptionalOverride::Unset => acc,
            OptionalOverride::Clear => 1,
            OptionalOverride::Value(_) => 2,
        });
        let vis_translucent = match pack.visual.rgba {
            OptionalOverride::Unset => 0,
            OptionalOverride::Clear => 1,
            OptionalOverride::Value(c) if c[3] < 255 => 2,
            OptionalOverride::Value(_) => 3,
        };
        let vis_ghost = match pack.visual.ghost {
            super::primitives::BoolOrStruct::Unset => 0,
            super::primitives::BoolOrStruct::Clear => 1,
            super::primitives::BoolOrStruct::Value(g) => match g.team_filter {
                super::visual::GhostTeamFilter::All => 2,
                super::visual::GhostTeamFilter::Terrorists => 3,
                super::visual::GhostTeamFilter::CounterTerrorists => 4,
            },
        };
        let vis_third_person = match pack.visual.third_person {
            OptionalOverride::Unset => 0,
            OptionalOverride::Clear => 1,
            OptionalOverride::Value(_) => 2,
        };
        let bool_opt = |b: Option<bool>| match b {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        };
        let ovr_code = |is_unset: bool, is_value: bool| -> u8 {
            if is_unset {
                0
            } else if is_value {
                2
            } else {
                1
            }
        };
        let m = &pack.mechanisms;
        let mechs = [
            bool_opt(m.autostrafe),
            bool_opt(m.silent_footsteps),
            ovr_code(m.chicken_pose.is_unset(), matches!(m.chicken_pose, OptionalOverride::Value(_))),
            ovr_code(m.potato_mine.is_unset(), matches!(m.potato_mine, OptionalOverride::Value(_))),
            ovr_code(m.wood_build.is_unset(), matches!(m.wood_build, OptionalOverride::Value(_))),
            ovr_code(m.knife_fan.is_unset(), matches!(m.knife_fan, OptionalOverride::Value(_))),
            ovr_code(m.grenade_launcher.is_unset(), matches!(m.grenade_launcher, OptionalOverride::Value(_))),
            ovr_code(m.suicide.is_unset(), matches!(m.suicide, OptionalOverride::Value(_))),
            ovr_code(m.dodgeball.is_unset(), matches!(m.dodgeball, OptionalOverride::Value(_))),
            ovr_code(m.throwing_knives.is_unset(), matches!(m.throwing_knives, OptionalOverride::Value(_))),
            ovr_code(m.big_head.is_unset(), matches!(m.big_head, OptionalOverride::Value(_))),
            ovr_code(m.devour.is_unset(), matches!(m.devour, OptionalOverride::Value(_))),
        ];
        let chrono_state = match m.chrono {
            OptionalOverride::Unset => None,
            OptionalOverride::Clear => Some(None),
            OptionalOverride::Value(c) => Some(Some((c.stasis.is_some(), c.teleport.is_some()))),
        };
        let big_head_solo = match m.big_head {
            OptionalOverride::Unset => None,
            OptionalOverride::Clear => Some(false),
            OptionalOverride::Value(b) => Some(matches!(b.target, crate::BigHeadTarget::Solo { .. })),
        };
        let rules_policy = match pack.rules_policy {
            super::rules::RulesPolicy::Merge => 0,
            super::rules::RulesPolicy::Replace => 1,
        };
        let mut by_slot: BTreeMap<Option<String>, (u8, BTreeSet<String>)> = BTreeMap::new();
        for rule in &pack.rules {
            let entry = by_slot.entry(rule.slot.clone()).or_default();
            if !rule.is_active_for_team(is_t) {
                continue;
            }
            if matches!(rule.when, RuleTrigger::OnInspect { .. }) {
                entry.0 |= 1 << 0;
            }
            for action in rule.iter_actions() {
                match action {
                    RuleAction::VisualInvisibility { .. } => entry.0 |= 1 << 1,
                    RuleAction::BodyScale(_) => entry.0 |= 1 << 2,
                    RuleAction::Revive { .. } => entry.0 |= 1 << 3,
                    RuleAction::TemporaryTeamConversion { .. } => entry.0 |= 1 << 4,
                    RuleAction::GrantLoadout {
                        mode: super::rules::GrantLoadoutMode::UpgradeOne,
                        weapons: None,
                    } => entry.0 |= 1 << 5,
                    RuleAction::GrantLoadout { weapons: Some(w), .. } if w.contains_candidate("taser") => entry.0 |= 1 << 6,
                    RuleAction::ApplyPreset {
                        target: SelfOrEnemyTarget::Actor,
                        preset,
                        ..
                    } => {
                        entry.1.insert(preset.clone());
                    }
                    _ => {}
                }
                if action.is_warmup_forbidden_recipe_action() {
                    entry.0 |= 1 << 7;
                }
            }
        }
        let rule_entries = by_slot
            .into_iter()
            .map(|(slot, (flags, presets))| (slot, flags, presets.into_iter().collect()))
            .collect();

        Self {
            loadout_clear: pack.loadout.clear,
            loadout_weapons_policy,
            loadout_weapons_state,
            loadout_knives: pack.loadout.knives,
            mod_body_scale_set,
            mod_random_damage,
            vis_translucent,
            vis_ghost,
            vis_third_person,
            mechs,
            chrono_state,
            big_head_solo,
            rules_policy,
            rules_cleared: pack.rules_cleared,
            rule_entries,
        }
    }
}

fn expand_mutator_candidates<'a>(muts: &super::world::WorldMutatorsSettings, config: &'a Config) -> (Vec<&'a Preset>, usize) {
    let mut presets = Vec::new();
    let mut world_count = 0;
    for candidate in world_candidates(muts, config) {
        match candidate {
            WorldCandidate::Player(preset) => presets.push(preset),
            WorldCandidate::World(_) => world_count += 1,
        }
    }
    (presets, world_count)
}

fn expand_pool_positive<'a>(pool: &'a [PoolEntry], config: &'a Config) -> Vec<ChannelItem<'a>> {
    pool_candidates(pool, &config.presets, &[], &[])
        .into_iter()
        .map(|candidate| ChannelItem {
            label: candidate.id(),
            mutator_key: None,
            pack: candidate.pack(),
        })
        .collect()
}

fn expand_entries_for_grant<'a>(grant: &GrantChannel, pool: &'a [PoolEntry], config: &'a Config) -> Vec<ChannelItem<'a>> {
    pool_candidates(pool, &config.presets, &grant.exclude_presets, &grant.exclude_tags)
        .into_iter()
        .map(|candidate| ChannelItem {
            label: candidate.id(),
            mutator_key: candidate.mutator_key(),
            pack: candidate.pack(),
        })
        .collect()
}
