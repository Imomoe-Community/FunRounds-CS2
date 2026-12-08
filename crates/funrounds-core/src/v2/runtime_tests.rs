// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::rules::{EventRuleInput, RuleTeam};
use super::runtime::{periodic_leader_handoff, select_executable_actions};
use super::*;
use crate::{Capabilities, InspectWeapon, LethalSource, NextMode, Phase};
use rand::{SeedableRng, rngs::StdRng};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

fn config(mut modes: Value, mut other: Value) -> Config {
    for mode in modes.as_array_mut().unwrap() {
        if mode["enabled"].is_null() {
            mode["enabled"] = json!(true);
        }
    }
    other["schema_version"] = json!(2);
    other["modes"] = modes;
    Config::parse(&other.to_string()).unwrap()
}

fn mode(id: &str) -> Value {
    json!({"id": id, "name": id, "description": id})
}

fn base_capabilities() -> Capabilities {
    Capabilities {
        health: true,
        armor: true,
        helmet: true,
        speed: true,
        gravity: true,
        bomb_tracking: true,
        ..Capabilities::default()
    }
}

#[test]
fn inspect_combat_actions_do_not_require_the_hurt_capability() {
    let caps = Capabilities {
        recipe_inspect: true,
        recipe_inspect_target: true,
        recipe_on_hurt: true,
        personal_movement: true,
        personal_hit_bullet: true,
        ..base_capabilities()
    };
    for action in [
        json!({"action":"knockback", "impulse":150}),
        json!({"action":"steal_ammo", "target":"enemy", "clip_bullets":1}),
    ] {
        let (mut inspect, mut hit) = (mode("inspect"), mode("hit"));
        inspect["base"] = json!({"rules":[{"when":{"trigger":"on_inspect","with":"any_weapon"}, "do":[action]}]});
        hit["base"] = json!({"rules":[{"when":{"trigger":"on_hit","source":"enemy_damage"}, "do":[action]}]});
        let config = config(json!([inspect, hit]), json!({}));
        let mut controller = RoundController::new(Some(config), caps).unwrap();
        let config = controller.config().unwrap();
        assert!(matches!(controller.mode_eligibility(&config.modes[0], config), ModeEligibility::Eligible));
        assert_eq!(controller.missing_for_mode(&config.modes[1], config), ["personal_hurt"]);
        let mut rng = StdRng::seed_from_u64(7);
        assert!(controller.start_round(controller.round_key(1), false, &mut rng));
        assert_eq!(controller.current_mode().unwrap().id, "inspect");
    }
}

#[test]
fn shuffled_cycles_play_each_mode_without_repeating_at_the_boundary() {
    let initial = config(json!([mode("a"), mode("b"), mode("c")]), json!({}));
    let mut rounds = RoundController::new(Some(initial), base_capabilities()).unwrap();
    let mut rng = StdRng::seed_from_u64(21);
    let mut last = None;
    for cycle in 0..4 {
        let mut played = BTreeSet::new();
        for offset in 0..3 {
            assert!(rounds.start_round(rounds.round_key(cycle * 3 + offset), false, &mut rng));
            let id = rounds.current_mode().unwrap().id.clone();
            assert_ne!(last.as_ref(), Some(&id));
            last = Some(id.clone());
            assert!(played.insert(id));
        }
    }
}

