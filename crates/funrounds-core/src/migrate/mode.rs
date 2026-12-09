// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{leaf, put, range, rules};
use crate::{
    AttributeValue, GhostSettings, Mode, PeriodicDistribution, PeriodicSetting, RespawnTiming, TeamFilter, WorldScalePolicy, equipment::WeaponDraw,
};
use serde::Serialize;
use serde_json::{Value, json};

pub(super) fn convert(mode: &Mode, raw: &Value, defaults: &Value, warmup: bool, has_chickens: bool) -> Value {
    let mut output = project(mode, raw, defaults, warmup, has_chickens);
    if !warmup {
        for key in ["id", "enabled", "name", "name_key", "description", "description_key"] {
            put(&mut output, key, raw.get(key).cloned());
        }
    }
    let event_rules = rules::mode_rules(mode);
    if !event_rules.is_empty() {
        output["base"]["rules"] = json!(event_rules);
    } else {
        copy_clear(&mut output["base"], "rules", raw, defaults, "/triggers");
    }
    output
}

pub(super) fn project(mode: &Mode, raw: &Value, defaults: &Value, warmup: bool, has_chickens: bool) -> Value {
    let mut output = json!({
        "world": world(mode, raw, defaults),
        "base": {
            "modifiers": modifiers(mode, raw, defaults),
            "visual": {
                "hud": {
                    "hide_all": mode.hide_all_hud, "hide_radar": mode.hide_radar,
                    "hide_crosshair": mode.hide_crosshair,
                }
            },
            "mechanisms": mechanisms(mode, raw, defaults),
            "loadout": {},
        },
        "teams": {},
    });
    // v1's population switch is effective only with the top-level chicken config.
    output["world"]["ordinary_chickens"] = json!(has_chickens && mode.ordinary_chickens);
    loadout(mode, raw, defaults, &mut output);

    if mode.color.is_some() || mode.translucent {
        let [r, g, b] = mode.color.unwrap_or([255; 3]);
        output["base"]["visual"]["rgba"] = json!([r, g, b, if mode.translucent { 127 } else { 255 }]);
    } else {
        copy_clear(&mut output["base"]["visual"], "rgba", raw, defaults, "/visual/color");
    }
    put(&mut output["base"]["visual"], "fov", optional(mode.fov, raw, defaults, "/visual/fov"));
    if let Some(value) = mode.hide_player_identification {
        output["base"]["visual"]["hud"]["hide_player_identification"] = json!(value);
        output["world"]["teamid_overhead"] = json!(!value);
    }
    if let Some(third) = mode.third_person {
        output["base"]["visual"]["third_person"] = json!({
            "distance": third.distance, "follow_eyes": third.follow_eyes,
            "clip_camera_offset": third.clip_camera_offset, "return_strength": third.return_strength,
        });
    } else {
        copy_clear(&mut output["base"]["visual"], "third_person", raw, defaults, "/visual/third_person");
    }
    if let Some(value) = mode.ghost {
        if value.team == TeamFilter::None {
            output["base"]["visual"]["ghost"] = json!(false);
        } else {
            for_team(&mut output, value.team, "visual", "ghost", ghost(value, false));
            if mode.teammates_as_enemies != Some(true) {
                match value.team {
                    TeamFilter::Terrorists => output["world"]["team_names"] = json!({"t": "潜伏者", "ct": "保卫者"}),
                    TeamFilter::CounterTerrorists => output["world"]["team_names"] = json!({"t": "保卫者", "ct": "潜伏者"}),
                    _ => {}
                }
            }
        }
    } else {
        copy_clear(&mut output["base"]["visual"], "ghost", raw, defaults, "/visual/ghost");
    }

    if let Some(team) = mode.random_spawn {
        output["world"]["random_spawn"] = json!(team_name(team));
        output["base"]["mechanisms"]["random_spawn"] = json!(team == TeamFilter::All);
        if matches!(team, TeamFilter::Terrorists | TeamFilter::CounterTerrorists) {
            for_team(&mut output, team, "mechanisms", "random_spawn", json!(true));
        }
    } else {
        copy_clear(&mut output["world"], "random_spawn", raw, defaults, "/rules/random_spawn");
    }
    if mode.boss_battle.is_some() {
        output["world"]["boss_battle"]["ct_respawn"] = mode
            .respawn
            .filter(|respawn| respawn.team.matches(3))
            .map_or(json!(false), |respawn| timing(respawn.timing));
    } else {
        if warmup {
            // The independent v2 warmup baseline has an all-player 1 s respawn.
            output["base"]["mechanisms"]["respawn"] = json!(false);
        }
        if let Some(respawn) = mode.respawn {
            for_team(&mut output, respawn.team, "mechanisms", "respawn", timing(respawn.timing));
        } else {
            copy_clear(&mut output["base"]["mechanisms"], "respawn", raw, defaults, "/rules/respawn");
        }
    }
    if let Some(mine) = mode.potato_mine {
        for_team(
            &mut output,
            mine.team,
            "mechanisms",
            "potato_mine",
            json!({
                "arm_seconds": mine.arm_seconds, "trigger_teammates": mine.trigger_teammates,
                "radius": mine.radius, "damage": mine.damage,
            }),
        );
    } else {
        copy_clear(&mut output["base"]["mechanisms"], "potato_mine", raw, defaults, "/abilities/potato_mine");
    }
    output
}

