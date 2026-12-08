// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    AbilityStep, EventLifeLimit, HurtSource, InspectWeapon, LethalSource, Mode, RecipeStep, Relocation, RingLanding, SpatialTarget, TeamRelation,
    ViewTurnTarget,
};
use serde_json::{Value, json};

pub(super) fn mode_rules(mode: &Mode) -> Vec<Value> {
    let mut rules = Vec::new();
    if let Some(upgrade) = &mode.kill_loadout {
        let weapons: Vec<_> = upgrade.weapons.as_ref().map_or_else(
            || mode.weapons_candidates().collect(),
            |weapons| weapons.iter().map(String::as_str).collect(),
        );
        rules.push(json!({
            "id": "kill_loadout", "when": {"trigger": "on_kill"},
            "do": [{"action": "grant_loadout", "mode": "upgrade_one", "weapons": weapons}],
        }));
    }
    for (id, trigger, enabled, real_client_only) in [
        ("spawn_protection", "on_spawn", mode.spawn_protection, false),
        ("kill_protection", "on_kill", mode.kill_protection, true),
    ] {
        if enabled {
            rules.push(json!({
                "id": id, "when": {"trigger": trigger},
                "do": [{"action": "invulnerable", "duration_seconds": 0.5, "clear_on_attack": false, "real_client_only": real_client_only}],
            }));
        }
    }
    let t = &mode.triggers;
    let mut add = |when: Value, recipe: &str, chance: u8, cooldown: f32, uses: Option<u32>| {
        let branches: Vec<_> = mode.recipes[recipe]
            .iter()
            .map(|branch| {
                let actions: Vec<_> = branch.steps.iter().map(|&step| action(mode, step)).collect();
                json!({"id": branch.id, "weight": branch.weight, "do": actions})
            })
            .collect();
        let needs_target = when["trigger"] == "on_interval";
        let mut rule = json!({
            "id": when["trigger"], "when": when, "chance": f32::from(chance) / 100.0,
            "cooldown_seconds": cooldown, "uses_per_life": uses, "do": {"pick_branch": branches},
        });
        if needs_target {
            rule["if"] = json!({"target_present": true});
        }
        rules.push(rule);
    };
    if let Some(t) = &t.inspect {
        let with = match t.with {
            InspectWeapon::Knife => "knife",
            InspectWeapon::AnyWeapon => "any_weapon",
        };
        add(
            json!({"trigger": "on_inspect", "with": with}),
            &t.recipe,
            100,
            t.cooldown_seconds,
            t.uses_per_life.maximum(),
        );
    }
    if let Some(t) = &t.on_hurt {
        add(
            json!({"trigger": "on_hurt", "source": source(t.source)}),
            &t.recipe,
            t.chance_percent,
            t.cooldown_seconds,
            t.uses_per_life.maximum(),
        );
    }
    if let Some(t) = &t.on_lethal {
        let sources: Vec<_> = t
            .sources
            .iter()
            .map(|source| match source {
                LethalSource::EnemyDamage => "enemy_damage",
                LethalSource::Fall => "fall",
                LethalSource::Burn => "burn",
            })
            .collect();
        add(
            json!({"trigger": "on_lethal", "sources": sources}),
            &t.recipe,
            100,
            t.cooldown_seconds,
            Some(t.uses_per_life.get()),
        );
    }
    if let Some(t) = &t.on_fire {
        add(
            json!({"trigger": "on_fire"}),
            &t.recipe,
            t.chance_percent,
            t.cooldown_seconds,
            event_life_limit(t.uses_per_life),
        );
    }
    if let Some(t) = &t.on_hit {
        add(
            json!({"trigger": "on_hit", "source": source(t.source)}),
            &t.recipe,
            t.chance_percent,
            t.cooldown_seconds,
            event_life_limit(t.uses_per_life),
        );
    }
    if let Some(t) = &t.interval {
        let team = match t.team_relation {
            TeamRelation::Any => "any",
            TeamRelation::Ally => "ally",
            TeamRelation::Enemy => "enemy",
        };
        add(
            json!({"trigger": "on_interval", "interval_seconds": t.interval_seconds, "team_relation": team}),
            &t.recipe,
            100,
            t.cooldown_seconds,
            event_life_limit(t.uses_per_life),
        );
    }
    if let Some(s) = mode.weapon_on_fire {
        rules.push(json!({
            "id": "weapon_on_fire", "when": {"trigger": "on_fire"}, "chance": s.chance, "cooldown_seconds": s.cooldown_seconds,
            "do": [{"action": "disarm_or_switch_weapon", "switch_weight": s.switch_weight, "drop_weight": s.drop_weight}],
        }));
    }
    rules
}