#[test]
fn round_lifecycle_switches_queued_file_set_only_at_new_round() {
    let initial = config(json!([mode("old")]), json!({}));
    let mut rounds = RoundController::new(Some(initial), base_capabilities()).unwrap();
    let mut rng = StdRng::seed_from_u64(42);
    let opening = rounds.round_key(100);
    let before = rounds.generation();
    assert!(rounds.is_new_round(opening));
    assert!(rounds.start_round(opening, false, &mut rng));
    assert_ne!(rounds.generation(), before);
    assert_eq!(rounds.phase(), Phase::Preparing);
    assert_eq!(rounds.current_mode().unwrap().id, "old");

    let candidate = Config::parse_set(
        "main.jsonc",
        r#"{"schema_version":2,"hostage_rescue_compat":true}"#,
        vec![("presets/01.jsonc".into(), r#"{"external":{"visual":{"rgba":[1,2,3,255]}}}"#.into())],
        vec![],
        vec![(
            "modes/01.jsonc".into(),
            r#"[{"id":"new","enabled":true,"name":"New","description":"New","base":{"include":["external"]}}]"#.into(),
        )],
    )
    .unwrap();
    rounds.queue_config(candidate);
    assert!(rounds.queue_reload("invalid JSONC").is_err());
    assert_eq!(rounds.pending_config().unwrap().modes[0].id, "new");
    assert!(rounds.force_next(NextMode::Id("new".into())).is_err());
    assert!(rounds.set_capabilities(Capabilities {
        color: true,
        ..base_capabilities()
    }));
    rounds.force_next(NextMode::Id("new".into())).unwrap();
    assert_eq!(rounds.forced_next(), Some("new"));
    assert!(rounds.next_config().unwrap().hostage_rescue_compat);
    assert!(!rounds.hostage_rescue_compat_enabled());

    let next = rounds.round_key(101);
    assert!(!rounds.start_round(opening, false, &mut rng));
    assert!(!rounds.freeze_end(next));
    assert!(rounds.freeze_end(opening));
    assert_eq!(rounds.phase(), Phase::Running);
    assert!(!rounds.end_round(next));
    assert!(rounds.end_round(opening));
    assert_eq!(rounds.phase(), Phase::Idle);
    assert!(rounds.start_round(next, false, &mut rng));
    assert!(rounds.hostage_rescue_compat_enabled());
    assert_eq!(rounds.current_mode().unwrap().id, "new");
    assert!(rounds.pending_config().is_none());
    assert!(rounds.forced_next().is_none());

    rounds.set_capabilities(base_capabilities());
    assert!(!rounds.active_mode_supported());
    assert!(!rounds.set_capabilities(base_capabilities()));
    assert!(rounds.set_enabled(false));
    assert_eq!(rounds.phase(), Phase::Idle);
    assert!(rounds.current_mode().is_none());
    rounds.reset();
    assert!(!rounds.is_new_round(next));
    assert!(!rounds.start_round(next, false, &mut rng));
    assert!(rounds.is_new_round(rounds.round_key(1)));
}

#[test]
fn warmup_fallback_and_football_eligibility_do_not_spend_forced_next_in_warmup() {
    let mut football = mode("football");
    football["world"] = json!({"football":{"auto":"random_t"}});
    let mut disabled = mode("disabled");
    disabled["enabled"] = json!(false);
    let initial = config(json!([mode("normal"), football, disabled]), json!({"warmup":{"enabled":true}}));
    let caps = Capabilities {
        football: true,
        clear_weapons: true,
        give_knife: true,
        ammo: true,
        fast_switch: true,
        self_push: true,
        respawn: true,
        bomb_tracking: false,
        ..base_capabilities()
    };
    let mut rounds = RoundController::new(Some(initial), caps).unwrap();
    rounds.set_map_name("de_dust2");
    let stored = rounds.config().unwrap();
    assert!(matches!(rounds.mode_eligibility(&stored.modes[2], stored), ModeEligibility::Disabled));
    assert!(rounds.missing_for_mode(&stored.modes[1], stored).contains(&"football_layout"));
    rounds.set_football_sites([false, false, true]);
    let stored = rounds.config().unwrap();
    assert_eq!(rounds.missing_for_mode(&stored.modes[1], stored), ["bomb_tracking"]);
    assert!(rounds.start_warmup());
    assert_eq!(rounds.current_mode().unwrap().id, "warmup");
    rounds.set_capabilities(Capabilities { respawn: false, ..caps });
    assert!(!rounds.active_mode_supported());
    assert!(!rounds.start_warmup());
    assert_eq!(rounds.phase(), Phase::Idle);
    rounds.set_capabilities(Capabilities { bomb_tracking: true, ..caps });
    assert!(rounds.start_warmup());
    assert!(rounds.stop_warmup());
    rounds.force_next(NextMode::Id("football".into())).unwrap();
    let mut rng = StdRng::seed_from_u64(18);
    assert!(rounds.start_round(rounds.round_key(7), true, &mut rng));
    assert_eq!(rounds.forced_next(), Some("football"));
    assert!(rounds.start_round(rounds.round_key(8), false, &mut rng));
    assert_eq!(rounds.current_mode().unwrap().id, "football");
    rounds.set_map_name("de_mirage");
    assert_eq!(rounds.map_name(), "de_mirage");
    assert!(!rounds.active_mode_supported());
    assert!(rounds.start_round(rounds.round_key(9), false, &mut rng));
    assert_eq!(rounds.current_mode().unwrap().id, "normal");
}

#[test]
fn capability_scan_reaches_world_boss_grants_and_apply_preset_without_pool_only_exclusions() {
    let parsed = config(
        json!([{
            "id":"layers","name":"Layers","description":"Layers",
            "world":{
                "team_names":{"t":"Raiders"},"teamid_overhead":false,"bunnyhop_convar":false,"random_spawn":"none",

                "mutators":{"count":2,"entries":[{"world_preset":"physics"},"tag:mixed"],"exclude_tags":["blocked"]},
                "boss_battle":{"boss_pool":["boss"],"ct_respawn":{"wave_seconds":2}}
            },
            "base":{"visual":{"rgba":[10,20,30,200]},"rules":[
                {"when":{"trigger":"on_spawn"},"do":[{"action":"apply_preset","preset":"timed","duration_seconds":5}]}
            ]},
            "teams":{"t":{"mechanisms":{"random_spawn":true,"reflect_damage":0.5}},"ct":{"mechanisms":{"auto_jump":true,"lifesteal":true}}},
            "grants":[{
                "id":"role","select":{"kind":"all_players"},
                "exclude_presets":["excluded"],"exclude_tags":["blocked"],
                "payload":{"self_pool":["excluded","zero","tag:role"],"team_aura_pool":[{"inline":{"visual":{"hud":{"hide_radar":true}}}}]}
            }]
        }]),
        json!({
            "defaults":{"base":{"modifiers":{"fall_damage_scale":0.5}}},
            "world_presets":{"physics":{"friction":{"min":1,"max":2}},"tagged":{"tags":["mixed"],"time_scale":2}},
            "presets":{
                "boss":{"mechanisms":{"healthshot":{}}},
                "timed":{"weight":0,"rules":[{"when":{"trigger":"on_fire"},"do":[{"action":"disarm_or_switch_weapon","switch_weight":1,"drop_weight":2}]}]},
                "role":{"tags":["role"],"visual":{"rgba":false,"ghost":{"breath_interval":3}}},
                "mixed":{"tags":["mixed"],"mechanisms":{"autostrafe":true}},
                "blocked":{"tags":["mixed","role","blocked"],"visual":{"fov":120}},
                "excluded":{"visual":{"third_person":true}},
                "zero":{"weight":0,"loadout":{"fast_switch":true}}
            }
        }),
    );
    let mut parsed = parsed;
    parsed.modes[0].world.ordinary_chickens = true;
    let selected = &parsed.modes[0];
    let missing = missing_for_mode(base_capabilities(), selected, &parsed);
    for name in [
        "team_names",
        "teamid_overhead",
        "hide_player_identification",
        "bunnyhop",
        "player_bunnyhop",
        "random_spawn_convar",
        "random_spawn",
        "friction",
        "time_scale",
        "boss_battle",
        "respawn",
        "respawn_wave",
        "fall_damage_scale",
        "color",
        "translucent",
        "ghost_visibility",
        "ghost_breath",
        "hide_radar",
        "autostrafe",
        "reflection_lifesteal_frame",
        "recipe_on_fire",
        "weapon_on_fire",
    ] {
        assert!(missing.contains(&name), "{name} not in {missing:?}");
    }
    // A missing custom healthshot hook leaves the stock item available.
    assert!(missing_capabilities_for_mode(base_capabilities(), selected, &parsed, true).contains(&"healthshot"));
    for absent in ["fov", "third_person", "fast_switch", "ordinary_chickens", "healthshot"] {
        assert!(!missing.contains(&absent), "{absent} unexpectedly required");
    }
    let caps = Capabilities {
        bunnyhop: true,
        random_spawn_convar: true,
        ..base_capabilities()
    };
    let missing = missing_for_mode(caps, selected, &parsed);
    assert!(missing.contains(&"player_bunnyhop") && missing.contains(&"random_spawn"));
    assert!(!missing.contains(&"bunnyhop") && !missing.contains(&"random_spawn_convar"));
    parsed.chicken = Some(crate::ChickenConfig::default());
    assert!(missing_for_mode(caps, &parsed.modes[0], &parsed).contains(&"ordinary_chickens"));
}

#[test]
fn scanner_uses_surviving_team_state_but_keeps_sampled_numeric_requirements() {
    let neutral_draw = json!([{"weight":10000,"value":1},{"weight":1,"value":2}]);
    let parsed = config(
        json!([
            {
                "id":"cleared","name":"Cleared","description":"Cleared",
                "base":{
                    "loadout":{"clear":false,"weapons_policy":"replace","weapons":[]},
                    "visual":{"ghost":false},
                    "mechanisms":{"reflect_damage":false,"lifesteal":true},
                    "modifiers":{"weapon_damage":null,"fixed_outgoing_damage":null,"headshots":"normal","helmet_headshot_block_percent":0},
                    "rules_policy":"replace","rules":[{"when":{"trigger":"on_spawn"},"do":[{"action":"heal","fixed":1}]}]
                },
                "teams":{
                    "t":{"visual":{"ghost":{"team_filter":"counter_terrorists","breath_interval":2}},
                         "modifiers":{"damage_taken_multiplier":neutral_draw}},
                    "ct":{"visual":{"ghost":{"team_filter":"terrorists","breath_interval":2}},
                          "modifiers":{"crouch_damage_taken_multiplier":neutral_draw,"fire_rate":neutral_draw}}
                }
            },
            {
                "id":"inherited","name":"Inherited","description":"Inherited"
            }
        ]),
        json!({
            "presets":{"timed":{"mechanisms":{"autostrafe":true}}},
            "defaults":{"base":{
                "loadout":{"clear":true,"weapons":["ak47"]},
                "visual":{"ghost":true},
                "mechanisms":{"reflect_damage":0.5},
                "modifiers":{"weapon_damage":{"ak47":1.5},"fixed_outgoing_damage":20.0,"headshots":"only","helmet_headshot_block_percent":50},
                "rules":[{"when":{"trigger":"on_fire"},"do":[{"action":"apply_preset","preset":"timed","duration_seconds":2}]}]
            }}
        }),
    );
    let caps = Capabilities {
        lifesteal: true,
        ..base_capabilities()
    };
    let mode = &parsed.modes[0];
    let t = OverlayStack::team_base(mode, true).resolve(&mut StdRng::seed_from_u64(0));
    let ct = OverlayStack::team_base(mode, false).resolve(&mut StdRng::seed_from_u64(0));
    assert_eq!(t.modifiers.damage_taken_multiplier, 1.0);
    assert_eq!(ct.modifiers.crouch_damage_taken_multiplier, 1.0);
    assert_eq!(ct.modifiers.fire_rate, 1.0);
    assert_eq!(
        missing_for_mode(caps, mode, &parsed).into_iter().collect::<BTreeSet<_>>(),
        BTreeSet::from(["damage_multiplier", "personal_movement", "fire_rate"])
    );

    let inherited = missing_for_mode(caps, &parsed.modes[1], &parsed);
    for name in [
        "ghost_visibility",
        "translucent",
        "hide_player_identification",
        "recipe_on_fire",
        "autostrafe",
        "weapon_damage",
        "headshots",
    ] {
        assert!(inherited.contains(&name), "{name} missing from {inherited:?}");
    }
}

#[test]
fn teamid_overhead_and_client_identification_gate_independently() {
    let parsed = config(
        json!([
            {"id":"world","name":"World","description":"World","world":{"teamid_overhead":false}},
            {"id":"player","name":"Player","description":"Player","base":{"visual":{"hud":{"hide_player_identification":false}}}}
        ]),
        json!({}),
    );
    let world = Capabilities {
        teamid_overhead: true,
        ..base_capabilities()
    };
    let client = Capabilities {
        hide_player_identification: true,
        ..base_capabilities()
    };
    assert!(supports_mode(world, &parsed.modes[0], &parsed));
    assert!(supports_mode(client, &parsed.modes[1], &parsed));
    assert_eq!(missing_for_mode(client, &parsed.modes[0], &parsed), ["teamid_overhead"]);
    assert_eq!(missing_for_mode(world, &parsed.modes[1], &parsed), ["hide_player_identification"]);
}

#[test]
fn scanner_skips_unreachable_rule_triggers_and_preset_targets() {
    let zero_chance = json!({
        "when":{"trigger":"on_fire"},"chance":0,
        "do":[{"action":"apply_preset","preset":"timed","duration_seconds":2}]
    });
    let wrong_team = json!({
        "when":{"trigger":"on_fire"},"if":{"self_team":"counter_terrorists"},
        "do":[{"action":"apply_preset","preset":"timed","duration_seconds":2}]
    });
    let parsed = config(
        json!([
            {"id":"base","name":"Base","description":"Base","base":{"rules":[zero_chance]}},
            {"id":"team","name":"Team","description":"Team","teams":{"t":{"rules":[wrong_team]}}},
            {"id":"grant","name":"Grant","description":"Grant","grants":[{
                "id":"g","select":{"kind":"all_players"},"payload":{"self_pool":[{"inline":{"rules":[zero_chance]}}]}
            }]},
            {"id":"reachable","name":"Reachable","description":"Reachable","teams":{"ct":{"rules":[wrong_team]}}}
        ]),
        json!({"presets":{"timed":{"mechanisms":{"autostrafe":true}}}}),
    );
    for mode in &parsed.modes[..3] {
        assert!(
            supports_mode(base_capabilities(), mode, &parsed),
            "{}: {:?}",
            mode.id,
            missing_for_mode(base_capabilities(), mode, &parsed)
        );
    }
    let missing = missing_for_mode(base_capabilities(), &parsed.modes[3], &parsed);
    assert_eq!(missing, ["recipe_on_fire", "autostrafe"]);
}

#[test]
fn scanner_uses_recipe_sources_and_action_receipts() {
    let parsed = config(
        json!([{
            "id":"events","name":"Events","description":"Events",
            "base":{"rules":[
                {"when":{"trigger":"on_hurt","source":"direct_firearm"},"do":[
                    {"action":"spatial_transfer","target":"self","route":"bullet_impact","bullet_impact":{"max_distance_units":1000,"floor_probe_units":60}}
                ]},
                {"when":{"trigger":"on_inspect","with":"knife"},"do":{"pick_branch":[
                    {"id":"hide","weight":1,"do":[{"action":"visual_invisibility","duration_seconds":1}]},
                    {"id":"freeze","weight":1,"do":[{"action":"target_control","effect":"hold","duration_seconds":1,"movement":true,"fire":true}]}
                ]}},
                {"when":{"trigger":"on_lethal","sources":["fall"]},"cooldown_seconds":3,"uses_per_life":1,
                 "do":[{"action":"temporal_rewind","seconds_ago":2,"leave_chicken":true}]}
            ]}
        }]),
        json!({}),
    );
    let missing = missing_for_mode(base_capabilities(), &parsed.modes[0], &parsed);
    for name in [
        "recipe_on_hurt",
        "direct_firearm_contact",
        "recipe_bullet_impact",
        "spatial_transfer",
        "recipe_inspect",
        "recipe_inspect_target",
        "translucent",
        "target_movement_hold",
        "target_attack_hold",
        "recipe_on_lethal",
        "temporal_rewind",
        "leave_chicken",
    ] {
        assert!(missing.contains(&name), "{name} not in {missing:?}");
    }
}

#[test]
fn pool_expansion_keeps_first_reference_and_preserves_inline_metadata() {
    let parsed = config(
        json!([{
            "id":"m","name":"M","description":"M",
            "grants":[{"id":"g","select":{"kind":"all_players"},"payload":{"self_pool":[
                "b","tag:draw","a","z",{"inline":{},"name":"Local","description":"Local text","weight":5},
                {"inline":{},"weight":0}
            ]}}]
        }]),
        json!({"presets":{"a":{"tags":["draw"]},"b":{"tags":["draw"]},"c":{"tags":["draw","off"]},"d":{"tags":["draw"]},"z":{"weight":0}}}),
    );
    let grant = &parsed.modes[0].grants[0];
    let entries = expand_pool(&grant.payload.self_pool, &parsed.presets, &["d".into()], &["off".into()]);
    assert_eq!(entries.iter().map(|entry| entry.id.as_str()).collect::<Vec<_>>(), ["b", "a", "inline[4]"]);
    assert_eq!(entries[2].name.as_deref(), Some("Local"));
    assert_eq!(entries[2].description.as_deref(), Some("Local text"));
    assert_eq!(entries[2].weight, 5);
    let mut rng = StdRng::seed_from_u64(711);
    let drawn = draw_weighted_without_replacement(&entries, 100, &mut rng);
    assert_eq!(drawn.iter().map(|entry| &entry.id).collect::<BTreeSet<_>>().len(), 3);
    assert!(pick_timeout_fallback(&[], &mut rng).is_none());
}

fn mutator_config() -> Config {
    config(
        json!([{
            "id":"mut","name":"Mut","description":"Mut",
            "world":{"mutators":{"count":10,"entries":[{"world_preset":"ice"},"tag:all","blocked"],"exclude_presets":["blocked"]}},
            "grants":[{"id":"solo","layer":"solo_mutator","select":{"kind":"per_drawn_entry","count":2},
                "payload":{"self_pool":["slow_solo","float_solo"]}}]
        }]),
        json!({
            "world_presets":{
                "ice":{"mutator_key":"friction","friction":{"min":5.2,"max":5.2}},
                "accel":{"tags":["all"],"mutator_key":"ground_acceleration","ground_acceleration":5.5},
                "bounce":{"tags":["all"],"bounce":0.7}
            },
            "presets":{
                "slow":{"tags":["all"],"mutator_key":"speed","modifiers":{"speed":[{"weight":1,"value":0.75}]}},
                "float_noop":{"tags":["all"],"mutator_key":"gravity","modifiers":{"gravity":{"mul":{"min":1,"max":1}}}},
                "speed_noop":{"tags":["all"],"mutator_key":"speed","modifiers":{"speed":{"set":2,"mul":0.5}}},
                "rejected":{"tags":["all"],"mutator_key":"gravity","modifiers":{"gravity":0.25}},
                "blocked":{"tags":["all"],"modifiers":{"speed":0.1}},
                "slow_solo":{"mutator_key":"speed","modifiers":{"speed":0.8}},
                "float_solo":{"mutator_key":"gravity","modifiers":{"gravity":0.5}}
            }
        }),
    )
}

#[test]
fn world_and_player_mutators_share_quota_and_only_effective_keys_suppress_solo() {
    let parsed = mutator_config();
    let m = &parsed.modes[0];
    let mut settings = m.world.mutators.clone().unwrap();
    let mut rng = StdRng::seed_from_u64(702);
    let admit = |entry: &SampledWorldMutator| {
        if matches!(entry, SampledWorldMutator::Player(entry) if matches!(entry.id.as_str(), "rejected" | "speed_noop")) {
            WorldMutatorAdmission::Reject
        } else {
            WorldMutatorAdmission::admit_for_mode(m, entry)
        }
    };
    let outcome = draw_world_mutators(&settings, &parsed, admit, &mut rng);
    assert_eq!(outcome.occupied_keys, BTreeSet::from([MutatorKey::Speed]));
    assert!(
        outcome
            .selected
            .iter()
            .any(|entry| matches!(entry, SampledWorldMutator::World(preset) if preset.id == "ice" && preset.friction == Some(5.2)))
    );
    assert!(
        outcome
            .selected
            .iter()
            .any(|entry| matches!(entry, SampledWorldMutator::Player(entry) if entry.id == "float_noop"))
    );
    assert!(
        !outcome
            .selected
            .iter()
            .any(|entry| matches!(entry, SampledWorldMutator::Player(entry) if matches!(entry.id.as_str(), "blocked" | "rejected")))
    );
    let players = [GrantRecipient {
        player: 3,
        team: RuleTeam::CounterTerrorists,
    }];
    let planned = plan_grant_channel(
        &m.grants[0],
        &parsed,
        GrantContext {
            recipients: &players,
            leader: None,
            occupied_world_keys: &outcome.occupied_keys,
        },
        |_, _| true,
        &mut rng,
    );
    assert_eq!(planned.len(), 1);
    assert!(matches!(&planned[0].assignment, GrantAssignment::Auto(entry) if entry.id == "float_solo"));

    settings.count = 1;
    let mut drawn_world = false;
    let mut drawn_player = false;
    for _ in 0..24 {
        let draw = draw_world_mutators(&settings, &parsed, admit, &mut rng);
        assert_eq!(draw.selected.len(), 1);
        match draw.selected[0] {
            SampledWorldMutator::World(_) => drawn_world = true,
            SampledWorldMutator::Player(_) => drawn_player = true,
        }
    }
    assert!(drawn_world && drawn_player);
    settings.chance = 0.0;
    assert_eq!(
        draw_world_mutators(&settings, &parsed, |_| panic!("disabled draw"), &mut rng),
        WorldMutatorOutcome::default()
    );
}

#[test]
fn no_op_world_pick_reserves_draw_key_but_does_not_suppress_solo() {
    let parsed = config(
        json!([{
            "id":"m","name":"Mode","description":"Mode",
            "world":{"mutators":{"count":2,"entries":["noop_a","noop_b"]}},
            "grants":[{"id":"solo","layer":"solo_mutator","select":{"kind":"per_drawn_entry","count":1},
                       "payload":{"self_pool":["solo"]}}]
        }]),
        json!({"presets":{
            "noop_a":{"mutator_key":"speed","modifiers":{"speed":1}},
            "noop_b":{"mutator_key":"speed","modifiers":{"speed":{"mul":{"min":1,"max":1}}}},
            "solo":{"mutator_key":"speed","modifiers":{"speed":0.8}}
        }}),
    );
    let mode = &parsed.modes[0];
    let mut rng = StdRng::seed_from_u64(3);
    let outcome = draw_world_mutators(
        mode.world.mutators.as_ref().unwrap(),
        &parsed,
        |entry| WorldMutatorAdmission::admit_for_mode(mode, entry),
        &mut rng,
    );
    assert_eq!(outcome.selected.len(), 1);
    assert!(outcome.occupied_keys.is_empty());
    let player = GrantRecipient {
        player: 7,
        team: RuleTeam::Terrorists,
    };
    let plan = plan_grant_channel(
        &mode.grants[0],
        &parsed,
        GrantContext {
            recipients: &[player],
            leader: None,
            occupied_world_keys: &outcome.occupied_keys,
        },
        |_, _| true,
        &mut rng,
    );
    assert_eq!(plan.len(), 1);
    assert!(matches!(&plan[0].assignment, GrantAssignment::Auto(entry) if entry.id == "solo"));
}

#[test]
fn big_head_occupancy_requires_an_effective_mechanism_or_head_modifier() {
    for (big_head, modifiers, occupies) in [
        (json!({"chance":0,"min_scale":0.5,"max_scale":2}), json!({}), false),
        (json!({"chance":1,"min_scale":1,"max_scale":1}), json!({}), false),
        (json!({"chance":1,"target":{"kind":"solo","scale":1}}), json!({}), false),
        (json!({"chance":1,"min_scale":1,"max_scale":2}), json!({}), true),
        (json!({"chance":1,"target":{"kind":"solo","scale":1.2}}), json!({}), true),
        (json!({"chance":1,"min_scale":1,"max_scale":2}), json!({"head_scale":1.0}), false),
        (json!({"chance":0}), json!({"head_scale":1.2}), true),
    ] {
        let parsed = config(
            json!([{
                "id":"m","name":"Mode","description":"Mode",
                "world":{"mutators":{"entries":["head"]}}
            }]),
            json!({"presets":{"head":{
                "mutator_key":"big_head","mechanisms":{"big_head":big_head},"modifiers":modifiers
            }}}),
        );
        let mode = &parsed.modes[0];
        let outcome = draw_world_mutators(
            mode.world.mutators.as_ref().unwrap(),
            &parsed,
            |entry| WorldMutatorAdmission::admit_for_mode(mode, entry),
            &mut StdRng::seed_from_u64(0),
        );
        assert_eq!(outcome.selected.len(), 1);
        assert_eq!(outcome.occupied_keys.contains(&MutatorKey::BigHead), occupies, "{big_head} / {modifiers}");
    }
}

#[test]
fn world_big_head_override_reserves_the_key_only_when_the_effect_changes() {
    let active = json!({"target":{"kind":"all"},"min_scale":1.5,"max_scale":1.5,"chance":1.0});
    let neutral = json!({"min_scale":1.0,"max_scale":1.0});
    let solo = |min_scale, scale| {
        json!({
            "chance":1.0,"min_scale":min_scale,"max_scale":2.0,"target":{"kind":"solo","scale":scale}
        })
    };
    for (base, world, occupies) in [
        (json!({"big_head":active}), json!(false), true),
        (json!({"big_head":active}), neutral.clone(), true),
        (json!({"big_head":active}), json!({"min_scale":1.25,"max_scale":1.5}), true),
        (json!({}), json!(false), false),
        (json!({"big_head":neutral}), json!(false), false),
        (json!({"big_head":solo(0.5, 1.5)}), solo(0.75, 1.5), false),
        (json!({"big_head":solo(0.5, 1.5)}), solo(0.5, 1.8), true),
    ] {
        let parsed = config(
            json!([{
                "id":"m","name":"Mode","description":"Mode",
                "base":{"mechanisms":base},
                "world":{"mutators":{"entries":["override"]}},
                "grants":[{"id":"solo","layer":"solo_mutator","select":{"kind":"per_drawn_entry","count":1},
                           "payload":{"self_pool":["solo_head"]}}]
            }]),
            json!({"presets":{
                "override":{"mutator_key":"big_head","mechanisms":{"big_head":world}},
                "solo_head":{"mutator_key":"big_head","modifiers":{"head_scale":{"set":1.5}}}
            }}),
        );
        let mode = &parsed.modes[0];
        let mut rng = StdRng::seed_from_u64(0);
        let outcome = draw_world_mutators(
            mode.world.mutators.as_ref().unwrap(),
            &parsed,
            |entry| WorldMutatorAdmission::admit_for_mode(mode, entry),
            &mut rng,
        );
        let [entry] = outcome.selected.as_slice() else {
            panic!("expected a BigHead override")
        };
        let key = MutatorKey::BigHead;
        let expected = if occupies {
            KeyOccupancy::Occupied(key)
        } else {
            KeyOccupancy::Unchanged
        };
        assert_eq!(entry.key_occupancy_for_mode(mode), expected, "{base} / {world}");
        assert_eq!(outcome.occupied_keys.contains(&key), occupies, "{base} / {world}");

        let plan = plan_grant_channel(
            &mode.grants[0],
            &parsed,
            GrantContext {
                recipients: &[GrantRecipient {
                    player: 7,
                    team: RuleTeam::Terrorists,
                }],
                leader: None,
                occupied_world_keys: &outcome.occupied_keys,
            },
            |_, _| true,
            &mut rng,
        );
        assert_eq!(plan.is_empty(), occupies, "{base} / {world}");
    }
}

#[test]
fn world_self_push_override_only_reserves_the_key_when_it_removes_an_effect() {
    let active = json!({"self_push":{"enabled":true,"impulse_scale":1.2}});
    for (base, world, occupies) in [
        (active.clone(), json!(false), true),
        (active.clone(), json!({"enabled":false}), true),
        (active.clone(), json!({"impulse_scale":0.0}), true),
        (active, json!(null), true),
        (json!({}), json!(false), false),
        (json!({"self_push":{"enabled":false,"impulse_scale":1.2}}), json!(false), false),
    ] {
        let parsed = config(
            json!([{
                "id":"m","name":"Mode","description":"Mode",
                "base":{"mechanisms":base},
                "world":{"mutators":{"entries":["override"]}}
            }]),
            json!({"presets":{"override":{"mutator_key":"self_push","mechanisms":{"self_push":world}}}}),
        );
        let mode = &parsed.modes[0];
        let outcome = draw_world_mutators(
            mode.world.mutators.as_ref().unwrap(),
            &parsed,
            |entry| WorldMutatorAdmission::admit_for_mode(mode, entry),
            &mut StdRng::seed_from_u64(0),
        );
        let [entry] = outcome.selected.as_slice() else {
            panic!("expected a SelfPush override")
        };
        let key = MutatorKey::SelfPush;
        let expected = if occupies {
            KeyOccupancy::Occupied(key)
        } else {
            KeyOccupancy::Unchanged
        };
        assert_eq!(entry.key_occupancy_for_mode(mode), expected, "{base} / {world}");
        assert_eq!(outcome.occupied_keys.contains(&key), occupies, "{base} / {world}");
    }
}

#[test]
fn world_head_scale_compares_against_the_modes_constant_big_head_effect() {
    let constant = json!({"chance":1,"min_scale":1.5,"max_scale":1.5});
    for (big_head, explicit_scale, occupies) in [
        (constant.clone(), 1.5, false),
        (constant, 1.0, true),
        (json!({"chance":1,"min_scale":0.5,"max_scale":2}), 1.5, true),
        (json!({"chance":1,"target":{"kind":"solo","scale":1.5}}), 1.5, true),
        (json!({"chance":0.5,"min_scale":1.5,"max_scale":1.5}), 1.5, true),
    ] {
        let parsed = config(
            json!([{
                "id":"m","name":"Mode","description":"Mode",
                "base":{"mechanisms":{"big_head":big_head}},
                "world":{"mutators":{"entries":["head"]}}
            }]),
            json!({"presets":{"head":{"mutator_key":"big_head","modifiers":{"head_scale":explicit_scale}}}}),
        );
        let mode = &parsed.modes[0];
        let outcome = draw_world_mutators(
            mode.world.mutators.as_ref().unwrap(),
            &parsed,
            |entry| WorldMutatorAdmission::admit_for_mode(mode, entry),
            &mut StdRng::seed_from_u64(0),
        );
        assert_eq!(outcome.selected.len(), 1);
        assert_eq!(
            outcome.occupied_keys.contains(&MutatorKey::BigHead),
            occupies,
            "{big_head} / {explicit_scale}"
        );
    }
}

#[test]
fn world_speed_occupancy_compares_both_reachable_base_endpoints() {
    for (base_speed, low_occupies) in [
        (json!({"set":{"min":1.0,"max":2.0}}), true),
        (json!({"set":[{"weight":1,"value":1.0},{"weight":1,"min":1.25,"max":2.0}]}), true),
        (json!({"set":1.0}), false),
        (json!({"set":[{"weight":1,"value":1.0},{"weight":0,"value":2.0}]}), false),
        // Float shorthand is a multiplier, so setting the default base to 1.0 changes nothing.
        (json!({"min":1.0,"max":2.0}), false),
    ] {
        let parsed = config(
            json!([{
                "id":"m","name":"Mode","description":"Mode",
                "base":{"modifiers":{"speed":base_speed}},
                "world":{"mutators":{"entries":["low","high","identity"]}}
            }]),
            json!({"presets":{
                "low":{"mutator_key":"speed","modifiers":{"speed":{"set":1.0}}},
                "high":{"mutator_key":"speed","modifiers":{"speed":{"set":2.0}}},
                "identity":{"mutator_key":"speed","modifiers":{"speed":{"mul":1.0}}}
            }}),
        );
        let mode = &parsed.modes[0];
        let mut settings = mode.world.mutators.clone().unwrap();
        for (id, occupies) in [("low", low_occupies), ("high", true), ("identity", false)] {
            settings.entries = vec![MutatorEntryRef::Preset(id.into())];
            let outcome = draw_world_mutators(
                &settings,
                &parsed,
                |entry| WorldMutatorAdmission::admit_for_mode(mode, entry),
                &mut StdRng::seed_from_u64(0),
            );
            assert_eq!(outcome.selected.len(), 1);
            assert_eq!(outcome.occupied_keys.contains(&MutatorKey::Speed), occupies, "{base_speed} / {id}");
        }
    }
}

#[test]
fn world_speed_occupancy_detects_changes_between_clamped_endpoints() {
    for base_speed in [
        json!({"set":{"min":0.0,"max":10.0}}),
        json!({"set":{"min":0.0,"max":10.0},"add":-10.0,"add_pct":-2.0}),
    ] {
        let parsed = config(
            json!([{
                "id":"m","name":"Mode","description":"Mode",
                "base":{"modifiers":{"speed":base_speed}},
                "world":{"mutators":{"entries":["double","identity"]}}
            }]),
            json!({"presets":{
                "double":{"mutator_key":"speed","modifiers":{"speed":{"mul":2.0}}},
                "identity":{"mutator_key":"speed","modifiers":{"speed":{"mul":1.0}}}
            }}),
        );
        let mode = &parsed.modes[0];
        let mut settings = mode.world.mutators.clone().unwrap();
        for (id, occupies) in [("double", true), ("identity", false)] {
            settings.entries = vec![MutatorEntryRef::Preset(id.into())];
            let outcome = draw_world_mutators(
                &settings,
                &parsed,
                |entry| WorldMutatorAdmission::admit_for_mode(mode, entry),
                &mut StdRng::seed_from_u64(0),
            );
            assert_eq!(outcome.selected.len(), 1);
            assert_eq!(outcome.occupied_keys.contains(&MutatorKey::Speed), occupies, "{base_speed} / {id}");
        }
    }
}

#[test]
fn world_speed_occupancy_compares_clamp_crossings_and_only_reachable_draws() {
    for (defaults_speed, base_speed, world_speed, occupies) in [
        (json!(1.0), json!({"set":{"min":0.0,"max":10.0}}), json!({"add":-2.5,"mul":2.0}), true),
        (
            json!(1.0),
            json!({"set":[{"value":0.0,"weight":1},{"value":10.0,"weight":1}]}),
            json!({"mul":2.0}),
            false,
        ),
        (
            json!(1.0),
            json!({"set":[{"value":0.0,"weight":1},{"value":3.0,"weight":1},{"value":10.0,"weight":1}]}),
            json!({"mul":2.0}),
            true,
        ),
        (
            json!(1.0),
            json!({"set":{"min":0.0,"max":1.0,"integer":true}}),
            json!({"add":-0.5,"mul":2.0}),
            false,
        ),
        // Changing the set value is visible only between the sampled multiplier faces.
        (json!(1.0), json!({"set":2.0,"mul":{"min":0.0,"max":10.0}}), json!({"set":3.0}), true),
        // The integer multiplier times 2 reaches only 0 and 2, not the interval between.
        (
            json!(2.0),
            json!({"set":5.0,"mul":{"min":0.0,"max":1.0,"integer":true}}),
            json!({"mul":2.0}),
            false,
        ),
    ] {
        let parsed = config(
            json!([{
                "id":"m","name":"Mode","description":"Mode",
                "base":{"modifiers":{"speed":base_speed}},
                "world":{"mutators":{"entries":["speed"]}}
            }]),
            json!({
                "defaults":{"base":{"modifiers":{"speed":defaults_speed}}},
                "presets":{"speed":{"mutator_key":"speed","modifiers":{"speed":world_speed}}}
            }),
        );
        let mode = &parsed.modes[0];
        let outcome = draw_world_mutators(
            mode.world.mutators.as_ref().unwrap(),
            &parsed,
            |entry| WorldMutatorAdmission::admit_for_mode(mode, entry),
            &mut StdRng::seed_from_u64(0),
        );
        assert_eq!(outcome.selected.len(), 1);
        assert_eq!(
            outcome.occupied_keys.contains(&MutatorKey::Speed),
            occupies,
            "{defaults_speed} / {base_speed} / {world_speed}",
        );
    }
}

#[test]
fn stacked_speed_multipliers_coalesce_or_use_bounded_search() {
    let doubles = [2.0; 24];
    // Dyadic scaling keeps each prime within speed's 0..=10 input bound.
    // Distinct subsets still give 2^10 distinct products.
    let scaled_primes = [2, 3, 5, 7, 11, 13, 17, 19, 23, 29].map(|prime| f64::from(prime) / 4.0);
    for (multipliers, saturated_set) in [(doubles.as_slice(), 10.0), (scaled_primes.as_slice(), 0.0)] {
        let mut presets = serde_json::Map::new();
        let mut include = Vec::new();
        for (index, &value) in multipliers.iter().enumerate() {
            let id = format!("mul_{index}");
            presets.insert(
                id.clone(),
                json!({"modifiers":{"speed":{"mul":[{"value":1.0,"weight":1},{"value":value,"weight":1}]}}}),
            );
            include.push(id);
        }
        presets.insert("double".into(), json!({"mutator_key":"speed","modifiers":{"speed":{"mul":2.0}}}));
        let parsed = config(
            json!([
                {"id":"change","name":"Change","description":"Change","base":{"include":include,"modifiers":{"speed":{"set":1.0}}},
                 "world":{"mutators":{"entries":["double"]}}},
                {"id":"saturated","name":"Saturated","description":"Saturated","base":{"include":include,"modifiers":{"speed":{"set":saturated_set}}},
                 "world":{"mutators":{"entries":["double"]}}}
            ]),
            json!({"presets":presets}),
        );
        for (mode, occupies) in parsed.modes.iter().zip([true, false]) {
            let outcome = draw_world_mutators(
                mode.world.mutators.as_ref().unwrap(),
                &parsed,
                |entry| WorldMutatorAdmission::admit_for_mode(mode, entry),
                &mut StdRng::seed_from_u64(0),
            );
            assert_eq!(outcome.selected.len(), 1);
            assert_eq!(
                outcome.occupied_keys.contains(&MutatorKey::Speed),
                occupies,
                "{} / {} layers",
                mode.id,
                multipliers.len()
            );
        }
    }
}

#[test]
fn wide_weighted_speed_pool_does_not_fill_the_gap_above_zero() {
    let mul: Vec<_> = std::iter::once(0.0)
        .chain((0..256).map(|index| 1.0 + f64::from(index) / 256.0))
        .map(|value| json!({"value":value,"weight":1}))
        .collect();
    let parsed = config(
        json!([{
            "id":"m","name":"Mode","description":"Mode",
            "base":{"modifiers":{"speed":{"set":10.0,"mul":mul}}},
            "world":{"mutators":{"entries":["double"]}}
        }]),
        json!({"presets":{"double":{"mutator_key":"speed","modifiers":{"speed":{"mul":2.0}}}}}),
    );
    let mode = &parsed.modes[0];
    let outcome = draw_world_mutators(
        mode.world.mutators.as_ref().unwrap(),
        &parsed,
        |entry| WorldMutatorAdmission::admit_for_mode(mode, entry),
        &mut StdRng::seed_from_u64(0),
    );
    let [entry] = outcome.selected.as_slice() else {
        panic!("expected one sampled speed preset")
    };
    assert_eq!(entry.key_occupancy_for_mode(mode), KeyOccupancy::Unchanged);
}

#[test]
fn stacked_multiplier_gaps_use_reachable_products_under_the_correct_clamp() {
    for (field, key, low, expected) in [
        ("speed", "speed", 0.0, KeyOccupancy::Unchanged),
        // Positive speeds are not floored to 0.05: 0.01 -> 0.02 is reachable.
        ("speed", "speed", 0.001, KeyOccupancy::Occupied(MutatorKey::Speed)),
        // The same positive low branch stays below head scale's actual 0.05 floor.
        ("head_scale", "big_head", 0.001, KeyOccupancy::Unchanged),
    ] {
        let mut presets = serde_json::Map::new();
        let mut include = vec!["gap".to_owned()];
        presets.insert(
            "gap".into(),
            json!({"modifiers":{(field):{"mul":[{"value":low,"weight":1},{"value":1.0,"weight":1}]}}}),
        );
        for index in 1..=10 {
            let id = format!("mul_{index}");
            let value = 1.0 + f64::from(index) / 100.0;
            presets.insert(
                id.clone(),
                json!({"modifiers":{(field):{"mul":[{"value":1.0,"weight":1},{"value":value,"weight":1}]}}}),
            );
            include.push(id);
        }
        presets.insert("double".into(), json!({"mutator_key":key,"modifiers":{(field):{"mul":2.0}}}));
        let parsed = config(
            json!([{
                "id":"m","name":"Mode","description":"Mode",
                "base":{"include":include,"modifiers":{(field):{"set":10.0}}},
                "world":{"mutators":{"entries":["double"]}}
            }]),
            json!({"presets":presets}),
        );
        let mode = &parsed.modes[0];
        let outcome = draw_world_mutators(
            mode.world.mutators.as_ref().unwrap(),
            &parsed,
            |entry| WorldMutatorAdmission::admit_for_mode(mode, entry),
            &mut StdRng::seed_from_u64(0),
        );
        let [entry] = outcome.selected.as_slice() else {
            panic!("expected one sampled preset")
        };
        assert_eq!(entry.key_occupancy_for_mode(mode), expected, "{field} / {low}");
    }
}

#[test]
fn head_scale_box_search_finds_the_sparse_witness_and_proves_its_sibling_unchanged() {
    for extra in [None, Some(3.0)] {
        let wide: Vec<_> = (0..256)
            .map(|index| 1.0 + f64::from(index) / 256.0)
            .chain(extra)
            .map(|value| json!({"value":value,"weight":1}))
            .collect();
        let narrow: Vec<_> = (0..16).map(|index| json!({"value":1.0 + f64::from(index) / 128.0,"weight":1})).collect();
        let parsed = config(
            json!([{
                "id":"m","name":"Mode","description":"Mode",
                "base":{"include":["wide","narrow","gap"],"modifiers":{"head_scale":{"set":10.0}}},
                "world":{"mutators":{"entries":["double"]}}
            }]),
            json!({"presets":{
                "wide":{"modifiers":{"head_scale":{"mul":wide}}},
                "narrow":{"modifiers":{"head_scale":{"mul":narrow}}},
                "gap":{"modifiers":{"head_scale":{"mul":[{"value":0.001,"weight":1},{"value":1.0,"weight":1}]}}},
                "double":{"mutator_key":"big_head","modifiers":{"head_scale":{"mul":2.0}}}
            }}),
        );
        let mode = &parsed.modes[0];
        let outcome = draw_world_mutators(
            mode.world.mutators.as_ref().unwrap(),
            &parsed,
            |entry| WorldMutatorAdmission::admit_for_mode(mode, entry),
            &mut StdRng::seed_from_u64(0),
        );
        let [entry] = outcome.selected.as_slice() else {
            panic!("expected one sampled head-scale preset")
        };
        // Adding 3 makes 3 * 1 * 0.001 reachable; doubling it crosses the 0.05 floor.
        assert_eq!(
            entry.key_occupancy_for_mode(mode),
            extra.map_or(KeyOccupancy::Unchanged, |_| KeyOccupancy::Occupied(MutatorKey::BigHead)),
            "{extra:?}"
        );
    }
}

#[test]
fn speed_box_search_preserves_left_fold_subnormal_products() {
    let tiny: Vec<_> = (0..=256)
        .map(|index| json!({"value":1e-200 * (1.0 + f64::from(index) / 1024.0),"weight":1}))
        .collect();
    let parsed = config(
        json!([{
            "id":"m","name":"Mode","description":"Mode",
            "base":{"include":["prefix","tiny","last"],"modifiers":{"speed":{"add_pct":1e307}}},
            "world":{"mutators":{"entries":["double"]}}
        }]),
        json!({"presets":{
            "prefix":{"modifiers":{"speed":{"mul":10.0}}},
            "tiny":{"modifiers":{"speed":{"mul":tiny}}},
            "last":{"modifiers":{"speed":{"mul":1e-124}}},
            "double":{"mutator_key":"speed","modifiers":{"speed":{"mul":2.0}}}
        }}),
    );
    let mode = &parsed.modes[0];
    let outcome = draw_world_mutators(
        mode.world.mutators.as_ref().unwrap(),
        &parsed,
        |entry| WorldMutatorAdmission::admit_for_mode(mode, entry),
        &mut StdRng::seed_from_u64(0),
    );
    let [sampled @ SampledWorldMutator::Player(entry)] = outcome.selected.as_slice() else {
        panic!("expected one sampled speed preset")
    };
    let mut base = OverlayStack::team_base(mode, true);
    let before = base.clone().resolve(&mut StdRng::seed_from_u64(1)).modifiers.speed;
    base.push(OverlayPriority::WorldMutator, &entry.pack);
    let after = base.resolve(&mut StdRng::seed_from_u64(1)).modifiers.speed;
    assert!(
        before > 0.0 && after > before,
        "expected a reachable speed change, got {before} -> {after}"
    );
    assert_eq!(sampled.key_occupancy_for_mode(mode), KeyOccupancy::Occupied(MutatorKey::Speed));
}

#[test]
fn world_speed_occupancy_checks_interior_subnormal_rounding() {
    let u = f64::from_bits(1);
    let parsed = config(
        json!([
            {"id":"small","name":"Small","description":"Small",
             "base":{"modifiers":{"speed":{"add_pct":1e307,"mul":{"min":2.0*u,"max":4.0*u}}}},
             "world":{"mutators":{"entries":["double"]}}},
            {"id":"large","name":"Large","description":"Large",
             "base":{"modifiers":{"speed":{"add_pct":1e307,"mul":{"min":2.0*u,"max":10000.0*u}}}},
             "world":{"mutators":{"entries":["double"]}}},
            {"id":"fixed","name":"Fixed","description":"Fixed",
             "base":{"modifiers":{"speed":{"add_pct":1e307,"mul":3.0*u}}}}
        ]),
        json!({"presets":{
            "halve":{"modifiers":{"speed":{"mul":0.5}}},
            "double":{"mutator_key":"speed","include":["halve"],"modifiers":{"speed":{"mul":2.0}}}
        }}),
    );
    let mut rng = StdRng::seed_from_u64(0);
    let [small, large, fixed] = parsed.modes.as_slice() else {
        panic!("expected two ranges and one fixed witness")
    };
    let draw = |mode: &Mode, rng: &mut StdRng| {
        draw_world_mutators(
            mode.world.mutators.as_ref().unwrap(),
            &parsed,
            |entry| WorldMutatorAdmission::admit_for_mode(mode, entry),
            rng,
        )
    };

    let small_outcome = draw(small, &mut rng);
    let [sampled @ SampledWorldMutator::Player(entry)] = small_outcome.selected.as_slice() else {
        panic!("expected one sampled speed preset")
    };
    assert_eq!(sampled.key_occupancy_for_mode(small), KeyOccupancy::Occupied(MutatorKey::Speed));

    let mut base = OverlayStack::team_base(fixed, true);
    let before = base.clone().resolve(&mut rng).modifiers.speed;
    base.push(OverlayPriority::WorldMutator, &entry.pack);
    let after = base.resolve(&mut rng).modifiers.speed;
    // Halving 3u rounds to 2u; doubling that value yields 4u, not 3u.
    assert_eq!((before, after), ((1e307 * (3.0 * u)) as f32, (1e307 * (4.0 * u)) as f32));
    assert!(after > before);

    let large_outcome = draw(large, &mut rng);
    let [large_entry] = large_outcome.selected.as_slice() else {
        panic!("expected one sampled speed preset")
    };
    assert!(matches!(
        large_entry.key_occupancy_for_mode(large),
        KeyOccupancy::Indeterminate(MutatorKey::Speed) | KeyOccupancy::Occupied(MutatorKey::Speed)
    ));
}

#[test]
fn world_speed_occupancy_does_not_invent_interior_products() {
    let u = f64::from_bits(1);
    let parsed = config(
        json!([
            {"id":"small","name":"Small","description":"Small",
             "base":{"include":["small_range","base_double"],"modifiers":{"speed":{"add_pct":1e307}}},
             "world":{"mutators":{"entries":["round_trip"]}}},
            {"id":"large","name":"Large","description":"Large",
             "base":{"include":["large_range","base_double"],"modifiers":{"speed":{"add_pct":1e307}}},
             "world":{"mutators":{"entries":["round_trip"]}}},
            {"id":"projected","name":"Projected","description":"Projected",
             "base":{"include":["normal_range","quintuple"],"modifiers":{"speed":{"set":10.0}}},
             "world":{"mutators":{"entries":["double"]}}},
            {"id":"negative","name":"Negative","description":"Negative",
             "base":{"modifiers":{"speed":{"add_pct":-2.0,"mul":{"min":0.0,"max":1.0}}}},
             "world":{"mutators":{"entries":["double"]}}}
        ]),
        json!({"presets":{
            "small_range":{"modifiers":{"speed":{"mul":{"min":u,"max":2.0*u}}}},
            "large_range":{"modifiers":{"speed":{"mul":{"min":u,"max":100.0*u}}}},
            "base_double":{"modifiers":{"speed":{"mul":2.0}}},
            "halve":{"modifiers":{"speed":{"mul":0.5}}},
            "round_trip":{"mutator_key":"speed","include":["halve"],"modifiers":{"speed":{"mul":2.0}}},
            "normal_range":{"modifiers":{"speed":{"mul":{"min":0.0,"max":2.0}}}},
            "quintuple":{"modifiers":{"speed":{"mul":5.0}}},
            "double":{"mutator_key":"speed","modifiers":{"speed":{"mul":2.0}}}
        }}),
    );
    use KeyOccupancy::{Indeterminate, Occupied, Unchanged};
    let speed = MutatorKey::Speed;
    let expected: [&[KeyOccupancy]; 4] = [&[Unchanged], &[Indeterminate(speed), Unchanged], &[Occupied(speed)], &[Unchanged]];
    for (mode, expected) in parsed.modes.iter().zip(expected) {
        let outcome = draw_world_mutators(
            mode.world.mutators.as_ref().unwrap(),
            &parsed,
            |entry| WorldMutatorAdmission::admit_for_mode(mode, entry),
            &mut StdRng::seed_from_u64(0),
        );
        let [entry] = outcome.selected.as_slice() else {
            panic!("expected one sampled speed preset")
        };
        let occupancy = entry.key_occupancy_for_mode(mode);
        assert!(expected.contains(&occupancy), "{}: expected {expected:?}, got {occupancy:?}", mode.id);
    }
}

#[test]
fn world_speed_occupancy_uses_runtime_floating_point_order() {
    let parsed = config(
        json!([
            {"id":"percent","name":"Percent","description":"Percent",
             "base":{"modifiers":{"speed":{"add_pct":-1e16}}},"world":{"mutators":{"entries":["undo_pct"]}}},
            {"id":"add","name":"Add","description":"Add",
             "base":{"modifiers":{"speed":{"add":-1.0}}},"world":{"mutators":{"entries":["undo_add"]}}}
        ]),
        json!({"presets":{
            "undo_pct":{"mutator_key":"speed","modifiers":{"speed":{"add_pct":1e16}}},
            "large_add":{"modifiers":{"speed":{"add":1e16}}},
            "undo_add":{"mutator_key":"speed","include":["large_add"],"modifiers":{"speed":{"add":-1e16}}}
        }}),
    );
    let mut rng = StdRng::seed_from_u64(0);
    for mode in &parsed.modes {
        let outcome = draw_world_mutators(
            mode.world.mutators.as_ref().unwrap(),
            &parsed,
            |entry| WorldMutatorAdmission::admit_for_mode(mode, entry),
            &mut rng,
        );
        let [sampled @ SampledWorldMutator::Player(entry)] = outcome.selected.as_slice() else {
            panic!("expected one sampled speed preset")
        };
        let mut base = OverlayStack::team_base(mode, true);
        let before = base.clone().resolve(&mut rng).modifiers.speed;
        base.push(OverlayPriority::WorldMutator, &entry.pack);
        let after = base.resolve(&mut rng).modifiers.speed;
        assert_eq!((before, after), (0.0, 1.0), "{}", mode.id);
        assert_eq!(
            sampled.key_occupancy_for_mode(mode),
            KeyOccupancy::Occupied(MutatorKey::Speed),
            "{}",
            mode.id
        );
    }
}

#[test]
fn world_speed_occupancy_compares_the_joint_set_and_multiplier_domain() {
    for (base_speed, world_speed, expected) in [
        (
            json!({"set":{"min":0,"max":3,"integer":true},"add":-1.125,"add_pct":7.0,"mul":{"min":0.0,"max":10.0}}),
            json!({"add":-0.375,"add_pct":2.0}),
            KeyOccupancy::Occupied(MutatorKey::Speed),
        ),
        (
            json!({"set":{"min":0.0,"max":3.0},"add":-1.125,"add_pct":7.0,"mul":{"min":0.0,"max":10.0}}),
            json!({"add":-0.375,"add_pct":2.0}),
            KeyOccupancy::Occupied(MutatorKey::Speed),
        ),
        (
            json!({"set":{"min":5.0,"max":8.0},"mul":{"min":3.0,"max":5.0}}),
            json!({"mul":2.0}),
            KeyOccupancy::Unchanged,
        ),
    ] {
        let parsed = config(
            json!([{
                "id":"m","name":"Mode","description":"Mode",
                "base":{"modifiers":{"speed":base_speed}},
                "world":{"mutators":{"entries":["speed"]}}
            }]),
            json!({"presets":{"speed":{"mutator_key":"speed","modifiers":{"speed":world_speed}}}}),
        );
        let mode = &parsed.modes[0];
        let outcome = draw_world_mutators(
            mode.world.mutators.as_ref().unwrap(),
            &parsed,
            |entry| WorldMutatorAdmission::admit_for_mode(mode, entry),
            &mut StdRng::seed_from_u64(0),
        );
        let [entry] = outcome.selected.as_slice() else {
            panic!("expected one sampled speed preset")
        };
        assert_eq!(entry.key_occupancy_for_mode(mode), expected, "{base_speed} / {world_speed}");
    }
}

#[test]
fn indeterminate_world_big_head_does_not_suppress_a_solo_grant() {
    let mut presets = serde_json::Map::new();
    let include: Vec<_> = (1..=36)
        .map(|index| {
            let id = format!("mul_{index}");
            let high = 1.0 + f64::from(index) / 2048.0;
            presets.insert(
                id.clone(),
                json!({"modifiers":{"head_scale":{"mul":[{"value":0.001,"weight":1},{"value":high,"weight":1}]}}}),
            );
            id
        })
        .collect();
    presets.insert("double".into(), json!({"mutator_key":"big_head","modifiers":{"head_scale":{"mul":2.0}}}));
    presets.insert(
        "solo_head".into(),
        json!({"mutator_key":"big_head","modifiers":{"head_scale":{"set":1.5}}}),
    );
    let parsed = config(
        json!([{
            "id":"m","name":"Mode","description":"Mode",
            "base":{"include":include,"modifiers":{"head_scale":{"add_pct":9999999.0}}},
            "world":{"mutators":{"entries":["double"]}},
            "grants":[{"id":"solo","layer":"solo_mutator","select":{"kind":"per_drawn_entry","count":1},
                       "payload":{"self_pool":["solo_head"]}}]
        }]),
        json!({"presets":presets}),
    );
    let mode = &parsed.modes[0];
    let mut rng = StdRng::seed_from_u64(0);
    let outcome = draw_world_mutators(
        mode.world.mutators.as_ref().unwrap(),
        &parsed,
        |entry| WorldMutatorAdmission::admit_for_mode(mode, entry),
        &mut rng,
    );
    let [entry] = outcome.selected.as_slice() else {
        panic!("expected one admitted BigHead preset")
    };
    assert_eq!(entry.key_occupancy_for_mode(mode), KeyOccupancy::Indeterminate(MutatorKey::BigHead));
    assert!(outcome.occupied_keys.is_empty());
    assert_eq!(outcome.indeterminate_keys, BTreeSet::from([MutatorKey::BigHead]));

    let plan = plan_grant_channel(
        &mode.grants[0],
        &parsed,
        GrantContext {
            recipients: &[GrantRecipient {
                player: 7,
                team: RuleTeam::Terrorists,
            }],
            leader: None,
            occupied_world_keys: &outcome.occupied_keys,
        },
        |_, _| true,
        &mut rng,
    );
    assert!(matches!(plan.as_slice(), [PlannedGrant { assignment: GrantAssignment::Auto(entry), .. }] if entry.id == "solo_head"));
}

#[test]
fn speed_occupancy_finds_a_clamp_crossing_even_when_its_combined_slope_overflows() {
    let parsed = config(
        json!([
            {"id":"vary_mul","name":"Vary multiplier","description":"Vary multiplier",
             "base":{"modifiers":{"speed":{"add_pct":1e308,"mul":{"min":0.0,"max":1e-306}}}},
             "world":{"mutators":{"entries":["double"]}}},
            {"id":"vary_set","name":"Vary set","description":"Vary set",
             "base":{"modifiers":{"speed":{"add_pct":1e308,"set":{"min":0.0,"max":1e-306}}}},
             "world":{"mutators":{"entries":["double"]}}},
            {"id":"vary_both","name":"Vary both","description":"Vary both",
             "base":{"modifiers":{"speed":{"add_pct":1e308,"set":{"min":0.0,"max":1e-306},"mul":{"min":1.0,"max":2.0}}}},
             "world":{"mutators":{"entries":["double"]}}},
            {"id":"fixed","name":"Fixed","description":"Fixed",
             "base":{"modifiers":{"speed":{"add_pct":1e308,"mul":1e-308}}}}
        ]),
        json!({"presets":{"double":{"mutator_key":"speed","modifiers":{"speed":{"mul":2.0}}}}}),
    );
    let (ranged, fixed) = parsed.modes.split_at(3);
    let mut rng = StdRng::seed_from_u64(0);
    for mode in ranged {
        let outcome = draw_world_mutators(
            mode.world.mutators.as_ref().unwrap(),
            &parsed,
            |entry| WorldMutatorAdmission::admit_for_mode(mode, entry),
            &mut rng,
        );
        let [sampled @ SampledWorldMutator::Player(entry)] = outcome.selected.as_slice() else {
            panic!("expected one sampled speed preset for {}", mode.id)
        };
        assert_eq!(
            sampled.key_occupancy_for_mode(mode),
            KeyOccupancy::Occupied(MutatorKey::Speed),
            "{}",
            mode.id
        );
        assert_eq!(outcome.occupied_keys, BTreeSet::from([MutatorKey::Speed]));
        assert!(outcome.indeterminate_keys.is_empty());

        let mut fixed = OverlayStack::team_base(&fixed[0], true);
        let before = fixed.clone().resolve(&mut rng).modifiers.speed;
        fixed.push(OverlayPriority::WorldMutator, &entry.pack);
        let after = fixed.resolve(&mut rng).modifiers.speed;
        assert_eq!((before, after), (1.0, 2.0));
    }
}

#[test]
fn mode_head_scale_does_not_reject_world_big_head_or_suppress_solo() {
    let parsed = config(
        json!([{
            "id":"m","name":"Mode","description":"Mode",
            "base":{"modifiers":{"head_scale":1.0}},
            "world":{"mutators":{"count":2,"entries":["head_a","head_b"]}},
            "grants":[{"id":"solo","layer":"solo_mutator","select":{"kind":"per_drawn_entry","count":1},
                       "payload":{"self_pool":["solo_head"]}}]
        }]),
        json!({"presets":{
            "head_a":{"mutator_key":"big_head","mechanisms":{"big_head":{}},"modifiers":{"speed":1.5}},
            "head_b":{"mutator_key":"big_head","mechanisms":{"big_head":{}},"modifiers":{"speed":1.5}},
            "solo_head":{"mutator_key":"big_head","modifiers":{"head_scale":{"set":1.5}}}
        }}),
    );
    let mode = &parsed.modes[0];
    let mut rng = StdRng::seed_from_u64(3);
    let outcome = draw_world_mutators(
        mode.world.mutators.as_ref().unwrap(),
        &parsed,
        |entry| WorldMutatorAdmission::admit_for_mode(mode, entry),
        &mut rng,
    );
    let [SampledWorldMutator::Player(entry)] = outcome.selected.as_slice() else {
        panic!("expected exactly one admitted BigHead preset");
    };
    assert!(!outcome.occupied_keys.contains(&MutatorKey::BigHead));
    let mut stack = OverlayStack::team_base(mode, true);
    stack.push(OverlayPriority::WorldMutator, &entry.pack);
    let composed = stack.resolve(&mut rng);
    assert_eq!(composed.modifiers.head_scale, Some(1.0));
    assert_eq!(composed.modifiers.speed, 1.5);

    let player = GrantRecipient {
        player: 7,
        team: RuleTeam::Terrorists,
    };
    let plan = plan_grant_channel(
        &mode.grants[0],
        &parsed,
        GrantContext {
            recipients: &[player],
            leader: None,
            occupied_world_keys: &outcome.occupied_keys,
        },
        |_, _| true,
        &mut rng,
    );
    assert!(matches!(plan.as_slice(), [PlannedGrant { assignment: GrantAssignment::Auto(entry), .. }] if entry.id == "solo_head"));
}

#[test]
fn sampled_big_head_occupies_only_when_round_activation_hits() {
    let parsed = config(
        json!([{"id":"m","name":"Mode","description":"Mode","world":{"mutators":{"entries":["head"]}}}]),
        json!({"presets":{"head":{"mutator_key":"big_head","mechanisms":{"big_head":{"chance":0.5,"min_scale":1,"max_scale":2}}}}}),
    );
    let mode = &parsed.modes[0];
    let settings = mode.world.mutators.as_ref().unwrap();
    let mut hits = 0;
    let mut misses = 0;
    for seed in 0..32 {
        let outcome = draw_world_mutators(
            settings,
            &parsed,
            |entry| WorldMutatorAdmission::admit_for_mode(mode, entry),
            &mut StdRng::seed_from_u64(seed),
        );
        let [SampledWorldMutator::Player(entry)] = outcome.selected.as_slice() else {
            panic!("expected one sampled BigHead preset for seed {seed}");
        };
        let occupied = outcome.occupied_keys.contains(&MutatorKey::BigHead);
        match entry.pack.mechanisms.big_head {
            OptionalOverride::Value(settings) => {
                hits += 1;
                assert_eq!(settings.chance, 1.0, "BigHead should not re-roll after activation");
                assert!(occupied, "seed {seed}");
            }
            OptionalOverride::Unset => {
                misses += 1;
                assert!(!occupied, "seed {seed}");
            }
            OptionalOverride::Clear => panic!("a missed activation must not clear lower layers"),
        }
    }
    assert!(hits > 0 && misses > 0, "expected both activation outcomes: {hits} hits, {misses} misses");
}

#[test]
fn sole_eligible_choice_card_is_delivered_automatically() {
    let parsed = config(
        json!([{
            "id":"m","name":"Mode","description":"Mode",
            "grants":[{"id":"solo","layer":"solo_mutator","select":{"kind":"random_players","count":1},
                       "delivery":{"kind":"choice_card","offer_count":2},
                       "payload":{"self_pool":["speed","gravity"]}}]
        }]),
        json!({"presets":{
            "speed":{"mutator_key":"speed","modifiers":{"speed":0.8}},
            "gravity":{"mutator_key":"gravity","modifiers":{"gravity":0.5}}
        }}),
    );
    let channel = &parsed.modes[0].grants[0];
    let player = GrantRecipient {
        player: 7,
        team: RuleTeam::Terrorists,
    };
    let mut rng = StdRng::seed_from_u64(11);
    let mut plan = |occupied_world_keys| {
        plan_grant_channel(
            channel,
            &parsed,
            GrantContext {
                recipients: &[player],
                leader: None,
                occupied_world_keys,
            },
            |_, _| true,
            &mut rng,
        )
    };
    let unfiltered = BTreeSet::new();
    assert!(matches!(&plan(&unfiltered)[0].assignment, GrantAssignment::ChoiceOffer { offers, .. } if offers.len() == 2));
    let occupied = BTreeSet::from([MutatorKey::Speed]);
    let grants = plan(&occupied);
    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0].recipient, player);
    assert!(matches!(&grants[0].assignment, GrantAssignment::Auto(entry) if entry.id == "gravity"));
}