fn for_team(output: &mut Value, filter: TeamFilter, section: &str, key: &str, value: Value) {
    let pack = match filter {
        TeamFilter::All => &mut output["base"],
        TeamFilter::Terrorists => &mut output["teams"]["t"],
        TeamFilter::CounterTerrorists => &mut output["teams"]["ct"],
        TeamFilter::None => return,
    };
    pack[section][key] = value;
}

fn team_name(team: TeamFilter) -> &'static str {
    match team {
        TeamFilter::None => "none",
        TeamFilter::All => "all",
        TeamFilter::Terrorists => "terrorists",
        TeamFilter::CounterTerrorists => "counter_terrorists",
    }
}

fn timing(value: RespawnTiming) -> Value {
    match value {
        RespawnTiming::Delay(seconds) => json!({"delay_seconds": seconds}),
        RespawnTiming::Wave(seconds) => json!({"wave_seconds": seconds}),
    }
}

pub(super) fn ghost(value: GhostSettings, with_team: bool) -> Value {
    if value.team == TeamFilter::None {
        return json!(false);
    }
    let mut out = json!({
        "speed_multiplier": value.speed_multiplier, "crouch_alpha": value.crouch_alpha,
        "normal_alpha": value.normal_alpha,
        "speed_reveal_full": value.speed_reveal_full, "reveal_delay": value.reveal_delay,
        "breath_interval": value.breath_interval, "breath_distance": value.breath_distance,
    });
    if with_team && value.team != TeamFilter::All {
        out["team_filter"] = json!(team_name(value.team));
    }
    out
}

fn optional<T: Serialize>(value: Option<T>, raw: &Value, defaults: &Value, path: &str) -> Option<Value> {
    value.map(|x| json!(x)).or_else(|| clear(raw, defaults, path))
}

fn clear(raw: &Value, defaults: &Value, path: &str) -> Option<Value> {
    leaf(raw, defaults, path).filter(|value| value.is_null() || **value == false).cloned()
}

fn copy_clear(target: &mut Value, key: &str, raw: &Value, defaults: &Value, path: &str) {
    put(target, key, clear(raw, defaults, path));
}