fn event_life_limit(limit: EventLifeLimit) -> Option<u32> {
    match limit {
        EventLifeLimit::Limited(limit) => Some(limit.get()),
        EventLifeLimit::Unlimited(()) => None,
    }
}

fn source(source: HurtSource) -> &'static str {
    match source {
        HurtSource::DirectFirearm => "direct_firearm",
        HurtSource::EnemyDamage => "enemy_damage",
    }
}

fn ring(value: RingLanding) -> Value {
    json!({"radius_units": value.radius_units, "floor_probe_units": value.floor_probe_units, "candidate_count": value.candidate_count})
}

fn action(mode: &Mode, step: RecipeStep) -> Value {
    match step.resolve(mode).expect("validated recipe action") {
        AbilityStep::Rewind(s) => json!({"action": "temporal_rewind", "seconds_ago": s.seconds_ago, "leave_chicken": s.leave_chicken}),
        AbilityStep::Transfer(route) => match route {
            Relocation::BehindTarget => json!({"action": "spatial_transfer", "target": "enemy", "route": "behind_target"}),
            Relocation::Swap => json!({"action": "spatial_transfer", "target": "enemy", "route": "swap"}),
            Relocation::BulletImpact(s) => json!({
                "action": "spatial_transfer", "target": "self", "route": "bullet_impact",
                "bullet_impact": {"max_distance_units": s.max_distance_units, "floor_probe_units": s.floor_probe_units},
            }),
            Relocation::NearOrigin(s) => json!({"action": "spatial_transfer", "target": "self", "route": "near_origin", "near_origin": ring(s)}),
            Relocation::NearPlayer(s, target) => json!({
                "action": "spatial_transfer", "target": if target == SpatialTarget::Other { "other" } else { "enemy" },
                "route": "near_player", "near_player": ring(s),
            }),
        },
        AbilityStep::Hold(s) => json!({
            "action": "target_control", "effect": "hold", "duration_seconds": s.duration_seconds, "movement": s.movement, "fire": s.fire,
        }),
        AbilityStep::ArmKnifeStrike(seconds) => json!({"action": "target_control", "effect": "arm_knife_strike", "strike_window_seconds": seconds}),
        AbilityStep::Chicken(seconds) => json!({"action": "temporary_chicken", "duration_seconds": seconds}),
        AbilityStep::WorldChicken(s) => json!({
            "action": "world_chicken", "target": "enemy", "placement": ring(s.placement),
            "ttl_seconds": s.ttl_seconds, "max_owned": s.max_owned, "max_total_world": s.max_total_world,
        }),
        AbilityStep::BodyScale(s) => json!({"action": "body_scale", "scale": s.scale, "duration_seconds": s.duration_seconds}),
        AbilityStep::ViewTurn(s, target) => json!({
            "action": "view_turn", "yaw_delta_degrees": s.yaw_delta_degrees,
            "target": match target { ViewTurnTarget::Actor => "self", ViewTurnTarget::Enemy => "enemy", ViewTurnTarget::Both => "both" },
        }),
        AbilityStep::TeamConversion(seconds) => json!({"action": "temporary_team_conversion", "duration_seconds": seconds}),
        AbilityStep::Invisibility(seconds) => json!({"action": "visual_invisibility", "duration_seconds": seconds}),
    }
}