#[test]
fn grant_recipient_selection_delivery_and_aura_preserve_frozen_packs() {
    let parsed = config(
        json!([{
            "id":"g","name":"Grants","description":"Grants",
            "grants":[{"id":"role","select":{"kind":"all_players"},"payload":{
                "self_pool":["potent","weak","other"],"team_aura_pool":["team"],"aura_include_self":false
            }}]
        }]),
        json!({"presets":{
            "potent":{"weight":1000,"modifiers":{"health":{"min":130,"max":170},"speed":{"mul":{"min":1.4,"max":1.8}}}},
            "weak":{"modifiers":{"health":105}},
            "other":{"modifiers":{"health":110}},
            "team":{"modifiers":{"armor":{"min":35,"max":85}}}
        }}),
    );
    let mut channel = parsed.modes[0].grants[0].clone();
    let players = [
        GrantRecipient {
            player: 1,
            team: RuleTeam::Terrorists,
        },
        GrantRecipient {
            player: 2,
            team: RuleTeam::Terrorists,
        },
        GrantRecipient {
            player: 3,
            team: RuleTeam::CounterTerrorists,
        },
    ];
    let occupied = BTreeSet::new();
    let mut rng = StdRng::seed_from_u64(401);
    let mut plan = |channel: &GrantChannel, leader| {
        plan_grant_channel(
            channel,
            &parsed,
            GrantContext {
                recipients: &players,
                leader,
                occupied_world_keys: &occupied,
            },
            |_, _| true,
            &mut rng,
        )
    };
    assert_eq!(plan(&channel, None).len(), 3);
    channel.select = GrantSelect::PerTeam { count: 1 };
    let per_team = plan(&channel, None);
    assert_eq!(per_team.len(), 2);
    assert_ne!(per_team[0].recipient.team, per_team[1].recipient.team);
    channel.select = GrantSelect::RandomPlayers { count: 2, chance: 0.0 };
    assert!(plan(&channel, None).is_empty());
    channel.select = GrantSelect::RandomPlayers { count: 2, chance: 1.0 };
    let random = plan(&channel, None);
    assert_eq!(random.len(), 2);
    assert_ne!(random[0].recipient, random[1].recipient);
    channel.select = GrantSelect::PeriodicLeader {};
    assert!(plan(&channel, periodic_leader_handoff(Some(players[1]), Some(players[1]))).is_empty());
    let leader = periodic_leader_handoff(Some(players[1]), Some(players[2]));
    let planned = plan(&channel, leader);
    assert_eq!(planned.len(), 1);
    assert_eq!(planned[0].recipient, players[2]);
    let aura = planned[0].team_aura.as_ref().unwrap();
    assert_eq!(aura.id, "team");
    assert!(!planned[0].aura_include_self);
    let armor = aura.pack.modifier_layers[0]
        .armor
        .as_ref()
        .unwrap()
        .set
        .as_ref()
        .unwrap()
        .as_fixed()
        .unwrap();
    assert!((35..=85).contains(&armor));
    channel.delivery = GrantDelivery::Auto { chance: 0.0 };
    assert!(plan(&channel, leader).is_empty());

    channel.delivery = GrantDelivery::ChoiceCard {
        offer_count: 3,
        timeout_seconds: 9.0,
        allow_skip_random: false,
        passive: None,
    };
    let choices = plan(&channel, leader);
    let GrantAssignment::ChoiceOffer {
        offers,
        timeout_seconds,
        allow_skip_random,
        ..
    } = &choices[0].assignment
    else {
        panic!()
    };
    assert_eq!((*timeout_seconds, *allow_skip_random), (9.0, false));
    assert_eq!(offers.len(), 3);
    let mut hits = BTreeMap::new();
    for _ in 0..300 {
        *hits.entry(pick_timeout_fallback(offers, &mut rng).unwrap().id.as_str()).or_insert(0) += 1;
    }
    assert_eq!(hits.len(), 3);
    assert!(hits.values().all(|&count| (70..130).contains(&count)), "{hits:?}");

    let card = offers.iter().find(|entry| entry.id == "potent").unwrap();
    let mut stack = OverlayStack::default();
    stack.push(OverlayPriority::Role, &card.pack);
    stack.push(OverlayPriority::TeamAura, &aura.pack);
    let initial = stack.clone().resolve(&mut rng);
    let respawned = stack.resolve(&mut StdRng::seed_from_u64(27));
    assert_eq!(initial, respawned);
    assert!((130..=170).contains(&initial.modifiers.health));
    assert_eq!(initial.modifiers.armor, armor);
    assert!((1.4..=1.8).contains(&initial.modifiers.speed));
}