fn world(m: &Mode, raw: &Value, defaults: &Value) -> Value {
    let mut world = json!({
        "block_c4_plant": m.block_c4_plant,
        "c4_buy": m.c4_buy, "reload_sync": m.reload_sync,
        "player_ground_as_world": m.player_ground_as_world, "trampoline": m.trampoline,
        "world_scale": {
            "dropped_weapon": world_scale(m.world_scale.dropped_weapon),
            "planted_c4": world_scale(m.world_scale.planted_c4),
            "c4_chicken": world_scale(m.world_scale.c4_chicken),
        },
    });
    macro_rules! optional_fields {
        ($($section:literal : $field:ident),* $(,)?) => { $(
            put(&mut world, stringify!($field), optional(m.$field, raw, defaults, concat!("/", $section, "/", stringify!($field))));
        )* };
    }
    optional_fields!(
        "combat": taser_charge, "combat": inferno_damage, "combat": friendly_fire_scale, "combat": shoot_dropped_grenades,
        "combat/recoil": no_spread, "combat/recoil": view_punch_decay,
        "movement": friction, "movement": time_scale, "movement": ground_acceleration, "movement": ground_reverse, "movement": bounce,
        "loadout": drop_weapons, "loadout": drop_grenades,
        "rules": teammates_as_enemies, "rules": c4_count,
        "economy": buy_time, "economy": buy_limit, "economy": round_money_floor, "abilities": chicken_eating,
    );
    for (target, source) in [
        ("round_bgm_cue", "/round_bgm_cue"),
        ("bunnyhop_convar", "/movement/bunnyhop"),
        ("buy_access", "/economy/buy_access"),
        ("buy_anywhere", "/economy/buy_anywhere"),
        ("win_condition", "/rules/win_condition"),
        ("round_respawn", "/rules/round_respawn"),
        ("random_grenade_fuse", "/abilities/random_grenade_fuse"),
    ] {
        put(&mut world, target, leaf(raw, defaults, source).cloned());
    }
    match m.self_damage {
        Some(crate::SelfDamage::MissPenalty) => world["self_damage"] = json!({"kind": "miss_penalty"}),
        Some(crate::SelfDamage::Native { amount }) => world["self_damage"] = json!({"kind": "native", "amount": amount}),
        None => copy_clear(&mut world, "self_damage", raw, defaults, "/combat/self_damage"),
    }
    for (key, value, is_speed) in [
        ("periodic_speed", &m.periodic_speed, true),
        ("periodic_gravity", &m.periodic_gravity, false),
    ] {
        put(
            &mut world,
            key,
            value
                .as_ref()
                .map(|x| periodic(x, is_speed))
                .or_else(|| clear(raw, defaults, &format!("/movement/{key}"))),
        );
    }
    if let Some(bomb) = &m.bomb {
        use crate::{BombKind, CarrierDeathPolicy, PlantTime};
        let kind = match bomb.kind {
            BombKind::Native => "native",
            BombKind::Chicken => "chicken",
            BombKind::Carry => "carry",
        };
        let plant = match bomb.plant_time {
            PlantTime::Seconds(seconds) => json!(seconds),
            PlantTime::Random => json!([range(2.0, 5.0, 71), range(0.0, 3.0, 15), range(3.0, 30.0, 15)]),
        };
        let mut value = json!({
            "kind": kind, "plant_time": plant, "explode_time": bomb.explode_time,
            "defuse_kit_time": bomb.defuse_kit_time, "defuse_time": bomb.defuse_time, "bounce": bomb.bounce,
        });
        if let Some(carrier) = bomb.carrier_chicken {
            let death = match carrier.on_carrier_death {
                CarrierDeathPolicy::Fixed(crate::CarrierDeathOutcome::Blast) => json!("blast"),
                CarrierDeathPolicy::Fixed(crate::CarrierDeathOutcome::DropInstantDefuse) => json!("drop_instant_defuse"),
                CarrierDeathPolicy::Weighted(weights) => json!({"blast": weights.blast, "drop_instant_defuse": weights.drop_instant_defuse}),
            };
            value["carrier_chicken"] = json!({"on_carrier_death": death});
        }
        world["bomb"] = value;
    } else {
        copy_clear(&mut world, "bomb", raw, defaults, "/rules/bomb");
    }
    if let Some(bb) = m.boss_battle {
        world["boss_battle"] = json!({
            "count": bb.count,
            "post_boss_outcome": match bb.post_boss_outcome { crate::PostBossOutcome::Ffa => "ffa", crate::PostBossOutcome::CtWin => "ct_win" },
        });
    }
    if let Some(evolution) = &m.boss_evolution {
        world["boss_evolution"] = json!({
            "threshold_hp": match evolution.threshold_hp {
                crate::BossThreshold::Fixed(value) => json!(value),
                crate::BossThreshold::Scaled { per_alive_player } => json!({"per_alive_player": per_alive_player}),
            },
            "heal_interval_seconds": crate::BOSS_EVOLUTION_INTERVAL,
            "incumbent_heal": 75, "challenger_heal": 50,
        });
        put(
            &mut world["boss_evolution"],
            "random_damage",
            evolution.random_damage.as_ref().map(crate::RandomDamageSettings::to_config_value),
        );
    }
    if m.death_explosion.enabled() {
        world["death_explosion"] = json!({"t": m.death_explosion.t, "ct": m.death_explosion.ct});
    }
    if let Some(s) = m.hegrenade_impulse {
        world["hegrenade_impulse"] = json!({"impulse": s.impulse});
    } else {
        copy_clear(&mut world, "hegrenade_impulse", raw, defaults, "/abilities/hegrenade_impulse");
    }
    if let Some(s) = &m.proximity_fuse {
        world["proximity_fuse"] = json!({"radius": s.radius, "delay_seconds": s.delay_seconds, "grenades": s.grenades.iter().map(|grenade| grenade.item_id()).collect::<Vec<_>>()});
    } else {
        copy_clear(&mut world, "proximity_fuse", raw, defaults, "/abilities/proximity_fuse");
    }
    if let Some(s) = m.grenade_guidance {
        world["grenade_guidance"] = json!({
            "grenades": s.grenades.iter().map(|grenade| grenade.item_id()).collect::<Vec<_>>(),
            "range": s.range, "turn_rate_degrees_per_second": s.turn_rate_degrees_per_second,
            "max_speed": s.max_speed, "max_guidance_seconds": s.max_guidance_seconds,
        });
    } else {
        copy_clear(&mut world, "grenade_guidance", raw, defaults, "/abilities/grenade_guidance");
    }
    if let Some(s) = m.grenade_rain {
        world["grenade_rain"] = json!({
            "grenades": s.grenades.iter().map(|grenade| grenade.item_id()).collect::<Vec<_>>(),
            "interval_seconds": s.interval_seconds, "targets": s.targets, "fall_speed": s.fall_speed,
            "attribution": match s.attribution { crate::GrenadeRainAttribution::World => "world", crate::GrenadeRainAttribution::Target => "self" },
            "force_self_damage": s.force_self_damage,
        });
    } else {
        copy_clear(&mut world, "grenade_rain", raw, defaults, "/abilities/grenade_rain");
    }
    if let Some(s) = &m.football {
        world["football"] = json!({"reset_drop_height": s.reset_drop_height, "goal_grace_seconds": s.goal_grace_seconds});
        // Both versions replace the map and automatic-site plans as whole leaves.
        for key in ["maps", "auto"] {
            put(
                &mut world["football"],
                key,
                leaf(raw, defaults, &format!("/abilities/football/{key}")).cloned(),
            );
        }
    } else {
        copy_clear(&mut world, "football", raw, defaults, "/abilities/football");
    }
    world
}

fn world_scale(policy: WorldScalePolicy) -> Value {
    match policy {
        WorldScalePolicy::Disabled => json!(false),
        WorldScalePolicy::Legacy => json!([range(0.75, 3.0, 3), range(0.5, 0.75, 1), range(3.0, 15.0, 1)]),
        WorldScalePolicy::Range { min, max } => json!({"min": min, "max": max}),
    }
}

fn periodic(value: &PeriodicSetting, speed: bool) -> Value {
    let draw = match &value.distribution {
        PeriodicDistribution::Tiers(values) => json!(values.iter().map(|value| json!({"value": value})).collect::<Vec<_>>()),
        PeriodicDistribution::Range { min, max } => json!({"min": min, "max": max}),
        PeriodicDistribution::Legacy if speed => json!([
            {"value": 0.3, "weight": 1}, {"value": 0.7, "weight": 1}, {"min": 1.0, "max": 10.0, "integer": true, "weight": 4}
        ]),
        PeriodicDistribution::Legacy => json!({"min": 0.001, "max": 4.0}),
    };
    json!({"interval_seconds": value.interval_seconds, "draw": draw})
}

pub(super) fn attribute<T: Serialize>(value: AttributeValue<T>) -> Value {
    match value {
        AttributeValue::Fixed(value) => json!(value),
        AttributeValue::Range(value) => json!({"min": value.min, "max": value.max}),
    }
}