#[test]
fn boss_evolution_handoff_draws_only_for_the_new_incumbent() {
    let parsed = config(
        json!([{
            "id":"boss","name":"Boss","description":"Boss",
            "world":{"boss_evolution":{"boss_pool":["speed","gravity"]}}
        }]),
        json!({"presets":{
            "speed":{"modifiers":{"speed":1.5}},
            "gravity":{"modifiers":{"gravity":{"min":0.3,"max":0.5}}}
        }}),
    );
    let settings = parsed.modes[0].world.boss_evolution.as_ref().unwrap();
    let old = GrantRecipient {
        player: 4,
        team: RuleTeam::Terrorists,
    };
    let next = GrantRecipient {
        player: 5,
        team: RuleTeam::CounterTerrorists,
    };
    let mut rng = StdRng::seed_from_u64(22);
    assert!(draw_boss_handoff(settings, &parsed, Some(old), Some(old), |_, _| panic!("no handoff"), &mut rng).is_none());
    let grant = draw_boss_handoff(settings, &parsed, Some(old), Some(next), |_, entry| entry.id == "gravity", &mut rng).unwrap();
    assert_eq!(grant.recipient, next);
    let GrantAssignment::Auto(entry) = grant.assignment else { panic!() };
    assert_eq!(entry.id, "gravity");
    let value = entry.pack.modifier_layers[0]
        .gravity
        .as_ref()
        .unwrap()
        .mul
        .as_ref()
        .unwrap()
        .as_fixed()
        .unwrap();
    assert!((0.3..=0.5).contains(&value));
}