fn modifiers(m: &Mode, raw: &Value, defaults: &Value) -> Value {
    let mut modifiers = json!({
        "speed": {"mul": m.speed}, "gravity": {"mul": m.gravity}, "damage_multiplier": {"mul": m.damage.multiplier},
        "health": {"set": attribute(m.health)}, "armor": {"set": attribute(m.armor)},
        "helmet": leaf(raw, defaults, "/stats/helmet").cloned().unwrap_or(json!("from_armor")),
        "healing_cap_base_multiple": {"mul": m.healing_cap_base_multiple},
        "headshots": leaf(raw, defaults, "/combat/headshots").cloned().unwrap_or(json!("normal")),
        "helmet_headshot_block_percent": m.helmet_headshot_block_percent,
    });
    for (key, value) in [
        ("fall_damage_scale", m.fall_damage_scale.map(f64::from)),
        ("recoil_view_scale", m.recoil_view.map(f64::from)),
        ("recoil_impulse_scale", m.recoil_impulse.map(f64::from)),
        ("fire_rate", m.fire_rate),
    ] {
        put(&mut modifiers, key, value.map(|value| json!({"mul": value})));
    }
    if !m.damage.weapons.is_empty() {
        modifiers["weapon_damage"] = json!(m.damage.weapons.0);
    } else {
        copy_clear(&mut modifiers, "weapon_damage", raw, defaults, "/combat/damage/weapons");
    }
    if let Some(value) = &m.damage.random {
        modifiers["random_damage"] = value.to_config_value();
    } else {
        copy_clear(&mut modifiers, "random_damage", raw, defaults, "/combat/damage/random");
    }
    modifiers
}

fn mechanisms(m: &Mode, raw: &Value, defaults: &Value) -> Value {
    let mut out = json!({
        "autostrafe": m.autostrafe, "wall_hang": m.wall_hang, "no_team_flash": m.no_team_flash,
        "lifesteal": m.lifesteal, "energy_shield": m.energy_shield, "delayed_damage": m.delayed_damage,
        "no_scope": m.no_scope, "suicide": m.suicide, "dodgeball": m.dodgeball,
        "throwing_knives": m.throwing_knives, "medical_smoke": m.medical_smoke, "chicken_pose": m.chicken_pose,
        "self_push": match m.self_push {
            crate::SelfPush::Forced => json!("forced"),
            crate::SelfPush::Preference(enabled) => json!(enabled),
        },
    });
    put(
        &mut out,
        "reflect_damage",
        optional(m.reflect_damage, raw, defaults, "/combat/reflect_damage"),
    );
    put(
        &mut out,
        "teamkill_limit",
        optional(m.teamkill_limit, raw, defaults, "/combat/teamkill_limit"),
    );
    for key in ["knife_bullet_parry", "knife_fan", "grenade_launcher", "wood_build"] {
        put(&mut out, key, leaf(raw, defaults, &format!("/abilities/{key}")).cloned());
    }
    if let Some(s) = m.money_income {
        out["money_income"] = json!({"interval_seconds": s.interval, "amount": s.amount});
    } else {
        copy_clear(&mut out, "money_income", raw, defaults, "/economy/money_income");
    }
    if m.health_speed || m.health_damage {
        let s = &m.health_curve;
        out["health_curve"] = json!({
            "speed": m.health_speed, "damage": m.health_damage, "growth_step_percent": s.growth_step_percent,
            "bands": s.bands.iter().map(|b| json!({"below_percent": b.below_percent, "damage": b.damage, "speed": b.speed})).collect::<Vec<_>>(),
            "high_damage": s.high_damage, "high_speed": s.high_speed, "damage_increment": s.damage_increment,
            "speed_increment": s.speed_increment, "damage_cap": s.damage_cap, "speed_cap": s.speed_cap,
        });
    } else if leaf(raw, defaults, "/stats/health_speed").is_some() || leaf(raw, defaults, "/stats/health_damage").is_some() {
        out["health_curve"] = json!(false);
    }
    if m.health_decay {
        let s = m.health_decay_settings;
        out["health_decay"] = json!({"interval": s.interval, "percent": s.percent, "floor_percent": s.floor_percent});
    } else if leaf(raw, defaults, "/stats/health_decay").is_some() {
        out["health_decay"] = json!(false);
    }
    if m.chrono || m.weapon_mode_switch || m.temporal_stasis.is_some() {
        out["chrono"] = json!({"teleport": m.chrono, "mode_switch": m.weapon_mode_switch});
        if let Some(s) = m.temporal_stasis {
            out["chrono"]["stasis"] = json!({
                "max_distance": s.max_distance, "min_duration": s.min_duration, "max_duration": s.max_duration,
                "caster_speed_multiplier": s.caster_speed_multiplier,
            });
        }
    }
    macro_rules! materialize {
        ($field:ident, $section:literal, $($part:ident),+) => {
            if let Some(settings) = &m.$field {
                out[stringify!($field)] = json!({ $(stringify!($part): settings.$part),+ });
            } else {
                copy_clear(&mut out, stringify!($field), raw, defaults, concat!("/", $section, "/", stringify!($field)));
            }
        };
    }
    materialize!(grapple, "movement", max_distance, max_speed, pull_gain);
    materialize!(afterburn, "abilities", duration_seconds, damage_fraction, minimum_damage);
    materialize!(
        dont_stop,
        "abilities",
        minimum_horizontal_speed,
        grace_seconds,
        damage_interval_seconds,
        damage
    );
    materialize!(
        hot_floor,
        "abilities",
        grounded_seconds,
        damage_interval_seconds,
        damage,
        ignite_after_seconds,
        burn_duration_seconds,
        burn_damage_fraction,
        burn_minimum_damage
    );
    materialize!(long_flash, "abilities", duration_multiplier, duration_cap_seconds);
    materialize!(
        weapon_charge,
        "abilities",
        hold_seconds,
        particle_feedback,
        charge_particle,
        fire_particle,
        charge_particle_interval,
        charge_sound_cue,
        fire_sound_cue
    );
    if let Some(s) = m.big_head {
        let target = match s.target {
            crate::BigHeadTarget::All {} => json!({"kind": "all"}),
            crate::BigHeadTarget::Solo { scale } => json!({"kind": "solo", "scale": scale}),
        };
        out["big_head"] = json!({"chance": s.chance, "min_scale": s.min_scale, "max_scale": s.max_scale, "target": target});
    } else {
        copy_clear(&mut out, "big_head", raw, defaults, "/abilities/big_head");
    }
    if let Some(s) = m.explosive_bullets {
        out["explosive_bullets"] = json!({"cooldown_seconds": s.cooldown_seconds, "damage": attribute(s.damage), "radius": attribute(s.radius)});
    } else {
        copy_clear(&mut out, "explosive_bullets", raw, defaults, "/abilities/explosive_bullets");
    }
    if let Some(s) = m.regeneration {
        out["regeneration"] = json!({"delay_seconds": s.delay_seconds, "interval_seconds": s.interval_seconds});
        healing(&mut out["regeneration"], s.heal);
    } else {
        copy_clear(&mut out, "regeneration", raw, defaults, "/abilities/regeneration");
    }
    if let Some(s) = m.chicken_aura {
        out["chicken_aura"] = json!({"radius": s.radius, "interval_seconds": s.interval_seconds});
        healing(&mut out["chicken_aura"], s.heal);
    } else {
        copy_clear(&mut out, "chicken_aura", raw, defaults, "/abilities/chicken_aura");
    }
    if let Some(s) = m.friendly_fire_heal {
        out["friendly_fire_heal"] = match s.kind {
            crate::FriendlyFireHealKind::Fixed { amount } => json!({"kind": "fixed", "amount": amount}),
            crate::FriendlyFireHealKind::DamageRatio { ratio } => json!({"kind": "damage_ratio", "ratio": ratio}),
        };
    } else {
        copy_clear(&mut out, "friendly_fire_heal", raw, defaults, "/abilities/friendly_fire_heal");
    }
    out
}