#[test]
fn per_drawn_entry_is_distinct_by_entry_not_by_recipient() {
    let parsed = mutator_config();
    let mut channel = parsed.modes[0].grants[0].clone();
    channel.select = GrantSelect::PerDrawnEntry { count: 8, chance: 1.0 };
    let players = [
        GrantRecipient {
            player: 1,
            team: RuleTeam::Terrorists,
        },
        GrantRecipient {
            player: 2,
            team: RuleTeam::CounterTerrorists,
        },
    ];
    let outcome = plan_grant_channel(
        &channel,
        &parsed,
        GrantContext {
            recipients: &players,
            leader: None,
            occupied_world_keys: &BTreeSet::new(),
        },
        |player, _| player == players[1],
        &mut StdRng::seed_from_u64(43),
    );
    assert_eq!(outcome.len(), 2);
    assert!(outcome.iter().all(|planned| planned.recipient == players[1]));
    let ids: BTreeSet<_> = outcome
        .iter()
        .map(|planned| match &planned.assignment {
            GrantAssignment::Auto(entry) => entry.id.as_str(),
            _ => panic!(),
        })
        .collect();
    assert_eq!(ids, BTreeSet::from(["float_solo", "slow_solo"]));
}

fn rule(value: Value) -> EventRule {
    serde_json::from_value::<EventRuleInput>(value)
        .unwrap()
        .resolve(&BTreeMap::new(), "test")
        .unwrap()
}

fn context(event: RuleEvent) -> RuleContext {
    RuleContext {
        event,
        now: 1.0,
        self_health: 50,
        self_team: RuleTeam::CounterTerrorists,
        real_client: true,
        target: None,
        bullet_impact: false,
    }
}

#[test]
fn matches_all_nine_triggers_with_owner_and_target_conditions() {
    let enemy = Some(RuleTarget { alive: true, enemy: true });
    let ally = Some(RuleTarget { alive: true, enemy: false });
    let dead_enemy = Some(RuleTarget { alive: false, enemy: true });
    let cases = [
        (json!({"trigger":"on_spawn"}), RuleEvent::Spawn, None, RuleEvent::Death, None),
        (
            json!({"trigger":"on_kill","enemy_only":true}),
            RuleEvent::Kill,
            dead_enemy,
            RuleEvent::Kill,
            ally,
        ),
        (json!({"trigger":"on_death"}), RuleEvent::Death, None, RuleEvent::Spawn, None),
        (
            json!({"trigger":"on_hurt","source":"direct_firearm"}),
            RuleEvent::Hurt { direct_firearm: true },
            enemy,
            RuleEvent::Hurt { direct_firearm: false },
            enemy,
        ),
        (
            json!({"trigger":"on_lethal","sources":["fall"]}),
            RuleEvent::Lethal { source: LethalSource::Fall },
            None,
            RuleEvent::Lethal { source: LethalSource::Burn },
            None,
        ),
        (json!({"trigger":"on_fire"}), RuleEvent::Fire, None, RuleEvent::Spawn, None),
        (
            json!({"trigger":"on_hit","source":"any_player_damage","require_health_loss":false,"include_lethal":false}),
            RuleEvent::Hit {
                direct_firearm: false,
                lethal: false,
                health_loss: false,
            },
            ally,
            RuleEvent::Hit {
                direct_firearm: true,
                lethal: true,
                health_loss: true,
            },
            dead_enemy,
        ),
        (
            json!({"trigger":"on_inspect","with":"knife"}),
            RuleEvent::Inspect {
                weapon: InspectWeapon::Knife,
            },
            enemy,
            RuleEvent::Inspect {
                weapon: InspectWeapon::AnyWeapon,
            },
            enemy,
        ),
        (
            json!({"trigger":"on_interval","interval_seconds":2,"team_relation":"ally"}),
            RuleEvent::Interval { elapsed_seconds: 2.0 },
            ally,
            RuleEvent::Interval { elapsed_seconds: 1.0 },
            enemy,
        ),
    ];
    let mut rng = StdRng::seed_from_u64(44);
    for (when, event, target, wrong_event, wrong_target) in cases {
        let action = if matches!(event, RuleEvent::Death) {
            json!({"action":"revive"})
        } else {
            json!({"action":"heal","fixed":3})
        };
        let rule = rule(json!({"when":when,"uses_per_life":2,"cooldown_seconds":1,
            "if":{"self_min_health":40,"self_max_health":60,"self_team":"counter_terrorists",
                  "target_present":target.is_some(),"target_alive":target.is_some_and(|t| t.alive)},
            "do":[action]
        }));
        let mut tracker = RuleTracker::default();
        let good = RuleContext { target, ..context(event) };
        let mut attempt = |ctx: &RuleContext| {
            if matches!(rule.when, RuleTrigger::OnLethal { .. }) {
                tracker.evaluate_lethal(0, &rule, ctx, |_| true, |hp| hp == 1, &mut rng)
            } else {
                tracker.evaluate(0, &rule, ctx, |_| true, &mut rng)
            }
        };
        for bad in [
            RuleContext {
                target: wrong_target,
                ..context(wrong_event)
            },
            RuleContext { self_health: 39, ..good },
            RuleContext { self_health: 61, ..good },
            RuleContext {
                self_team: RuleTeam::Terrorists,
                ..good
            },
        ] {
            assert!(attempt(&bad).is_none(), "{when} unexpectedly accepted {bad:?}");
        }
        assert!(attempt(&good).is_some(), "{when} rejected {good:?}");
    }
}