fn healing(out: &mut Value, value: crate::HealingAmount) {
    match value {
        crate::HealingAmount::Fixed(value) => out["heal"] = json!(value),
        crate::HealingAmount::Percent(value) => out["heal_percent"] = json!(value),
    }
}

fn loadout(m: &Mode, raw: &Value, defaults: &Value, output: &mut Value) {
    let draw = if m.weapons.per_spawn {
        "per_spawn"
    } else if leaf(raw, defaults, "/loadout/weapons").and_then(|value| value.get("per_player")) == Some(&Value::Bool(true)) {
        "per_player"
    } else {
        "shared"
    };
    let plan = if m.weapons.is_empty() {
        json!([])
    } else {
        let picks: Vec<_> = m
            .weapons
            .pick
            .iter()
            .map(|pick| match pick.draw {
                WeaponDraw::PerSlot => json!({"from": pick.from, "per_slot": true}),
                WeaponDraw::Count { count, distinct_slots } => json!({"from": pick.from, "count": count, "distinct_slots": distinct_slots}),
            })
            .collect();
        let mut plan = json!({"give": m.weapons.give, "pick": picks, "draw": draw});
        if draw == "shared" {
            plan["draw_group"] = json!("default");
        }
        plan
    };
    output["base"]["loadout"] = json!({
        "ammo": match m.ammo {
            crate::Ammo::Inherit => "inherit", crate::Ammo::Reserve => "reserve", crate::Ammo::Clip => "clip", crate::Ammo::SingleShot => "single_shot",
        },
        "fast_switch": m.fast_switch, "allow_full_magazine_reload": m.allow_full_magazine_reload,
        "replenish": m.replenish.iter().map(|kind| kind.item_id()).collect::<Vec<_>>(),
        "weapons_policy": "replace", "weapons": plan,
    });
    let t_knives = knife_count(m, 2);
    let ct_knives = knife_count(m, 3);
    if t_knives == ct_knives {
        output["base"]["loadout"]["knives"] = json!(t_knives);
    } else {
        output["base"]["loadout"]["knives"] = json!(0);
        for (team, count) in [(TeamFilter::Terrorists, t_knives), (TeamFilter::CounterTerrorists, ct_knives)] {
            if count > 0 {
                for_team(output, team, "loadout", "knives", json!(count));
            }
        }
    }
    output["base"]["loadout"]["clear"] = json!(m.clear_weapons == TeamFilter::All);
    if matches!(m.clear_weapons, TeamFilter::Terrorists | TeamFilter::CounterTerrorists) {
        for_team(output, m.clear_weapons, "loadout", "clear", json!(true));
    }
    if m.give_weapons == TeamFilter::None {
        output["base"]["loadout"]["weapons"] = json!([]);
    } else if !plan.as_array().is_some_and(Vec::is_empty) && m.give_weapons != TeamFilter::All {
        let excluded = if m.give_weapons == TeamFilter::Terrorists {
            TeamFilter::CounterTerrorists
        } else {
            TeamFilter::Terrorists
        };
        for_team(output, excluded, "loadout", "weapons_policy", json!("replace"));
        for_team(output, excluded, "loadout", "weapons", json!([]));
    }
}

fn knife_count(m: &Mode, team: i32) -> u8 {
    u8::from(m.give_knife.recipients().matches(team)) + m.give_knife.extras_for(team)
}