#[test]
fn solo_intervals_allow_self_actions_but_require_a_matching_other_for_targeted_actions() {
    let when = json!({"trigger":"on_interval","interval_seconds":2,"team_relation":"ally"});
    let solo = rule(json!({"when":when,"if":{"target_present":false,"target_alive":false},"do":[{"action":"heal","fixed":3}]}));
    let other = rule(json!({"when":when,"do":[{"action":"world_chicken","target":"other",
        "placement":{"radius_units":[64,64],"floor_probe_units":48,"candidate_count":4},
        "ttl_seconds":6,"max_owned":1,"max_total_world":2}]}));
    let ctx = context(RuleEvent::Interval { elapsed_seconds: 2.0 });
    let mut tracker = RuleTracker::default();
    let mut rng = StdRng::seed_from_u64(58);
    assert!(tracker.evaluate(0, &solo, &ctx, |_| true, &mut rng).is_some());
    for target in [
        None,
        Some(RuleTarget { alive: true, enemy: true }),
        Some(RuleTarget { alive: false, enemy: false }),
    ] {
        assert!(tracker.evaluate(1, &other, &RuleContext { target, ..ctx }, |_| true, &mut rng).is_none());
    }
    let ally = RuleContext {
        target: Some(RuleTarget { alive: true, enemy: false }),
        ..ctx
    };
    assert!(tracker.evaluate(0, &solo, &ally, |_| true, &mut rng).is_none());
    assert!(tracker.evaluate(1, &other, &ally, |_| true, &mut rng).is_some());
}

#[test]
fn kill_rules_allow_world_chicken_for_the_enemy_corpse_but_reject_live_enemy_actions() {
    let kill = |action| json!({"when":{"trigger":"on_kill"},"do":[action]});
    let chicken = rule(kill(json!({"action":"world_chicken","target":"enemy",
        "placement":{"radius_units":[64,64],"floor_probe_units":48,"candidate_count":4},
        "ttl_seconds":6,"max_owned":1,"max_total_world":2})));
    let mut tracker = RuleTracker::default();
    let mut rng = StdRng::seed_from_u64(59);
    let killed = |enemy| RuleContext {
        target: Some(RuleTarget { enemy, alive: false }),
        ..context(RuleEvent::Kill)
    };
    assert!(tracker.evaluate(0, &chicken, &killed(false), |_| true, &mut rng).is_none());
    assert!(tracker.evaluate(0, &chicken, &killed(true), |_| true, &mut rng).is_some());
    let knockback: EventRuleInput = serde_json::from_value(kill(json!({"action":"knockback","impulse":1}))).unwrap();
    assert!(
        knockback
            .resolve(&BTreeMap::new(), "test")
            .unwrap_err()
            .contains("requires a living target")
    );
    let fractional_heal: EventRuleInput = serde_json::from_value(kill(json!({"action":"heal","damage_fraction":0.25}))).unwrap();
    assert!(
        fractional_heal
            .resolve(&BTreeMap::new(), "test")
            .unwrap_err()
            .contains("heal.damage_fraction")
    );
    let chain: EventRuleInput = serde_json::from_value(kill(json!({"action":"chain_damage","fraction":0.5,"radius":128}))).unwrap();
    let error = chain.resolve(&BTreeMap::new(), "test").unwrap_err();
    assert!(error.contains("include_lethal: true") && error.contains("if.target_alive: false"));
}

#[test]
fn branch_filtering_preserves_surviving_weights_and_empty_selection_preserves_quota() {
    let rule = rule(json!({
        "when":{"trigger":"on_inspect","with":"knife"},"uses_per_life":1,"cooldown_seconds":10,
        "do":{"pick_branch":[
            {"id":"enemy","weight":1000,"do":[{"action":"temporary_chicken","duration_seconds":1}]},
            {"id":"one","weight":1,"do":[{"action":"heal","fixed":1}]},
            {"id":"three","weight":3,"do":[{"action":"heal","fixed":3}]}
        ]}
    }));
    let context = context(RuleEvent::Inspect {
        weapon: InspectWeapon::Knife,
    });
    let mut rng = StdRng::seed_from_u64(442);
    let mut tracker = RuleTracker::default();
    assert!(tracker.evaluate(0, &rule, &context, |_| false, &mut rng).is_none());
    assert!(tracker.evaluate(0, &rule, &context, |_| true, &mut rng).is_some());
    assert!(tracker.evaluate(0, &rule, &context, |_| true, &mut rng).is_none());

    let mut threes = 0;
    for _ in 0..400 {
        let actions = select_executable_actions(&rule.action_plan, &context, |_| true, &mut rng).unwrap();
        match actions[0] {
            RuleAction::Heal { fixed: Some(3), .. } => threes += 1,
            RuleAction::Heal { fixed: Some(1), .. } => {}
            ref action => panic!("unexpected {action:?}"),
        }
    }
    assert!((265..335).contains(&threes), "{threes} weighted picks of 400");
}

#[test]
fn lethal_commits_only_after_confirmed_one_hp_write() {
    let lethal = rule(json!({
        "slot":"save","when":{"trigger":"on_lethal","sources":["fall"]},"cooldown_seconds":5,"uses_per_life":2,
        "do":[{"action":"visual_invisibility","duration_seconds":2}]
    }));
    let mut tracker = RuleTracker::default();
    let mut rng = StdRng::seed_from_u64(1);
    let mut lethal_event = context(RuleEvent::Lethal { source: LethalSource::Fall });
    assert!(tracker.evaluate(0, &lethal, &lethal_event, |_| true, &mut rng).is_none());

    let mut attempted_hp = None;
    assert!(
        tracker
            .evaluate_lethal(
                0,
                &lethal,
                &lethal_event,
                |_| true,
                |hp| {
                    attempted_hp = Some(hp);
                    false
                },
                &mut rng
            )
            .is_none()
    );
    assert_eq!(attempted_hp, Some(1));
    let lock = |hp| hp == 1;
    let mut health = 100;
    let decision = tracker
        .evaluate_lethal(
            0,
            &lethal,
            &lethal_event,
            |_| true,
            |hp| {
                health = hp;
                true
            },
            &mut rng,
        )
        .unwrap();
    assert_eq!(health, 1);
    assert!(matches!(decision.actions, [RuleAction::VisualInvisibility { .. }]));
    lethal_event.now = 4.0;
    assert!(
        tracker
            .evaluate_lethal(1, &lethal, &lethal_event, |_| true, |_| panic!("still cooling down"), &mut rng)
            .is_none(),
        "same slot retains cooldown after overlay swap"
    );
    lethal_event.now = 6.0;
    assert!(tracker.evaluate_lethal(1, &lethal, &lethal_event, |_| true, lock, &mut rng).is_some());
    lethal_event.now = 100.0;
    assert!(
        tracker
            .evaluate_lethal(1, &lethal, &lethal_event, |_| true, |_| panic!("uses spent"), &mut rng)
            .is_none()
    );
    tracker.start_life();
    assert!(tracker.evaluate_lethal(1, &lethal, &lethal_event, |_| true, lock, &mut rng).is_some());
}

#[test]
fn fire_reserves_cooldown_at_enqueue_time() {
    let mut tracker = RuleTracker::default();
    let mut rng = StdRng::seed_from_u64(1);
    let fire = rule(json!({
        "when":{"trigger":"on_fire"},"cooldown_seconds":1.5,
        "do":[{"action":"disarm_or_switch_weapon","drop_weight":1,"switch_weight":1}]
    }));
    let mut fired = context(RuleEvent::Fire);
    assert!(tracker.evaluate(2, &fire, &fired, |_| true, &mut rng).is_some());
    fired.now = 2.4;
    assert!(tracker.evaluate(2, &fire, &fired, |_| true, &mut rng).is_none());
    fired.now = 2.5;
    assert!(tracker.evaluate(2, &fire, &fired, |_| true, &mut rng).is_some());
}

#[test]
fn revive_can_spend_use_before_failed_roll_and_hold_it_across_respawn() {
    for (scope, consume, expected_after_respawn) in [("round_connection", true, false), ("life", true, true), ("round_connection", false, true)] {
        let mut rule = rule(json!({
            "when":{"trigger":"on_death"},"chance":0,"uses_per_life":1,"limit_scope":scope,
            "do":[{"action":"revive","at_death_spot":true,"consume_uses_before_chance":consume}]
        }));
        let mut tracker = RuleTracker::default();
        let mut rng = StdRng::seed_from_u64(9);
        let death = context(RuleEvent::Death);
        assert!(tracker.evaluate(0, &rule, &death, |_| true, &mut rng).is_none());
        tracker.start_life();
        rule.chance = 1.0;
        assert_eq!(tracker.evaluate(0, &rule, &death, |_| true, &mut rng).is_some(), expected_after_respawn);
        tracker.reset();
        assert!(tracker.evaluate(0, &rule, &death, |_| true, &mut rng).is_some());
    }
}

#[test]
fn weapon_draws_share_only_matching_plans_and_repeat_when_slots_are_exhausted() {
    use super::loadout::WeaponsPlanInput;
    let parse = |value: Value| {
        serde_json::from_value::<WeaponsPlanInput>(value)
            .unwrap()
            .resolve(WeaponsPolicy::Merge, &BTreeMap::new(), "test")
            .unwrap()
    };
    let plan = parse(json!({"give":["hegrenade"],"pick":[{"from":["ak47","m4a1","p250"],"count":5,"distinct_slots":true}]}));
    let mut cache = SharedWeaponDraws::default();
    let mut rng = StdRng::seed_from_u64(36);
    let first = cache.sample(&plan, &mut rng);
    assert_eq!(first[0], "hegrenade");
    assert_eq!(first.len(), 6);
    assert_ne!(crate::weapon_slot(&first[1]), crate::weapon_slot(&first[2]));
    assert_eq!(first, cache.sample(&plan.clone(), &mut StdRng::seed_from_u64(91)));
    let distinct = parse(json!(["awp", "deagle"]));
    assert_eq!(distinct.draw_group, plan.draw_group);
    assert_eq!(cache.sample(&distinct, &mut rng), ["awp", "deagle"]);
    let separate_group = WeaponsPlan {
        draw_group: "other".into(),
        ..plan.clone()
    };
    let mut seeded = StdRng::seed_from_u64(2);
    assert_eq!(
        cache.sample(&separate_group, &mut seeded),
        sample_weapons_plan(&plan, &mut StdRng::seed_from_u64(2))
    );
}

#[test]
fn clutch_underdog_evaluates_disparity_casualty_hp_ratio_and_team_filter() {
    let parsed = config(
        json!([{
            "id": "clutch_knife",
            "name": "Clutch",
            "description": "Clutch test",
            "grants": [{
                "id": "underdog",
                "select": {
                    "kind": "clutch_underdog",
                    "max_alive": 1,
                    "min_enemy_alive": 3,
                    "min_enemy_ratio": 3.0,
                    "min_enemy_hp_ratio": 1.5,
                    "require_casualty": true
                },
                "delivery": { "kind": "choice_card", "offer_count": 2, "passive": true },
                "payload": {
                    "self_pool": [
                        { "inline": { "modifiers": { "health": 150 } } },
                        { "inline": { "modifiers": { "speed": 1.25 } } }
                    ]
                }
            }]
        }]),
        json!({}),
    );
    let channel = &parsed.modes[0].grants[0];
    let p = |slot, team, health| ClutchPlayer {
        recipient: GrantRecipient { player: slot, team },
        health,
    };
    let peaks_after_deaths = ClutchRoundPeaks {
        peak_alive_t: 3,
        peak_alive_ct: 3,
    };
    let occupied = BTreeSet::new();
    let mut rng = StdRng::seed_from_u64(7);

    // 1v3 after casualties and healthy enemies triggers passive ChoiceOffer for surviving T player.
    let roster_1v3 = vec![
        p(1, RuleTeam::Terrorists, 100),
        p(2, RuleTeam::CounterTerrorists, 80),
        p(3, RuleTeam::CounterTerrorists, 80),
        p(4, RuleTeam::CounterTerrorists, 80),
    ];
    let planned = plan_clutch_grant_channel(channel, &parsed, &roster_1v3, peaks_after_deaths, &occupied, |_, _| true, &mut rng);
    assert_eq!(planned.len(), 1);
    assert_eq!(
        planned[0].recipient,
        GrantRecipient {
            player: 1,
            team: RuleTeam::Terrorists
        }
    );
    assert!(matches!(
        &planned[0].assignment,
        GrantAssignment::ChoiceOffer { offers, passive: Some(true), .. } if offers.len() == 2
    ));

    // Tick-0 1v3 without casualties is blocked by require_casualty=true.
    let no_casualty_peaks = ClutchRoundPeaks {
        peak_alive_t: 1,
        peak_alive_ct: 3,
    };
    assert!(plan_clutch_grant_channel(channel, &parsed, &roster_1v3, no_casualty_peaks, &occupied, |_, _| true, &mut rng).is_empty());

    // 3 low-HP enemies (total 30 HP vs 100 HP) blocked by min_enemy_hp_ratio=1.5.
    let low_hp_enemies = vec![
        p(1, RuleTeam::Terrorists, 100),
        p(2, RuleTeam::CounterTerrorists, 10),
        p(3, RuleTeam::CounterTerrorists, 10),
        p(4, RuleTeam::CounterTerrorists, 10),
    ];
    assert!(plan_clutch_grant_channel(channel, &parsed, &low_hp_enemies, peaks_after_deaths, &occupied, |_, _| true, &mut rng).is_empty());

    // 1v2 does not satisfy min_enemy_alive=3.
    let roster_1v2 = vec![
        p(1, RuleTeam::Terrorists, 100),
        p(2, RuleTeam::CounterTerrorists, 100),
        p(3, RuleTeam::CounterTerrorists, 100),
    ];
    assert!(plan_clutch_grant_channel(channel, &parsed, &roster_1v2, peaks_after_deaths, &occupied, |_, _| true, &mut rng).is_empty());

    // team_filter restricts trigger to the specified team.
    let mut ct_only = channel.clone();
    ct_only.select = GrantSelect::ClutchUnderdog {
        max_alive: 1,
        min_enemy_alive: 3,
        min_enemy_ratio: None,
        min_enemy_hp_ratio: None,
        require_casualty: false,
        team_filter: Some(RuleTeam::CounterTerrorists),
    };
    assert!(plan_clutch_grant_channel(&ct_only, &parsed, &roster_1v3, peaks_after_deaths, &occupied, |_, _| true, &mut rng).is_empty());
}
