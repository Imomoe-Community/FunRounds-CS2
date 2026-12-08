// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use crate::text::{TextBundle, TextCatalog};
use rand::{SeedableRng, rngs::StdRng};
use std::collections::BTreeMap;
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};

fn minimal_main(modes_json: &str) -> String {
    format!(
        r#"{{
            "schema_version": 2,
            "modes": {modes_json}
        }}"#
    )
}

fn minimal_mode(id: &str, extra: &str) -> String {
    let sep = if extra.trim().is_empty() { "" } else { "," };
    format!(
        r#"{{
            "id": "{id}",
            "enabled": true,
            "name": "{id}",
            "description": "Test mode {id}"{sep}
            {extra}
        }}"#
    )
}

#[test]
fn numeric_eval_four_ops_three_stages_and_bounds() {
    let json = r#"{
        "schema_version": 2,
        "defaults": {
            "base": {
                "modifiers": {
                    "health": { "set": 100, "add": 50 },
                    "speed": { "set": 1.0, "add_pct": -0.20 },
                    "fall_damage_scale": 150.0,
                    "fire_rate": { "set": 1e-7 }
                }
            }
        },
        "modes": [{
            "id": "num_test",
            "enabled": true,
            "name": "Numeric",
            "description": "Numeric ops",
            "base": {
                "modifiers": {
                    "health": { "add_pct": 0.10, "mul": 2.0 },
                    "speed": { "mul": 1.5 },
                    "fire_rate": { "add": -100.0 }
                }
            }
        }]
    }"#;
    let cfg = load::Config::parse(json).expect("valid numeric config");
    let m = &cfg.modes[0];
    let mut stack = OverlayStack::default();
    stack.push(OverlayPriority::DefaultsBase, &m.defaults_base);
    stack.push(OverlayPriority::ModeBase, &m.base);
    let mut rng = StdRng::seed_from_u64(42);
    let state = stack.resolve(&mut rng);

    // stage 1 (set=100) + add (50) => 150; stage 2 (+10%) => 165; stage 3 (*2) => 330
    assert_eq!(state.modifiers.health, 330);
    // stage 1 (set=1.0), stage 2 (-20% => 0.8), stage 3 (*1.5 => 1.2)
    assert!((state.modifiers.speed - 1.2).abs() < 1e-5);
    // fall_damage_scale=150.0 preserved cleanly
    assert_eq!(state.modifiers.fall_damage_scale, Some(150.0));
    // fire_rate: stage 1 set=1e-7 + add=-100 -> clamped to 1e-6 lower bound
    assert!((state.modifiers.fire_rate - 1e-6).abs() < 1e-9);

    // Reject fire_rate <= 0 as static set literal
    let bad = r#"{
        "schema_version": 2,
        "modes": [{
            "id": "bad_fr",
            "enabled": true,
            "name": "Bad",
            "description": "Bad fire_rate",
            "base": { "modifiers": { "fire_rate": 0.0 } }
        }]
    }"#;
    assert!(load::Config::parse(bad).is_err());
}

#[test]
fn a1_a2_a3_bool_or_struct_and_parameterized_mechanisms() {
    let json = r#"{
        "schema_version": 2,
        "modes": [
            {
                "id": "bool_defaults",
                "enabled": true,
                "name": "Bool Defaults",
                "description": "True uses v1/spec defaults",
                "world": {
                    "taser_charge": 2.0,
                    "bunnyhop_convar": true,
                    "trampoline": true,
                    "bomb": {
                        "kind": "native",
                        "plant_time": { "min": 1.0, "max": 4.0 },
                        "bounce": true,
                        "mobile_blast": {},
                        "quick_defuse_no_kit_chance": 0.35,
                        "carrier_chicken": { "on_carrier_death": "blast" }
                    },
                    "football": {
                        "maps": {
                            "de_dust2": {
                                "kickoff": [0.0, 0.0, 0.0],
                                "ct_goal": { "min": [200.0, -50.0, 0.0], "max": [300.0, 50.0, 100.0] },
                                "t_goal": { "min": [-300.0, -50.0, 0.0], "max": [-200.0, 50.0, 100.0] }
                            }
                        },
                        "carry": {}
                    },
                    "boss_evolution": { "kill_growth": {} }
                },
                "base": {
                    "loadout": { "knives": 2, "weapons": ["decoy", "awp", "taser"] },
                    "visual": { "ghost": true },
                    "mechanisms": {
                        "throwing_knives": true,
                        "knife_fan": { "knives": 5, "cooldown_seconds": 3.0 },
                        "lifesteal": true,
                        "energy_shield": true,
                        "delayed_damage": true,
                        "medical_smoke": true,
                        "regeneration": { "delay_seconds": 3.0 },
                        "chicken_aura": { "radius": 250.0 },
                        "dodgeball": true,
                        "suicide": true,
                        "no_scope": true,
                        "self_push": "forced",
                        "chrono": { "teleport": true }
                    }
                }
            },
            {
                "id": "overrides",
                "enabled": true,
                "name": "Overrides",
                "description": "Custom parameters",
                "world": {
                    "taser_charge": 2.0,
                    "bunnyhop_convar": false,
                    "team_names": { "t": "Attack", "ct": "Defend" },
                    "world_scale": { "dropped_weapon": { "min": 0.8, "max": 2.0 } },
                    "periodic_speed": { "interval_seconds": 4.0, "draw": 1.5 },
                    "periodic_gravity": { "interval_seconds": 5.0, "draw": [{ "value": 0.4, "weight": 2 }, { "min": 0.8, "max": 1.2, "weight": 1 }] },
                    "boss_battle": { "count": 1, "post_boss_outcome": "ct_win", "boss_health_multiplier": 12.0, "boss_armor_multiplier": 2.0, "freeze_boss_during_prep": false, "block_challenger_ff": false }
                },
                "base": {
                    "loadout": { "weapons": ["taser", "decoy"] },
                    "modifiers": { "headshots": { "mode": "only", "melee_taser_multiplier": 2.5 } },
                    "visual": { "ghost": { "team_filter": "terrorists", "air_crouch_stealth": false, "hide_on_radar": false, "suppress_passive_sounds": false } },
                    "mechanisms": {
                        "knife_fan": { "knives": 3, "cooldown_seconds": 2.0, "auto_aim_range": 0.0, "knife": { "body_damage": 80.0 } },
                        "medical_smoke": { "heal_percent": 0.15, "heal_enemies": true },
                        "dodgeball": { "fixed_damage": 200.0, "remove_on_world_hit": false },
                        "chrono": { "teleport": { "max_distance": 1200.0, "freeze_speed_divisor": 200.0 }, "stasis": { "equal_health_seconds": 4.0, "interrupt_freeze_seconds": 1.0 } }
                    }
                },
                "teams": {
                    "ct": { "modifiers": { "headshots": "normal" }, "mechanisms": { "chicken_pose": { "run_speed": 420.0 } } }
                }
            },
            {
                "id": "partial_bhop",
                "enabled": true,
                "name": "Partial Bhop",
                "description": "Disable only remove_stamina",
                "world": {
                    "bunnyhop_convar": { "remove_stamina": false }
                },
                "base": {
                    "mechanisms": {
                        "wood_build": { "placements_per_round": 3 }
                    }
                }
            }
        ]
    }"#;

    let cfg = load::Config::parse(json).expect("valid A1/A2/A3 config");
    let d_mode = &cfg.modes[0];
    assert_eq!(
        d_mode.world.bunnyhop_convar,
        Some(BunnyhopConvarPolicy::Enabled(BunnyhopConvarSettings::default()))
    );
    assert_eq!(d_mode.world.trampoline, Some(TrampolineSettings::default()));
    let bomb = d_mode.world.bomb.as_ref().unwrap();
    assert_eq!(bomb.bounce, BoolOrStruct::Value(BombBounceSettings::default()));
    assert_eq!(bomb.mobile_blast, BombMobileBlastSettings::default());
    assert!((bomb.quick_defuse_no_kit_chance - 0.35).abs() < 1e-6);
    assert_eq!(
        bomb.carrier_chicken,
        Some(CarrierChickenSettingsV2 {
            on_carrier_death: crate::CarrierDeathPolicy::Fixed(crate::mode::CarrierDeathOutcome::Blast),
            blast_damage: 100.0,
            blast_radius: 288.0,
        })
    );
    assert_eq!(d_mode.world.football.as_ref().unwrap().carry, FootballCarrySettings::default());
    assert_eq!(
        d_mode.world.boss_evolution.as_ref().unwrap().kill_growth,
        BossKillGrowthSettings::default()
    );

    let mut stack = OverlayStack::default();
    stack.push(OverlayPriority::ModeBase, &d_mode.base);
    let mut rng = StdRng::seed_from_u64(1);
    let ds = stack.resolve(&mut rng);
    assert_eq!(ds.visual.ghost, Some(GhostSettings::default()));
    assert!(ds.visual.ghost.unwrap().air_crouch_stealth);
    assert!(ds.visual.ghost.unwrap().hide_on_radar);
    assert!(ds.visual.ghost.unwrap().suppress_passive_sounds);
    assert_eq!(ds.mechanisms.throwing_knives, Some(ThrowingKnivesSettings::default()));
    let kf = ds.mechanisms.knife_fan.unwrap();
    assert_eq!(kf.auto_aim_range, Some(256.0));
    assert!(!kf.knife.inherit_velocity);
    assert!(!kf.knife.allow_self_hit);
    assert_eq!(ds.mechanisms.lifesteal, Some(LifestealSettings::default()));
    assert_eq!(ds.mechanisms.energy_shield, Some(EnergyShieldSettings::default()));
    assert_eq!(ds.mechanisms.delayed_damage, Some(DelayedDamageSettings::default()));
    assert_eq!(ds.mechanisms.medical_smoke, Some(MedicalSmokeSettings::default()));
    assert_eq!(ds.mechanisms.regeneration.unwrap().heal, crate::HealingAmount::Fixed(2));
    assert_eq!(ds.mechanisms.chicken_aura.unwrap().heal, crate::HealingAmount::Fixed(3));
    assert_eq!(ds.mechanisms.dodgeball, Some(DodgeballSettings::default()));
    assert_eq!(ds.mechanisms.suicide, Some(SuicideSettings::default()));
    assert_eq!(ds.mechanisms.no_scope, Some(NoScopeSettings::default()));
    assert!(ds.mechanisms.self_push.unwrap().forced);
    assert_eq!(ds.mechanisms.chrono.unwrap().teleport, Some(ChronoTeleportSettings::default()));

    let mut stack3 = OverlayStack::default();
    stack3.push(OverlayPriority::ModeBase, &cfg.modes[2].base);
    let ps = stack3.resolve(&mut rng);
    assert_eq!(
        ps.mechanisms.wood_build,
        Some(WoodBuildSettings {
            placements_per_round: NonZeroU16::new(3).unwrap(),
            reach: 384.0,
            stage_health: [42, 90, 150],
            stage_interval_seconds: 0.40,
        })
    );

    // Check overrides mode
    let o_mode = &cfg.modes[1];
    assert_eq!(o_mode.world.bunnyhop_convar, Some(BunnyhopConvarPolicy::DisableCore));
    assert_eq!(
        o_mode.world.team_names,
        Some(TeamNamesSettings {
            t: Some("Attack".into()),
            ct: Some("Defend".into())
        })
    );
    let bb = o_mode.world.boss_battle.as_ref().unwrap();
    assert_eq!(bb.boss_health_multiplier, 12.0);
    assert!(!bb.freeze_boss_during_prep);
    let mut stack2 = OverlayStack::default();
    stack2.push(OverlayPriority::ModeBase, &o_mode.base);
    let os = stack2.resolve(&mut rng);
    assert_eq!(
        os.modifiers.headshots,
        HeadshotsSettings {
            mode: HeadshotsMode::Only,
            melee_taser_multiplier: 2.5
        }
    );
    let okf = os.mechanisms.knife_fan.unwrap();
    assert_eq!(okf.auto_aim_range, None); // 0.0 normalizes to None
    assert_eq!(okf.knife.body_damage, 80.0);
    assert!(!okf.knife.inherit_velocity);
    assert_eq!(os.mechanisms.medical_smoke.unwrap().heal, crate::HealingAmount::Percent(0.15));
    assert_eq!(
        os.mechanisms.dodgeball,
        Some(DodgeballSettings {
            damage: DodgeballDamageSpec::Fixed { fixed_damage: 200.0 },
            remove_on_world_hit: false
        })
    );
    let mut stack2_ct = OverlayStack::default();
    stack2_ct.push(OverlayPriority::ModeBase, &o_mode.base);
    stack2_ct.push(OverlayPriority::Team, o_mode.teams.ct.as_ref().unwrap());
    let os_ct = stack2_ct.resolve(&mut rng);
    assert_eq!(os_ct.mechanisms.chicken_pose.unwrap().run_speed, 420.0);

    // Partial bhop keeps auto_bunnyhop=true, ignore_weapon_speed_accel=true
    assert_eq!(
        cfg.modes[2].world.bunnyhop_convar,
        Some(BunnyhopConvarPolicy::Enabled(BunnyhopConvarSettings {
            auto_bunnyhop: true,
            remove_stamina: false,
            ignore_weapon_speed_accel: true
        }))
    );

    // Reject conflicting heal/heal_percent and dodgeball damage_multiplier/fixed_damage
    for bad_mech in [
        r#""medical_smoke": { "heal": 5, "heal_percent": 0.1 }"#,
        r#""regeneration": { "heal": 2, "heal_percent": 0.1 }"#,
        r#""dodgeball": { "damage_multiplier": 10.0, "fixed_damage": 50.0 }"#,
    ] {
        let bad = minimal_main(&format!(
            "[{}]",
            minimal_mode("bad", &format!(r#""base": {{ "mechanisms": {{ {bad_mech} }} }}"#))
        ));
        assert!(load::Config::parse(&bad).is_err(), "expected error for {bad_mech}");
    }
}

#[test]
fn default_blast_damage_at_full_radius_and_falloff_cutoff() {
    use std::f32::consts::PI;

    let blast = BlastSettings::default();
    assert_eq!(blast.player_damage(100, 400.0), 1000.0);
    assert!((blast.player_damage(100, 400.001) - (1000.0 - 0.001 * PI)).abs() < 0.001);
    assert!(blast.player_damage(100, 400.0 + 999.0 / PI) > 0.0);
    assert_eq!(blast.player_damage(100, 400.0 + 1000.0 / PI), 0.0);
    assert_eq!(blast.player_damage(0, 0.0), 0.0);
    for distance in [-1.0, f32::NAN, f32::INFINITY] {
        assert_eq!(blast.player_damage(100, distance), 0.0, "{distance}");
    }
}

#[test]
fn default_boss_growth_caps_new_stats_and_preserves_existing_overcap_stats() {
    let growth = BossKillGrowthSettings::default();
    let (hp, ap) = (crate::MAX_SETTLED_HEALTH, crate::MAX_NATIVE_ARMOR);
    assert_eq!(growth.grow(hp - 20, ap - 50), (hp, ap));
    assert_eq!(growth.grow(hp + 1, ap + 1), (hp + 1, ap + 1));
}

#[test]
fn draw_value_validation_and_sampling_and_loadout_merge_replace() {
    let bad_dv = r#"{
        "schema_version": 2,
        "modes": [{
            "id": "bad_dv",
            "enabled": true,
            "name": "Bad",
            "description": "Bad range",
            "world": { "world_scale": { "dropped_weapon": { "min": 2.0, "max": 1.0 } } }
        }]
    }"#;
    assert!(load::Config::parse(bad_dv).is_err());

    let dv: DrawValue<i32> = serde_json::from_str(r#"[{"value":10,"weight":1},{"min":20,"max":30,"integer":true,"weight":2}]"#).unwrap();
    dv.validate("test", 1, 100).unwrap();
    let mut rng = StdRng::seed_from_u64(7);
    for _ in 0..32 {
        let v = dv.sample(&mut rng);
        assert!(v == 10 || (20..=30).contains(&v));
    }

    // Loadout empty array without replace rejected; with replace accepted; orthogonal merge preserves knives/fast_switch
    let bad_empty = minimal_main(&format!("[{}]", minimal_mode("bad_empty", r#""base": { "loadout": { "weapons": [] } }"#)));
    assert!(load::Config::parse(&bad_empty).is_err());

    let ortho = r#"{
        "schema_version": 2,
        "defaults": {
            "base": {
                "loadout": {
                    "weapons": { "give": ["ak47"], "draw": "shared", "draw_group": "rifles" },
                    "knives": 2,
                    "fast_switch": true
                }
            }
        },
        "modes": [{
            "id": "ortho",
            "enabled": true,
            "name": "Ortho",
            "description": "Orthogonal loadout",
            "base": {
                "loadout": {
                    "weapons_policy": "replace",
                    "weapons": { "give": ["awp"], "draw": "shared", "draw_group": "snipers" },
                    "knives": 3
                }
            }
        }]
    }"#;
    let cfg = load::Config::parse(ortho).unwrap();
    let mut stack = OverlayStack::default();
    stack.push(OverlayPriority::DefaultsBase, &cfg.modes[0].defaults_base);
    stack.push(OverlayPriority::ModeBase, &cfg.modes[0].base);
    let mut rng = StdRng::seed_from_u64(0);
    let st = stack.resolve(&mut rng);
    assert_eq!(st.loadout.weapons.give, vec!["awp"]);
    assert!(st.loadout.fast_switch);
    assert_eq!(st.loadout.knives, 3);
    assert_eq!(st.loadout.weapons.shared_cache_key().unwrap().0, "snipers");
}

#[test]
fn dag_diamond_depth_cycle_and_cross_layer_exclude() {
    // Diamond: base_plus20 included via left & right should apply +20 ONCE!
    let diamond = r#"{
        "schema_version": 2,
        "presets": {
            "top": { "modifiers": { "health": { "add": 20 } } },
            "left": { "include": ["top"] },
            "right": { "include": ["top"] },
            "combined": { "include": ["left", "right"] },
            "unwanted": { "modifiers": { "armor": 99 } }
        },
        "defaults": {
            "base": { "include": ["combined", "unwanted"] }
        },
        "modes": [{
            "id": "diamond",
            "enabled": true,
            "name": "Diamond",
            "description": "Diamond DAG + exclude_presets",
            "base": { "exclude_presets": ["unwanted"] }
        }]
    }"#;
    let cfg = load::Config::parse(diamond).expect("diamond DAG valid");
    let m = &cfg.modes[0];
    let mut stack = OverlayStack::default();
    stack.push(OverlayPriority::DefaultsBase, &m.defaults_base);
    stack.push(OverlayPriority::ModeBase, &m.base);
    let mut rng = StdRng::seed_from_u64(0);
    let st = stack.resolve(&mut rng);
    // 100 base + 20 once = 120 (NOT 140), and unwanted excluded so armor = 0
    assert_eq!(st.modifiers.health, 120);
    assert_eq!(st.modifiers.armor, 0);

    // Cycle rejected
    let cycle = r#"{
        "schema_version": 2,
        "presets": {
            "a": { "include": ["b"] },
            "b": { "include": ["a"] }
        },
        "modes": [{ "id": "m", "enabled": true, "name": "M", "description": "M" }]
    }"#;
    assert!(load::Config::parse(cycle).unwrap_err().contains("cycle"));

    // Depth 32 passes; depth 33 fails
    let make_chain = |len: usize| {
        let mut presets = BTreeMap::new();
        for i in 0..len {
            let inc = if i + 1 < len { format!(r#"["p{}"]"#, i + 1) } else { "[]".into() };
            presets.insert(format!("p{i}"), format!(r#"{{ "include": {inc} }}"#));
        }
        let body = presets.into_iter().map(|(k, v)| format!(r#""{k}": {v}"#)).collect::<Vec<_>>().join(",");
        format!(
            r#"{{ "schema_version": 2, "presets": {{ {body} }}, "modes": [{{ "id": "d", "enabled": true, "name": "D", "description": "D", "base": {{ "include": ["p0"] }} }}] }}"#
        )
    };
    // Chain length 32 from inline mode.base -> p0 is depth 1 ... p31 is depth 32 -> OK
    assert!(load::Config::parse(&make_chain(32)).is_ok());
    // Chain length 33 -> p32 is depth 33 -> Err
    assert!(load::Config::parse(&make_chain(33)).unwrap_err().contains("maximum depth"));
}

#[test]
fn event_rules_deserialization_slots_triggers_and_nesting() {
    let json = r#"{
        "schema_version": 2,
        "presets": {
            "buff": { "modifiers": { "speed": 1.2 } }
        },
        "defaults": {
            "base": {
                "rules": [{
                    "id": "slot_rule",
                    "slot": "primary_fx",
                    "when": { "trigger": "on_hurt", "source": "enemy_damage" },
                    "do": [{ "action": "heal", "fixed": 5 }]
                }]
            }
        },
        "modes": [{
            "id": "rules_ok",
            "enabled": true,
            "name": "Rules",
            "description": "All flattened rule actions + slot override + on_inspect",
            "base": {
                "rules": [
                    {
                        "id": "override_slot",
                        "slot": "primary_fx",
                        "when": { "trigger": "on_inspect", "with": "knife" },
                        "if": { "self_min_health": 1, "self_max_health": 200, "target_present": true, "target_alive": true },
                        "do": [
                            { "action": "target_control", "effect": "hold", "duration_seconds": 1.5, "movement": true, "fire": false },
                            { "action": "body_scale", "scale": [0.5, 0.8], "duration_seconds": 2.0 },
                            { "action": "view_turn", "target": "enemy", "yaw_delta_degrees": [-90.0, 90.0] }
                        ]
                    },
                    {
                        "id": "knife_strike_and_chicken",
                        "when": { "trigger": "on_hit", "source": "enemy_damage" },
                        "do": [
                            { "action": "target_control", "effect": "arm_knife_strike", "strike_window_seconds": 2.5 },
                            {
                                "action": "world_chicken",
                                "target": "enemy",
                                "placement": { "radius_units": [32.0, 64.0], "floor_probe_units": 64.0, "candidate_count": 4 },
                                "ttl_seconds": 5.0,
                                "max_owned": 2,
                                "max_total_world": 8
                            }
                        ]
                    },
                    {
                        "id": "self_buff_on_fire",
                        "when": { "trigger": "on_fire" },
                        "do": [
                            { "action": "apply_preset", "target": "self", "preset": "buff", "duration_seconds": 3.0 },
                            { "action": "view_turn", "target": "self", "yaw_delta_degrees": [10.0, 20.0] }
                        ]
                    }
                ]
            }
        }]
    }"#;
    let cfg = load::Config::parse(json).expect("valid rules config");
    let m = &cfg.modes[0];
    let mut stack = OverlayStack::default();
    stack.push(OverlayPriority::DefaultsBase, &m.defaults_base);
    stack.push(OverlayPriority::ModeBase, &m.base);
    let mut rng = StdRng::seed_from_u64(0);
    let st = stack.resolve(&mut rng);
    assert_eq!(st.rules.len(), 3);
    assert!(!st.rules.iter().any(|r| r.id.as_deref() == Some("slot_rule")));

    // Unknown field on target_control rejected cleanly (deny_unknown_fields works without flatten error)
    let bad_unknown = minimal_main(&format!(
        "[{}]",
        minimal_mode(
            "bad_u",
            r#""base": { "rules": [{ "id": "r", "when": { "trigger": "on_inspect", "with": "knife" }, "do": [{ "action": "body_scale", "scale": [1.0, 1.0], "duration_seconds": 1.0, "extra": 1 }] }] }"#
        )
    ));
    assert!(load::Config::parse(&bad_unknown).is_err());

    // Reject mixed target_control fields
    let bad_tc = minimal_main(&format!(
        "[{}]",
        minimal_mode(
            "bad_tc",
            r#""base": { "rules": [{ "id": "r", "when": { "trigger": "on_inspect", "with": "knife" }, "do": [{ "action": "target_control", "effect": "hold", "duration_seconds": 1.0, "movement": true, "fire": false, "strike_window_seconds": 2.0 }] }] }"#
        )
    ));
    assert!(load::Config::parse(&bad_tc).is_err());

    // Reject enemy action on on_spawn / on_fire / on_death
    for (trig, act) in [
        (r#"{ "trigger": "on_spawn" }"#, r#"{ "action": "knockback", "impulse": 200.0 }"#),
        (
            r#"{ "trigger": "on_fire" }"#,
            r#"{ "action": "apply_preset", "target": "enemy", "preset": "buff", "duration_seconds": 2.0 }"#,
        ),
        (
            r#"{ "trigger": "on_death" }"#,
            r#"{ "action": "view_turn", "target": "both", "yaw_delta_degrees": [-45.0, 45.0] }"#,
        ),
    ] {
        let bad_t = format!(
            r#"{{ "schema_version": 2, "presets": {{ "buff": {{}} }}, "modes": [{{ "id": "bt", "enabled": true, "name": "B", "description": "B", "base": {{ "rules": [{{ "id": "r", "when": {trig}, "do": [{act}] }}] }} }}] }}"#
        );
        assert!(load::Config::parse(&bad_t).is_err(), "expected error for {trig} + {act}");
    }

    // Reject nested apply_preset
    let nested = r#"{
        "schema_version": 2,
        "presets": {
            "a": { "rules": [{ "id": "r1", "when": { "trigger": "on_fire" }, "do": [{ "action": "apply_preset", "target": "self", "preset": "b", "duration_seconds": 2.0 }] }] },
            "b": { "rules": [{ "id": "r2", "when": { "trigger": "on_fire" }, "do": [{ "action": "heal", "fixed": 10 }] }] },
            "c": { "rules": [{ "id": "r3", "when": { "trigger": "on_fire" }, "do": [{ "action": "apply_preset", "target": "self", "preset": "a", "duration_seconds": 2.0 }] }] }
        },
        "modes": [{ "id": "m", "enabled": true, "name": "M", "description": "M" }]
    }"#;
    assert!(load::Config::parse(nested).unwrap_err().contains("nested apply_preset"));

    // Reject min > max health on RuleCondition and empty/duplicate on_lethal sources
    let bad_cond = minimal_main(&format!(
        "[{}]",
        minimal_mode(
            "bc",
            r#""base": { "rules": [{ "id": "r", "when": { "trigger": "on_spawn" }, "if": { "self_min_health": 80, "self_max_health": 50 }, "do": [{ "action": "heal", "fixed": 10 }] }] }"#
        )
    ));
    assert!(load::Config::parse(&bad_cond).is_err());

    let bad_lethal = minimal_main(&format!(
        "[{}]",
        minimal_mode(
            "bl",
            r#""base": { "rules": [{ "id": "r", "when": { "trigger": "on_lethal", "sources": ["fall", "fall"] }, "cooldown_seconds": 1, "uses_per_life": 1, "do": [{ "action": "invulnerable", "duration_seconds": 2 }] }] }"#
        )
    ));
    assert!(load::Config::parse(&bad_lethal).unwrap_err().contains("duplicate"));
}

#[test]
fn revive_requires_a_death_not_a_lethal_interception() {
    let source = minimal_main(&format!(
        "[{}]",
        minimal_mode(
            "revive",
            r#""base":{"rules":[{"when":{"trigger":"on_lethal","sources":["fall"]},
        "cooldown_seconds":1,"uses_per_life":1,"do":[{"action":"revive"}]}]}"#
        )
    ));
    assert!(load::Config::parse(&source).unwrap_err().contains("action 'revive' requires on_death"));
}

#[test]
fn on_death_accepts_only_revive_in_steps_and_branches() {
    use serde_json::json;

    let revive = json!({"action":"revive"});
    let heal = json!({"action":"heal","fixed":10});
    for (actions, valid) in [(json!([revive, heal]), false), (json!([heal]), false), (json!([revive]), true)] {
        for plan in [actions.clone(), json!({"pick_branch":[{"id":"death","weight":1,"do":actions}]})] {
            let source = json!({
                "schema_version": 2,
                "modes": [{"id":"death","name":"Death","description":"Death","enabled":true,
                    "base":{"rules":[{"when":{"trigger":"on_death"},"do":plan}]}}]
            });
            let parsed = load::Config::parse(&source.to_string());
            if valid {
                assert!(parsed.is_ok());
            } else {
                assert!(parsed.unwrap_err().contains("on_death only supports 'revive' action (found 'heal')"));
            }
        }
    }
}

#[test]
fn full_magazine_reload_is_only_allowed_in_uniform_bases() {
    use serde_json::json;

    let mode = json!({"id":"uniform","name":"U","description":"U","enabled":true});
    let pack = json!({"loadout":{"allow_full_magazine_reload":false}});
    for (placement, root, mode_overlay) in [
        ("presets", json!({"presets":{"no":pack}}), json!({})),
        ("world_presets", json!({"world_presets":{"world":{"player_pack":pack}}}), json!({})),
        ("defaults teams", json!({"defaults":{"teams":{"t":pack}}}), json!({})),
        ("mode team t", json!({}), json!({"teams":{"t":pack}})),
        ("mode team ct", json!({}), json!({"teams":{"ct":pack}})),
        ("warmup team", json!({"warmup":{"teams":{"ct":pack}}}), json!({})),
        (
            "grant pool",
            json!({}),
            json!({"grants":[{"id":"r","select":{"kind":"all_players"},
            "payload":{"self_pool":[{"inline":pack}]}}]}),
        ),
        (
            "boss pool",
            json!({}),
            json!({"world":{"boss_evolution":{"boss_pool":[{"inline":pack}]}}}),
        ),
    ] {
        let mut candidate = mode.clone();
        candidate.as_object_mut().unwrap().extend(mode_overlay.as_object().unwrap().clone());
        let mut source = root;
        source["schema_version"] = json!(2);
        source["modes"] = json!([candidate]);
        let error = load::Config::parse(&source.to_string()).expect_err(placement);
        let field = match placement {
            "world_presets" => "player_pack",
            "defaults teams" => "teams",
            _ => "allow_full_magazine_reload",
        };
        assert!(error.contains(field), "{placement}: {error}");
    }

    let config = load::Config::parse(
        r#"{
        "schema_version":2,
        "defaults":{"base":{"loadout":{"allow_full_magazine_reload":true}}},
        "modes":[
            {"id":"inherited","name":"I","description":"I","enabled":true},
            {"id":"overridden","name":"O","description":"O","enabled":true,
             "base":{"loadout":{"allow_full_magazine_reload":false}}}
        ],
        "warmup":{"base":{"loadout":{"allow_full_magazine_reload":true}}}
    }"#,
    )
    .unwrap();
    assert!(config.modes[0].allow_full_magazine_reload());
    assert!(!config.modes[1].allow_full_magazine_reload());
    assert!(config.warmup.unwrap().mode.allow_full_magazine_reload());
}

#[test]
fn static_reachability_vs_runtime_lease_and_world_gates() {
    // 1. temporary_chicken acts on enemy -> compatible with actor third_person
    let lease_ok_json = r#"{
        "schema_version": 2,
        "modes": [{
            "id": "lease_ok",
            "enabled": true,
            "name": "Lease OK",
            "description": "Enemy temporary_chicken compatible with actor third_person",
            "base": {
                "visual": { "third_person": true },
                "rules": [{
                    "id": "cluck_enemy",
                    "when": { "trigger": "on_hit", "source": "enemy_damage" },
                    "do": [{ "action": "temporary_chicken", "duration_seconds": 2.0 }]
                }]
            }
        }]
    }"#;
    load::Config::parse(lease_ok_json).unwrap();

    // 2. CT-only ghost + T-only chicken_pose -> valid
    let ok_json = r#"{
        "schema_version": 2,
        "modes": [{
            "id": "team_scoped_ok",
            "enabled": true,
            "name": "Scoped OK",
            "description": "Team scoped forms",
            "teams": {
                "t": { "mechanisms": { "chicken_pose": true } },
                "ct": { "visual": { "ghost": { "team_filter": "counter_terrorists" } } }
            }
        }]
    }"#;
    load::Config::parse(ok_json).unwrap();

    // Translucent rgba + active ghost rejected; CT ghost + CT chicken_pose rejected
    let rgba_ghost = minimal_main(&format!(
        "[{}]",
        minimal_mode("rg", r#""base": { "visual": { "rgba": [255, 255, 255, 128], "ghost": true } }"#)
    ));
    assert!(load::Config::parse(&rgba_ghost).is_err());

    let ct_ghost_chicken = minimal_main(&format!(
        "[{}]",
        minimal_mode(
            "gc",
            r#""teams": { "ct": { "visual": { "ghost": { "team_filter": "counter_terrorists" } }, "mechanisms": { "chicken_pose": true } } }"#
        )
    ));
    assert!(load::Config::parse(&ct_ghost_chicken).is_err());

    let chicken_headshots_only = minimal_main(&format!(
        "[{}]",
        minimal_mode(
            "cho",
            r#""base": { "modifiers": { "headshots": "only" }, "mechanisms": { "chicken_pose": true } }"#
        )
    ));
    assert!(load::Config::parse(&chicken_headshots_only).unwrap_err().contains("headshots=only"));

    let chicken_big_head = minimal_main(&format!(
        "[{}]",
        minimal_mode("cbh", r#""base": { "mechanisms": { "chicken_pose": true, "big_head": {} } }"#)
    ));
    load::Config::parse(&chicken_big_head).unwrap();

    // boss_pool entry conflict checked against mode base
    let boss_conflict = r#"{
        "schema_version": 2,
        "presets": { "ghost_boss": { "visual": { "ghost": true } } },
        "modes": [{
            "id": "bc",
            "enabled": true,
            "name": "BC",
            "description": "Boss conflict",
            "world": { "boss_battle": { "count": 1, "post_boss_outcome": "ct_win", "boss_pool": ["ghost_boss"] } },
            "base": { "visual": { "rgba": [255, 255, 255, 120] } }
        }]
    }"#;
    assert!(load::Config::parse(boss_conflict).unwrap_err().contains("ghost"));

    // ordinary_chickens without top-level chicken rejected
    let bad_ord = minimal_main(&format!("[{}]", minimal_mode("ord", r#""world": { "ordinary_chickens": true }"#)));
    assert!(load::Config::parse(&bad_ord).unwrap_err().contains("chicken"));

    // taser_charge without reachable taser rejected; with CT taser accepted
    let bad_taser = minimal_main(&format!("[{}]", minimal_mode("nt", r#""world": { "taser_charge": 2.0 }"#)));
    assert!(load::Config::parse(&bad_taser).unwrap_err().contains("taser"));
    let ok_taser = minimal_main(&format!(
        "[{}]",
        minimal_mode(
            "ot",
            r#""world": { "taser_charge": 2.0 }, "teams": { "ct": { "loadout": { "weapons": ["taser"] } } }"#
        )
    ));
    assert!(load::Config::parse(&ok_taser).is_ok());

    // grant_loadout(upgrade_one) without inline weapons requires >= 1 spawn weapon candidate
    let bad_upg = minimal_main(&format!(
        "[{}]",
        minimal_mode(
            "bu",
            r#""base": { "rules": [{ "id": "u", "when": { "trigger": "on_kill" }, "do": [{ "action": "grant_loadout", "mode": "upgrade_one" }] }] }"#
        )
    ));
    assert!(load::Config::parse(&bad_upg).unwrap_err().contains("upgrade_one"));
}

#[test]
fn multi_file_natural_order_wrapped_fragments_and_warmup_isolation() {
    let main = r#"{
        "schema_version": 2,
        "defaults": {
            "world": { "time_scale": 1.25 },
            "base": { "modifiers": { "armor": 50 } }
        },
        "warmup": {
            "enabled": true,
            "base": { "loadout": { "weapons": ["ak47"] } }
        }
    }"#;
    let p_files = vec![
        (
            PathBuf::from("presets/10-late.jsonc"),
            r#"{ "p_ten": { "modifiers": { "health": 150 } } }"#.into(),
        ),
        (
            PathBuf::from("presets/2-early.jsonc"),
            r#"{ "presets": { "p_two": { "modifiers": { "speed": 1.3 } } } }"#.into(),
        ),
    ];
    let wp_files = vec![(
        PathBuf::from("world_presets/01-wp.jsonc"),
        r#"{ "world_presets": { "fast": { "time_scale": 1.2 } } }"#.into(),
    )];
    let m_files = vec![(
        PathBuf::from("modes/01-m.jsonc"),
        r#"{ "modes": [{ "id": "m1", "enabled": true, "name": "M1", "description": "D1" }] }"#.into(),
    )];

    let cfg = load::Config::parse_set("funrounds.jsonc", main, p_files, wp_files, m_files).unwrap();
    assert!(cfg.presets.contains_key("p_two"));
    assert!(cfg.presets.contains_key("p_ten"));
    assert!(cfg.world_presets.contains_key("fast"));
    assert_eq!(cfg.modes.len(), 1);

    // Warmup must NOT inherit defaults.world.time_scale or defaults.base.armor!
    let wu = cfg.warmup.as_ref().unwrap();
    assert_eq!(wu.mode.world.time_scale, None);
    let mut stack = OverlayStack::default();
    stack.push(OverlayPriority::DefaultsBase, &wu.mode.defaults_base);
    stack.push(OverlayPriority::ModeBase, &wu.mode.base);
    let mut rng = StdRng::seed_from_u64(0);
    let wu_state = stack.resolve(&mut rng);
    assert_eq!(wu_state.modifiers.armor, 100); // from builtin warmup baseline, NOT defaults.base (50)

    // Reserved preset id rejected
    let reserved =
        r#"{ "schema_version": 2, "presets": { "presets": {} }, "modes": [{ "id": "m", "enabled": true, "name": "M", "description": "M" }] }"#;
    assert!(load::Config::parse(reserved).unwrap_err().contains("reserved"));

    // Duplicate mode location pointer works on bare & wrapped fragments
    let dup_res = load::Config::parse_set(
        "funrounds.jsonc",
        &minimal_main(&format!("[{}]", minimal_mode("dup", ""))),
        vec![],
        vec![],
        vec![(PathBuf::from("modes/02-dup.jsonc"), format!("[{}]", minimal_mode("dup", "")))],
    );
    let err = dup_res.unwrap_err();
    assert!(err.contains("duplicate mode id 'dup'") && err.contains("02-dup.jsonc"));

    // Warmup forbidden gates
    for bad_wu in [
        r#"{ "world": { "death_explosion": { "t": 1 } } }"#,
        r#"{ "world": { "round_respawn": "all" } }"#,
        r#"{ "base": { "loadout": { "knives": 2 } } }"#,
        r#"{ "base": { "mechanisms": { "potato_mine": { "arm_seconds": 1.0 } } } }"#,
        r#"{ "base": { "rules": [{ "id": "rw", "when": { "trigger": "on_fire" }, "do": [{ "action": "temporal_rewind", "seconds_ago": 2.0 }] }] } }"#,
    ] {
        let wu_cfg =
            format!(r#"{{ "schema_version": 2, "warmup": {bad_wu}, "modes": [{{ "id": "m", "enabled": true, "name": "M", "description": "M" }}] }}"#);
        assert!(load::Config::parse(&wu_cfg).is_err(), "expected warmup error for {bad_wu}");
    }

    // Natural sort check: 2-first.jsonc wins "first declared" over 10-second.jsonc on duplicate mode ID
    let nat_dup = load::Config::parse_set(
        "funrounds.jsonc",
        &minimal_main("[]"),
        vec![],
        vec![],
        vec![
            (PathBuf::from("modes/10-second.jsonc"), format!("[{}]", minimal_mode("m_nat", ""))),
            (PathBuf::from("modes/2-first.jsonc"), format!("[{}]", minimal_mode("m_nat", ""))),
        ],
    )
    .unwrap_err();
    assert!(nat_dup.contains("first declared at") && nat_dup.contains("2-first.jsonc"));
}

#[test]
fn text_bundle_strict_vs_fallback_and_schemas_generation() {
    let i18n_en = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../configs/i18n/en.jsonc");
    let bundle = TextBundle::load("en", [("en".into(), TextCatalog::load(&i18n_en, "en").expect("repo en.jsonc"))]).expect("valid text bundle");

    let cfg = load::Config::parse(&minimal_main(&format!(
        "[{}]",
        r#"{ "id": "lit_mode", "enabled": true, "name": "Lit Mode", "description": "Lit Desc", "grants": [{ "id": "g1", "layer": "skill_pick", "select": { "kind": "all_players" }, "delivery": { "kind": "auto" }, "payload": { "self_pool": [{ "inline": {}, "name": "Spark", "description": "Spark desc" }] } }] }"#
    )))
    .unwrap();
    let mut lit_cfg = cfg;
    lit_cfg.default_language = "en".into();
    bundle.validate_v2_complete_catalogs(&lit_cfg).unwrap();
    bundle.validate_v2_config(&lit_cfg).unwrap();

    let mut missing_key_cfg = load::Config::parse(&minimal_main(
        r#"[{ "id": "key_mode", "enabled": true, "name_key": "modes.missing.name", "description_key": "modes.missing.desc" }]"#,
    ))
    .unwrap();
    missing_key_cfg.default_language = "en".into();
    assert!(bundle.validate_v2_complete_catalogs(&missing_key_cfg).is_err());
    // When key exists only in fallback vs missing everywhere: validate_v2_config checks default/embedded presence
    assert!(bundle.validate_v2_config(&missing_key_cfg).is_err());

    let mut embedded_key_cfg = load::Config::parse(&minimal_main(
        r#"[{ "id": "warmup", "enabled": true, "name_key": "warmup.name", "description_key": "warmup.description" }]"#,
    ))
    .unwrap();
    embedded_key_cfg.default_language = "en".into();
    let (empty_bundle, _) = TextBundle::load_startup("en", std::iter::empty::<(String, Result<TextCatalog, String>)>()).unwrap();
    // Strict fails when external catalog lacks key; fallback (`validate_v2_config`) passes via embedded en
    assert!(empty_bundle.validate_v2_complete_catalogs(&embedded_key_cfg).is_err());
    assert!(empty_bundle.validate_v2_config(&embedded_key_cfg).is_ok());

    #[cfg(feature = "schema")]
    {
        let schemas = config_schemas();
        assert_eq!(schemas.len(), 5);
        for (name, body) in schemas {
            let v: serde_json::Value = serde_json::from_str(&body).unwrap_or_else(|e| panic!("invalid JSON in {name}: {e}"));
            assert!(v.is_object(), "{name} schema must be JSON object");
        }
    }
}

#[test]
fn codex_p1_1_boolean_overrides_and_self_push_defaults() {
    let json = r#"{
        "schema_version": 2,
        "defaults": {
            "world": {
                "no_spread": true,
                "teamid_overhead": true,
                "teammates_as_enemies": true,
                "chicken_eating": true
            },
            "base": {
                "modifiers": { "armor": 100, "helmet": true },
                "mechanisms": { "self_push": true }
            }
        },
        "modes": [
            {
                "id": "m_override",
                "enabled": true,
                "name": "Override Booleans",
                "description": "false sets false; null clears",
                "world": {
                    "teamid_overhead": false,
                    "no_spread": null,
                    "chicken_eating": false
                },
                "base": {
                    "modifiers": { "helmet": false },
                    "mechanisms": { "self_push": "forced" }
                }
            },
            {
                "id": "m_null_helmet",
                "enabled": true,
                "name": "Null Helmet",
                "description": "null restores armor-based helmet",
                "base": {
                    "modifiers": { "helmet": null }
                }
            }
        ]
    }"#;
    let cfg = load::Config::parse(json).expect("boolean overrides should parse");
    let m0 = &cfg.modes[0];
    assert_eq!(m0.world.no_spread, None); // cleared by null
    assert_eq!(m0.world.teamid_overhead, Some(false)); // explicitly false
    assert_eq!(m0.world.teammates_as_enemies, Some(true)); // inherited true
    assert_eq!(m0.world.chicken_eating, Some(false));

    let mut s0 = OverlayStack::default();
    s0.push(OverlayPriority::DefaultsBase, &m0.defaults_base);
    s0.push(OverlayPriority::ModeBase, &m0.base);
    let mut rng = StdRng::seed_from_u64(0);
    let st0 = s0.resolve(&mut rng);
    // armor=100, helmet=false => helmet disabled despite armor > 0!
    assert!(!st0.modifiers.helmet);
    let sp0 = st0.mechanisms.self_push.unwrap();
    assert!(sp0.enabled && sp0.forced);
    assert!((sp0.impulse_scale - 1.0).abs() < 1e-6);
    assert!((sp0.velocity_retention - 0.3).abs() < 1e-6);
    assert!(sp0.suppress_when_crouched_or_walking);

    // Check defaults.base self_push=true separately
    let mut sd = OverlayStack::default();
    sd.push(OverlayPriority::DefaultsBase, &m0.defaults_base);
    let std_s = sd.resolve(&mut rng);
    let spd = std_s.mechanisms.self_push.unwrap();
    assert!(spd.enabled && !spd.forced && (spd.impulse_scale - 1.0).abs() < 1e-6);

    // m_null_helmet: helmet=null resets to FromArmor => armor=100 => helmet=true!
    let m1 = &cfg.modes[1];
    let mut s1 = OverlayStack::default();
    s1.push(OverlayPriority::DefaultsBase, &m1.defaults_base);
    s1.push(OverlayPriority::ModeBase, &m1.base);
    let st1 = s1.resolve(&mut rng);
    assert!(st1.modifiers.helmet);
}

#[test]
fn codex_p1_2_world_leaf_merges_and_bunnyhop_three_states() {
    let json_full = r#"{
        "schema_version": 2,
        "defaults": {
            "world": {
                "bunnyhop_convar": true,
                "team_names": { "t": "BaseT", "ct": "BaseCT" },
                "bomb": {
                    "kind": "native",
                    "plant_time": 1.5,
                    "bounce": { "interval_seconds": 0.5 },
                    "mobile_blast": { "damage": 900.0 }
                },
                "boss_battle": {
                    "count": 1,
                    "post_boss_outcome": "ct_win",
                    "boss_health_multiplier": 15.0,
                    "ct_respawn": { "delay_seconds": 4.0 }
                }
            }
        },
        "modes": [
            {
                "id": "partial_merge",
                "enabled": true,
                "name": "Partial",
                "description": "Leaf-merges nested world fields and unmanages bhop on null",
                "world": {
                    "boss_battle": false,
                    "bunnyhop_convar": null,
                    "team_names": { "t": "OverrideT" },
                    "bomb": { "explode_time": 30.0, "mobile_blast": { "radius": 2000.0 } }
                }
            },
            {
                "id": "boss_partial",
                "enabled": true,
                "name": "Boss Partial",
                "description": "Boss count keeps ct_respawn; bhop false disables core",
                "world": {
                    "bunnyhop_convar": false,
                    "bomb": false,
                    "boss_battle": { "count": 2 }
                }
            },
            {
                "id": "kind_reset",
                "enabled": true,
                "name": "Kind Reset",
                "description": "Bomb kind switch resets inherited timings and bounce",
                "world": {
                    "boss_battle": false,
                    "bomb": { "kind": "chicken" }
                }
            }
        ]
    }"#;
    let cfg = load::Config::parse(json_full).expect("leaf merge config should parse");

    let pm = &cfg.modes[0];
    assert_eq!(pm.world.bunnyhop_convar, None); // null => unmanaged!
    assert_eq!(
        pm.world.team_names,
        Some(TeamNamesSettings {
            t: Some("OverrideT".into()),
            ct: Some("BaseCT".into())
        })
    );
    let pbomb = pm.world.bomb.as_ref().unwrap();
    assert_eq!(pbomb.kind, crate::BombKind::Native);
    assert_eq!(pbomb.plant_time, DrawValue::Fixed(1.5)); // inherited!
    assert_eq!(pbomb.explode_time, 30.0); // overridden!
    assert!(matches!(pbomb.bounce, BoolOrStruct::Value(ref b) if (b.interval_seconds - 0.5).abs() < 1e-6));
    assert_eq!(pbomb.mobile_blast.damage, 900.0);
    assert_eq!(pbomb.mobile_blast.radius, 2000.0);

    let kb = &cfg.modes[1];
    assert_eq!(kb.world.bunnyhop_convar, Some(BunnyhopConvarPolicy::DisableCore));
    let bb = kb.world.boss_battle.as_ref().unwrap();
    assert_eq!(bb.count, 2);
    assert_eq!(bb.boss_health_multiplier, 15.0);
    assert_eq!(bb.ct_respawn, Some(crate::RespawnTiming::Delay(4.0)));

    let kr = &cfg.modes[2];
    let kbomb = kr.world.bomb.as_ref().unwrap();
    assert_eq!(kbomb.kind, crate::BombKind::Chicken);
    assert_eq!(kbomb.plant_time, DrawValue::Fixed(3.0)); // reset to spec default!
    assert_eq!(kbomb.bounce, BoolOrStruct::Unset);
}

#[test]
fn codex_p1_3_p1_6_p2_1_co_reachability_weights_football_and_pools() {
    // Co-reachable active grants (ghost + chicken_pose) must be rejected
    let two_grants_conflict = r#"{
        "schema_version": 2,
        "presets": {
            "p_ghost": { "visual": { "ghost": true } },
            "p_chick": { "mechanisms": { "chicken_pose": true } }
        },
        "modes": [{
            "id": "cg",
            "enabled": true,
            "name": "CG",
            "description": "Two grants conflict",
            "grants": [
                { "id": "g1", "layer": "skill_pick", "select": { "kind": "all_players" }, "delivery": { "kind": "auto" }, "payload": { "self_pool": ["p_ghost"] } },
                { "id": "g2", "layer": "role", "select": { "kind": "all_players" }, "delivery": { "kind": "auto" }, "payload": { "self_pool": ["p_chick"] } }
            ]
        }]
    }"#;
    assert!(load::Config::parse(two_grants_conflict).unwrap_err().contains("chicken_pose"));

    // Multi-draw mutators (count >= 2) conflict rejected unless sharing same mutator_key
    let two_mutators_conflict = r#"{
        "schema_version": 2,
        "presets": {
            "p_ghost": { "visual": { "ghost": true } },
            "p_chick": { "mechanisms": { "chicken_pose": true } }
        },
        "modes": [{
            "id": "cm",
            "enabled": true,
            "name": "CM",
            "description": "Two mutators conflict",
            "world": { "mutators": { "count": 2, "entries": ["p_ghost", "p_chick"] } }
        }]
    }"#;
    assert!(load::Config::parse(two_mutators_conflict).unwrap_err().contains("chicken_pose"));

    // Self apply_preset introducing conflict rejected
    let apply_conflict = r#"{
        "schema_version": 2,
        "presets": {
            "p_ghost": { "visual": { "ghost": true } }
        },
        "modes": [{
            "id": "ap",
            "enabled": true,
            "name": "AP",
            "description": "apply_preset conflict",
            "base": {
                "mechanisms": { "chicken_pose": true },
                "rules": [{ "id": "r", "when": { "trigger": "on_fire" }, "do": [{ "action": "apply_preset", "target": "self", "preset": "p_ghost", "duration_seconds": 2.0 }] }]
            }
        }]
    }"#;
    assert!(load::Config::parse(apply_conflict).unwrap_err().contains("apply_preset(p_ghost)"));

    // Zero-weight ghost entry in mutators + valid chicken_pose entry succeeds
    // AND overridden slot revive does NOT falsely fail boss_battle
    let zero_weight_and_slot_override = r#"{
        "schema_version": 2,
        "presets": {
            "p_ghost_zero": { "weight": 0, "visual": { "ghost": true } },
            "p_chick": { "mechanisms": { "chicken_pose": true } }
        },
        "defaults": {
            "base": {
                "rules": [{ "id": "old_rev", "slot": "def_slot", "when": { "trigger": "on_death" }, "do": [{ "action": "revive" }] }]
            }
        },
        "modes": [{
            "id": "zw",
            "enabled": true,
            "name": "ZW",
            "description": "Zero weight ignored + slot override removes revive",
            "world": {
                "boss_battle": { "count": 1, "post_boss_outcome": "ct_win" },
                "mutators": { "count": 2, "entries": ["p_ghost_zero", "p_chick"] }
            },
            "base": {
                "rules": [{ "id": "new_heal", "slot": "def_slot", "when": { "trigger": "on_spawn" }, "do": [{ "action": "heal", "fixed": 10 }] }]
            }
        }]
    }"#;
    load::Config::parse(zero_weight_and_slot_override).expect("zero weight & overridden revive should pass");

    // Football + TDM rejected (P1.6)
    let fb_tdm = r#"{
        "schema_version": 2,
        "modes": [{
            "id": "ftdm",
            "enabled": true,
            "name": "FTDM",
            "description": "Football + TDM",
            "world": {
                "win_condition": "team_deathmatch",
                "football": {
                    "maps": {
                        "de_dust2": {
                            "kickoff": [0.0, 0.0, 0.0],
                            "ct_goal": { "min": [200.0, -50.0, 0.0], "max": [300.0, 50.0, 100.0] },
                            "t_goal": { "min": [-300.0, -50.0, 0.0], "max": [-200.0, 50.0, 100.0] }
                        }
                    }
                }
            }
        }]
    }"#;
    assert!(load::Config::parse(fb_tdm).unwrap_err().contains("native"));

    // Unmatched tag: in mutators / boss_pool rejected (P2.1)
    let bad_mut_tag = minimal_main(&format!(
        "[{}]",
        minimal_mode("bm", r#""world": { "mutators": { "entries": ["tag:missing"] } }"#)
    ));
    assert!(load::Config::parse(&bad_mut_tag).unwrap_err().contains("positive-weight"));

    let bad_boss_tag = minimal_main(&format!(
        "[{}]",
        minimal_mode("bb", r#""world": { "boss_battle": { "count": 1, "boss_pool": ["tag:missing"] } }"#)
    ));
    assert!(load::Config::parse(&bad_boss_tag).unwrap_err().contains("positive-weight"));

    // Boss inline name_key checked in strict i18n validation (P2.1)
    let boss_i18n = load::Config::parse(&minimal_main(&format!(
        "[{}]",
        minimal_mode(
            "bi",
            r#""world": { "boss_battle": { "count": 1, "boss_pool": [{ "inline": {}, "name_key": "missing.boss.name", "description": "desc" }] } }"#
        )
    )))
    .unwrap();
    let i18n_zh = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../configs/i18n/zh-CN.jsonc");
    let bundle = TextBundle::load("zh-CN", [("zh-CN".into(), TextCatalog::load(&i18n_zh, "zh-CN").unwrap())]).unwrap();
    assert!(bundle.validate_v2_complete_catalogs(&boss_i18n).is_err());
}

#[test]
fn codex_p1_4_p1_5_p1_7_p1_8_p2_2_dag_rules_schemas_and_range_overflow() {
    // P1.4: DAG shortcut visit before deeper path still enforces MAX_INCLUDE_DEPTH (32)
    let mut presets = String::new();
    for i in 0..33 {
        let sep = if i == 0 { "" } else { "," };
        let inc = if i + 1 < 33 { format!(r#"["p{}"]"#, i + 1) } else { "[]".into() };
        presets.push_str(&format!(r#"{sep}"p{i}": {{ "include": {inc} }}"#));
    }
    let dag_bypass = format!(
        r#"{{ "schema_version": 2, "presets": {{ {presets} }}, "modes": [{{ "id": "db", "enabled": true, "name": "DB", "description": "DB", "base": {{ "include": ["p31", "p0"] }} }}] }}"#
    );
    assert!(load::Config::parse(&dag_bypass).unwrap_err().contains("maximum depth"));

    // P1.4: included preset with rules: null clears lower overlay rules when combined
    let clear_rules = r#"{
        "schema_version": 2,
        "presets": {
            "clear_it": { "rules": null },
            "wrapper": { "include": ["clear_it"] }
        },
        "defaults": {
            "base": {
                "rules": [{ "id": "def_r", "when": { "trigger": "on_spawn" }, "do": [{ "action": "heal", "fixed": 5 }] }]
            }
        },
        "modes": [{
            "id": "cr",
            "enabled": true,
            "name": "CR",
            "description": "Inherited clear preserved",
            "base": { "include": ["wrapper"] }
        }]
    }"#;
    let cr_cfg = load::Config::parse(clear_rules).unwrap();
    let mut cr_stack = OverlayStack::default();
    cr_stack.push(OverlayPriority::DefaultsBase, &cr_cfg.modes[0].defaults_base);
    cr_stack.push(OverlayPriority::ModeBase, &cr_cfg.modes[0].base);
    let mut rng = StdRng::seed_from_u64(0);
    assert!(cr_stack.resolve(&mut rng).rules.is_empty());

    // P1.5: trigger receipts + steal_ammo(self) + upgrade_one explicit empty array
    let ok_rules = r#"{
        "schema_version": 2,
        "modes": [{
            "id": "r_ok",
            "enabled": true,
            "name": "ROK",
            "description": "Steal ammo self + death revive + interval other",
            "base": {
                "rules": [
                    { "id": "sa", "when": { "trigger": "on_hit", "source": "enemy_damage", "require_health_loss": false }, "do": [{ "action": "steal_ammo", "target": "self", "clip_bullets": 1 }] },
                    { "id": "rv", "when": { "trigger": "on_death" }, "do": [{ "action": "revive" }] },
                    { "id": "iv", "when": { "trigger": "on_interval", "interval_seconds": 3.0, "team_relation": "ally" }, "do": [{ "action": "world_chicken", "target": "other", "placement": { "radius_units": [32.0, 64.0], "floor_probe_units": 64.0, "candidate_count": 2 }, "ttl_seconds": 5.0, "max_owned": 1, "max_total_world": 4 }] }
                ]
            }
        }]
    }"#;
    load::Config::parse(ok_rules).expect("valid steal_ammo self, death revive, interval other");

    for bad_rule in [
        r#"{ "id": "r", "when": { "trigger": "on_fire" }, "do": [{ "action": "revive" }] }"#,
        r#"{ "id": "r", "when": { "trigger": "on_inspect", "with": "knife" }, "do": [{ "action": "spatial_transfer", "target": "other", "route": "near_player", "near_player": { "radius_units": [16.0, 32.0], "floor_probe_units": 32.0, "candidate_count": 2 } }] }"#,
        r#"{ "id": "r", "when": { "trigger": "on_interval", "interval_seconds": 2.0, "team_relation": "enemy" }, "do": [{ "action": "knockback", "impulse": 100.0 }] }"#,
        r#"{ "id": "r", "when": { "trigger": "on_kill" }, "do": [{ "action": "grant_loadout", "mode": "upgrade_one", "weapons": [] }] }"#,
    ] {
        let cfg_str = minimal_main(&format!("[{}]", minimal_mode("br", &format!(r#""base": {{ "rules": [{bad_rule}] }}"#))));
        assert!(load::Config::parse(&cfg_str).is_err(), "expected rule rejection for {bad_rule}");
    }

    // P1.7: mixed weighted entry rejected; P1.8: finite range overflow rejected without panic; P2.2: melee_taser_multiplier <= 0 rejected
    let mixed_weight = r#"{
        "schema_version": 2,
        "modes": [{ "id": "mw", "enabled": true, "name": "MW", "description": "MW", "world": { "world_scale": { "dropped_weapon": [{ "value": 1.0, "min": 1.0, "max": 2.0, "weight": 1 }] } } }]
    }"#;
    assert!(load::Config::parse(mixed_weight).is_err());

    let overflow_range = r#"{
        "schema_version": 2,
        "modes": [{ "id": "ov", "enabled": true, "name": "OV", "description": "OV", "base": { "modifiers": { "recoil_impulse_scale": { "set": { "min": -3.5e38, "max": 3.5e38 } } } } }]
    }"#;
    assert!(load::Config::parse(overflow_range).is_err());

    let extreme_range = r#"{
        "schema_version": 2,
        "modes": [{ "id": "ex", "enabled": true, "name": "EX", "description": "EX", "base": { "modifiers": { "recoil_impulse_scale": { "set": { "min": -1e308, "max": 1e308 } } } } }]
    }"#;
    assert!(load::Config::parse(extreme_range).is_err());

    let zero_hs = r#"{
        "schema_version": 2,
        "modes": [{ "id": "zh", "enabled": true, "name": "ZH", "description": "ZH", "base": { "modifiers": { "headshots": { "mode": "only", "melee_taser_multiplier": 0.0 } } } }]
    }"#;
    assert!(load::Config::parse(zero_hs).is_err());

    let bad_nv = r#"{ "schema_version": 2, "night_vision": true, "modes": [{ "id": "m", "enabled": true, "name": "M", "description": "M" }] }"#;
    assert!(load::Config::parse(bad_nv).is_err());

    #[cfg(feature = "schema")]
    {
        let schemas: std::collections::BTreeMap<_, _> = config_schemas().into_iter().collect();
        let main_s: serde_json::Value = serde_json::from_str(&schemas["funrounds.schema.json"]).unwrap();
        assert_eq!(main_s["properties"]["schema_version"]["const"], 2);
        let presets_s = &schemas["presets.schema.json"];
        assert!(presets_s.contains("\"additionalProperties\": false"));
        assert!(presets_s.contains("\"propertyNames\""));
    }
}

#[test]
fn codex_round2_p1_p2_fixes() {
    // 1) P1.1: Grant dedup keeps per-slot rule association (swapping Inspect & Spawn between slots a and b)
    let slot_swap = r#"{
        "schema_version": 2,
        "presets": {
            "alt_a_inspect": {
                "rules": [
                    { "slot": "a", "when": { "trigger": "on_inspect", "with": "knife" }, "do": [{ "action": "heal", "fixed": 1 }] },
                    { "slot": "b", "when": { "trigger": "on_spawn" }, "do": [{ "action": "heal", "fixed": 2 }] }
                ]
            },
            "alt_b_inspect": {
                "rules": [
                    { "slot": "a", "when": { "trigger": "on_spawn" }, "do": [{ "action": "heal", "fixed": 2 }] },
                    { "slot": "b", "when": { "trigger": "on_inspect", "with": "knife" }, "do": [{ "action": "heal", "fixed": 1 }] }
                ]
            },
            "pm_override_a": {
                "mechanisms": { "potato_mine": { "arm_seconds": 1.0, "radius": 100.0, "damage": 100.0 } },
                "rules": [
                    { "slot": "a", "when": { "trigger": "on_spawn" }, "do": [{ "action": "heal", "fixed": 3 }] }
                ]
            }
        },
        "modes": [{
            "id": "slot_swap",
            "enabled": true,
            "name": "SlotSwap",
            "description": "Slot swap conflict detection",
            "grants": [
                {
                    "id": "low",
                    "layer": "solo_mutator",
                    "select": { "kind": "all_players" },
                    "payload": { "self_pool": ["alt_a_inspect", "alt_b_inspect"] }
                },
                {
                    "id": "high",
                    "layer": "role",
                    "select": { "kind": "all_players" },
                    "payload": { "self_pool": ["pm_override_a"] }
                }
            ]
        }]
    }"#;
    assert!(
        load::Config::parse(slot_swap).unwrap_err().contains("potato_mine"),
        "alt_b_inspect keeps slot b OnInspect when slot a is overridden by pm_override_a"
    );

    // 2) P1.2: PerDrawnEntry { count: 2 } validates intra-channel pairs on the same player
    let per_drawn_conflict = r#"{
        "schema_version": 2,
        "presets": {
            "g": { "visual": { "ghost": true } },
            "c": { "mechanisms": { "chicken_pose": true } }
        },
        "modes": [{
            "id": "pdc",
            "enabled": true,
            "name": "PDC",
            "description": "PerDrawnEntry pair conflict",
            "grants": [{
                "id": "solo",
                "layer": "solo_mutator",
                "select": { "kind": "per_drawn_entry", "count": 2 },
                "payload": { "self_pool": ["g", "c"] }
            }]
        }]
    }"#;
    assert!(
        load::Config::parse(per_drawn_conflict).unwrap_err().contains("chicken_pose"),
        "PerDrawnEntry count=2 can land g and c on the same player"
    );

    // 3) P1.3: Zero-chance rule does not trigger static conflict, yet preserves slot override
    let zero_chance_ok = r#"{
        "schema_version": 2,
        "modes": [{
            "id": "zc_ok",
            "enabled": true,
            "name": "ZCOK",
            "description": "Zero chance on_inspect ignored for conflict",
            "base": {
                "mechanisms": { "potato_mine": { "arm_seconds": 1.0, "radius": 100.0, "damage": 100.0 } },
                "rules": [
                    { "slot": "x", "when": { "trigger": "on_inspect", "with": "knife" }, "chance": 0.0, "do": [{ "action": "heal", "fixed": 1 }] }
                ]
            }
        }]
    }"#;
    load::Config::parse(zero_chance_ok).expect("chance=0 on_inspect should not trigger potato_mine conflict");

    let zero_chance_override_ok = r#"{
        "schema_version": 2,
        "defaults": {
            "base": {
                "rules": [
                    { "slot": "x", "when": { "trigger": "on_inspect", "with": "knife" }, "do": [{ "action": "heal", "fixed": 1 }] }
                ]
            }
        },
        "modes": [{
            "id": "zco_ok",
            "enabled": true,
            "name": "ZCOOK",
            "description": "Zero chance higher slot disables lower on_inspect",
            "base": {
                "mechanisms": { "potato_mine": { "arm_seconds": 1.0, "radius": 100.0, "damage": 100.0 } },
                "rules": [
                    { "slot": "x", "when": { "trigger": "on_spawn" }, "chance": 0.0, "do": [{ "action": "heal", "fixed": 1 }] }
                ]
            }
        }]
    }"#;
    load::Config::parse(zero_chance_override_ok).expect("higher slot rule with chance=0 replaces active lower on_inspect");

    // 4) P1.4: Shared-branch DAG preserves ancestor reached through non-excluding branch
    let dag_excl = r#"{
        "schema_version": 2,
        "presets": {
            "x": { "loadout": { "weapons": ["awp"] } },
            "s": { "include": ["x"] },
            "a": { "include": ["s"], "exclude_presets": ["x"] },
            "b": { "include": ["s"] }
        },
        "modes": [{
            "id": "dag_excl",
            "enabled": true,
            "name": "DagExcl",
            "description": "Non-excluding branch preserves shared child",
            "base": { "include": ["a", "b"] }
        }]
    }"#;
    let dag_cfg = load::Config::parse(dag_excl).unwrap();
    let mut dag_stack = OverlayStack::default();
    dag_stack.push(OverlayPriority::ModeBase, &dag_cfg.modes[0].base);
    let mut rng = StdRng::seed_from_u64(0);
    let dag_state = dag_stack.resolve(&mut rng);
    assert!(
        dag_state.loadout.weapons.contains_candidate("awp"),
        "X must still be included via B -> S even when A excludes X"
    );

    // 5) P1.5: Bomb bounce and carrier_chicken nested leaf merges + kind-switch reset
    let bomb_merge = r#"{
        "schema_version": 2,
        "defaults": {
            "world": {
                "bomb": {
                    "kind": "native",
                    "bounce": { "interval_seconds": 1.0, "horizontal_speed": 500.0, "vertical_speed": [250.0, 350.0] },
                    "carrier_chicken": { "on_carrier_death": "drop_instant_defuse", "blast_damage": 150.0, "blast_radius": 320.0 }
                }
            }
        },
        "modes": [
            {
                "id": "same_kind",
                "enabled": true,
                "name": "SameKind",
                "description": "Leaf merge",
                "world": {
                    "bomb": {
                        "bounce": { "interval_seconds": 0.5 },
                        "carrier_chicken": { "blast_radius": 400.0 }
                    }
                }
            },
            {
                "id": "switch_kind",
                "enabled": true,
                "name": "SwitchKind",
                "description": "Kind switch resets defaults",
                "world": {
                    "bomb": {
                        "kind": "carry",
                        "bounce": { "interval_seconds": 0.5 },
                        "carrier_chicken": null
                    }
                }
            }
        ]
    }"#;
    let bm_cfg = load::Config::parse(bomb_merge).unwrap();
    let same_bomb = bm_cfg.modes[0].world.bomb.as_ref().unwrap();
    assert_eq!(
        same_bomb.bounce,
        BoolOrStruct::Value(BombBounceSettings {
            interval_seconds: 0.5,
            horizontal_speed: 500.0,
            vertical_speed: [250.0, 350.0],
        })
    );
    assert_eq!(
        same_bomb.carrier_chicken,
        Some(CarrierChickenSettingsV2 {
            on_carrier_death: crate::CarrierDeathPolicy::Fixed(crate::mode::CarrierDeathOutcome::DropInstantDefuse),
            blast_damage: 150.0,
            blast_radius: 400.0,
        })
    );
    let sw_bomb = bm_cfg.modes[1].world.bomb.as_ref().unwrap();
    assert_eq!(
        sw_bomb.bounce,
        BoolOrStruct::Value(BombBounceSettings {
            interval_seconds: 0.5,
            horizontal_speed: 360.0,
            vertical_speed: [300.0, 360.0],
        })
    );
    assert!(sw_bomb.carrier_chicken.is_none());

    // 6) P2.1: exclude_presets filters out world_presets in world.mutators
    let excl_wp = r#"{
        "schema_version": 2,
        "world_presets": {
            "wp1": { "tags": ["t"], "friction": 1.0 }
        },
        "modes": [{
            "id": "ewp",
            "enabled": true,
            "name": "EWP",
            "description": "Excluded world_preset leaves empty mutators pool",
            "world": {
                "mutators": {
                    "entries": ["tag:t", { "world_preset": "wp1" }],
                    "exclude_presets": ["wp1"]
                }
            }
        }]
    }"#;
    assert!(load::Config::parse(excl_wp).is_err());

    // 7) P2.2: Unknown field `weigth` in inline PoolEntry is rejected at parse time and schemas enforce reserved keys + closed inline entry
    let typo_inline = r#"{
        "schema_version": 2,
        "modes": [{
            "id": "ti",
            "enabled": true,
            "name": "TI",
            "description": "Typo inline weight",
            "grants": [{
                "id": "g",
                "select": { "kind": "all_players" },
                "payload": {
                    "self_pool": [{ "inline": { "loadout": { "knives": 1 } }, "weigth": 0 }]
                }
            }]
        }]
    }"#;
    assert!(load::Config::parse(typo_inline).is_err());

    #[cfg(feature = "schema")]
    {
        let schemas: std::collections::BTreeMap<_, _> = config_schemas().into_iter().collect();
        let main_s: serde_json::Value = serde_json::from_str(&schemas["funrounds.schema.json"]).unwrap();
        assert!(main_s["properties"]["presets"]["propertyNames"].is_object());
        assert!(main_s["properties"]["world_presets"]["propertyNames"].is_object());
        assert_eq!(main_s["$defs"]["InlinePoolEntryInput"]["additionalProperties"], false);
        let presets_wrapped_s: serde_json::Value = serde_json::from_str(&schemas["presets.schema.json"]).unwrap();
        assert!(presets_wrapped_s["$defs"]["PresetsWrapped"]["properties"]["presets"]["propertyNames"].is_object());
        let wp_wrapped_s: serde_json::Value = serde_json::from_str(&schemas["world_presets.schema.json"]).unwrap();
        assert!(wp_wrapped_s["$defs"]["WorldPresetsWrapped"]["properties"]["world_presets"]["propertyNames"].is_object());
    }
}

#[test]
fn codex_round3_p1_fixes() {
    // 1) P1.1: self_team scopes static conflict and apply_preset reachability to matching team only
    let team_scoped_ok = r#"{
        "schema_version": 2,
        "presets": {
            "ghost_p": { "visual": { "ghost": true } }
        },
        "defaults": {
            "base": {
                "rules": [
                    {
                        "id": "t_inspect",
                        "when": { "trigger": "on_inspect", "with": "knife" },
                        "if": { "self_team": "terrorists" },
                        "do": [{ "action": "heal", "fixed": 1 }]
                    },
                    {
                        "id": "t_ghost",
                        "when": { "trigger": "on_spawn" },
                        "if": { "self_team": "terrorists" },
                        "do": [{ "action": "apply_preset", "target": "self", "preset": "ghost_p", "duration_seconds": 5.0 }]
                    }
                ]
            }
        },
        "modes": [
            {
                "id": "team_scoped_pm_ok",
                "enabled": true,
                "name": "TeamScopedPmOk",
                "description": "T-only inspect does not conflict with CT potato_mine",
                "teams": {
                    "ct": {
                        "mechanisms": {
                            "potato_mine": { "arm_seconds": 1.0, "radius": 100.0, "damage": 100.0 }
                        }
                    }
                }
            },
            {
                "id": "team_scoped_cp_ok",
                "enabled": true,
                "name": "TeamScopedCpOk",
                "description": "T-only timed ghost does not conflict with CT chicken_pose",
                "teams": {
                    "ct": {
                        "mechanisms": {
                            "chicken_pose": true
                        }
                    }
                }
            }
        ]
    }"#;
    load::Config::parse(team_scoped_ok).expect("T-only rules must not conflict with CT-only potato_mine/chicken_pose");

    let team_scoped_err = r#"{
        "schema_version": 2,
        "modes": [{
            "id": "team_scoped_err",
            "enabled": true,
            "name": "TeamScopedErr",
            "description": "T-only inspect conflicts with T potato_mine",
            "base": {
                "rules": [{
                    "id": "t_inspect",
                    "when": { "trigger": "on_inspect", "with": "knife" },
                    "if": { "self_team": "terrorists" },
                    "do": [{ "action": "heal", "fixed": 1 }]
                }]
            },
            "teams": {
                "t": {
                    "mechanisms": {
                        "potato_mine": { "arm_seconds": 1.0, "radius": 100.0, "damage": 100.0 }
                    }
                }
            }
        }]
    }"#;
    assert!(load::Config::parse(team_scoped_err).unwrap_err().contains("potato_mine"));

    // 2) P1.2: Two independent timed self apply_preset buffs are checked in combination
    let two_timed_buffs = r#"{
        "schema_version": 2,
        "presets": {
            "ghost_p": { "visual": { "ghost": true } },
            "chick_p": { "mechanisms": { "chicken_pose": true } }
        },
        "modes": [{
            "id": "two_buffs",
            "enabled": true,
            "name": "TwoBuffs",
            "description": "Co-active timed self buffs conflict",
            "base": {
                "rules": [
                    { "id": "b1", "when": { "trigger": "on_spawn" }, "do": [{ "action": "apply_preset", "target": "self", "preset": "ghost_p", "duration_seconds": 10.0 }] },
                    { "id": "b2", "when": { "trigger": "on_fire" }, "do": [{ "action": "apply_preset", "target": "self", "preset": "chick_p", "duration_seconds": 5.0 }] }
                ]
            }
        }]
    }"#;
    assert!(load::Config::parse(two_timed_buffs).unwrap_err().contains("chicken_pose"));

    // 3) P1.3: Mutually excluding roots synthesizing a cyclic union graph are rejected
    let single_root_ok = r#"{
        "schema_version": 2,
        "presets": {
            "a": { "include": ["b"], "exclude_presets": ["a"] },
            "b": { "include": ["a"], "exclude_presets": ["b"] }
        },
        "modes": [{
            "id": "single_ok",
            "enabled": true,
            "name": "SingleOk",
            "description": "Single root breaks mutual cycle cleanly",
            "base": { "include": ["a"] }
        }]
    }"#;
    load::Config::parse(single_root_ok).expect("single root a excludes itself cleanly");

    let union_cycle_err = r#"{
        "schema_version": 2,
        "presets": {
            "a": { "include": ["b"], "exclude_presets": ["a"] },
            "b": { "include": ["a"], "exclude_presets": ["b"] }
        },
        "modes": [{
            "id": "union_err",
            "enabled": true,
            "name": "UnionErr",
            "description": "Including both a and b forms synthesized cycle",
            "base": { "include": ["a", "b"] }
        }]
    }"#;
    assert!(load::Config::parse(union_cycle_err).unwrap_err().contains("cycle"));
}

#[test]
fn codex_round4_p1_fixes() {
    // 1) P1.1: Non-overlapping pick_branch timed buffs (cleared rules or uses_per_life == 1) do not false-fail
    let branch_rules_null_ok = r#"{
        "schema_version": 2,
        "presets": {
            "ghost_clear": { "visual": { "ghost": true }, "rules": null },
            "chick_clear": { "mechanisms": { "chicken_pose": true }, "rules": null }
        },
        "modes": [{
            "id": "br_clear_ok",
            "enabled": true,
            "name": "BrClearOk",
            "description": "Buffs clearing rules cannot grant sibling branch",
            "base": {
                "rules": [{
                    "id": "pick",
                    "when": { "trigger": "on_fire" },
                    "do": {
                        "pick_branch": [
                            { "id": "b1", "weight": 1, "do": [{ "action": "apply_preset", "target": "self", "preset": "ghost_clear", "duration_seconds": 5.0 }] },
                            { "id": "b2", "weight": 1, "do": [{ "action": "apply_preset", "target": "self", "preset": "chick_clear", "duration_seconds": 5.0 }] }
                        ]
                    }
                }]
            }
        }]
    }"#;
    load::Config::parse(branch_rules_null_ok).expect("rules: null removes remaining branch reachability");

    let branch_single_use_ok = r#"{
        "schema_version": 2,
        "presets": {
            "ghost_p": { "visual": { "ghost": true } },
            "chick_p": { "mechanisms": { "chicken_pose": true } }
        },
        "modes": [{
            "id": "br_once_ok",
            "enabled": true,
            "name": "BrOnceOk",
            "description": "Single-use rule cannot trigger second branch",
            "base": {
                "rules": [{
                    "id": "pick_once",
                    "when": { "trigger": "on_spawn" },
                    "uses_per_life": 1,
                    "do": {
                        "pick_branch": [
                            { "id": "b1", "weight": 1, "do": [{ "action": "apply_preset", "target": "self", "preset": "ghost_p", "duration_seconds": 5.0 }] },
                            { "id": "b2", "weight": 1, "do": [{ "action": "apply_preset", "target": "self", "preset": "chick_p", "duration_seconds": 5.0 }] }
                        ]
                    }
                }]
            }
        }]
    }"#;
    load::Config::parse(branch_single_use_ok).expect("uses_per_life: 1 rule cannot grant second branch in same life");

    let branch_repeatable_err = r#"{
        "schema_version": 2,
        "presets": {
            "ghost_p": { "visual": { "ghost": true } },
            "chick_p": { "mechanisms": { "chicken_pose": true } }
        },
        "modes": [{
            "id": "br_rep_err",
            "enabled": true,
            "name": "BrRepErr",
            "description": "Repeatable pick_branch can stack both timed buffs",
            "base": {
                "rules": [{
                    "id": "pick_rep",
                    "when": { "trigger": "on_fire" },
                    "do": {
                        "pick_branch": [
                            { "id": "b1", "weight": 1, "do": [{ "action": "apply_preset", "target": "self", "preset": "ghost_p", "duration_seconds": 5.0 }] },
                            { "id": "b2", "weight": 1, "do": [{ "action": "apply_preset", "target": "self", "preset": "chick_p", "duration_seconds": 5.0 }] }
                        ]
                    }
                }]
            }
        }]
    }"#;
    assert!(load::Config::parse(branch_repeatable_err).unwrap_err().contains("chicken_pose"));

    // 2) P1.2: Synthesized active_children union exceeding depth 32 is rejected regardless of root order
    let build_chain_cfg = |len: usize, reverse_roots: bool| -> String {
        let mut presets = Vec::new();
        for i in 0..len {
            let mut fields = Vec::new();
            if i + 1 < len {
                fields.push(format!(r#""include": ["p{}"]"#, i + 1));
            }
            if i + 2 < len {
                fields.push(format!(r#""exclude_presets": ["p{}"]"#, i + 2));
            }
            presets.push(format!(r#""p{i}": {{ {} }}"#, fields.join(", ")));
        }
        let mut roots: Vec<String> = (0..len).map(|i| format!(r#""p{i}""#)).collect();
        if reverse_roots {
            roots.reverse();
        }
        format!(
            r#"{{ "schema_version": 2, "presets": {{ {} }}, "modes": [{{ "id": "chain", "enabled": true, "name": "Chain", "description": "Union depth", "base": {{ "include": [{}] }} }}] }}"#,
            presets.join(", "),
            roots.join(", ")
        )
    };
    load::Config::parse(&build_chain_cfg(32, false)).expect("32-node union chain (max depth 32) passes");
    assert!(load::Config::parse(&build_chain_cfg(33, false)).unwrap_err().contains("maximum depth"));
    assert!(load::Config::parse(&build_chain_cfg(33, true)).unwrap_err().contains("maximum depth"));
}

#[test]
fn codex_round5_p1_cooldown_and_interval_reentry() {
    // 1) Cooldown >= duration_seconds prevents a multi-use rule from overlapping its own branches
    let lethal_cd_ok = r#"{
        "schema_version": 2,
        "presets": {
            "ghost_p": { "visual": { "ghost": true } },
            "chick_p": { "mechanisms": { "chicken_pose": true } }
        },
        "modes": [{
            "id": "lcd_ok",
            "enabled": true,
            "name": "LcdOk",
            "description": "10s cooldown prevents 5s timed buffs from overlapping",
            "base": {
                "rules": [{
                    "id": "l1",
                    "when": { "trigger": "on_lethal", "sources": ["enemy_damage"] },
                    "cooldown_seconds": 10.0,
                    "uses_per_life": 2,
                    "do": {
                        "pick_branch": [
                            { "id": "b1", "weight": 1, "do": [{ "action": "apply_preset", "target": "self", "preset": "ghost_p", "duration_seconds": 5.0 }] },
                            { "id": "b2", "weight": 1, "do": [{ "action": "apply_preset", "target": "self", "preset": "chick_p", "duration_seconds": 5.0 }] }
                        ]
                    }
                }]
            }
        }]
    }"#;
    load::Config::parse(lethal_cd_ok).expect("cooldown >= duration prevents same-rule timed overlap");

    // 2) Cooldown < duration_seconds allows re-trigger before expiry -> rejected
    let lethal_short_cd_err = lethal_cd_ok.replace("\"cooldown_seconds\": 10.0", "\"cooldown_seconds\": 4.0");
    assert!(load::Config::parse(&lethal_short_cd_err).unwrap_err().contains("chicken_pose"));

    // 3) Asymmetric duration (5s vs 15s on 10s cooldown): 15s buff outlives cooldown -> rejected
    let asymmetric_err = lethal_cd_ok.replace(
        "\"preset\": \"chick_p\", \"duration_seconds\": 5.0",
        "\"preset\": \"chick_p\", \"duration_seconds\": 15.0",
    );
    assert!(load::Config::parse(&asymmetric_err).unwrap_err().contains("chicken_pose"));

    // 4) on_interval >= duration_seconds prevents overlap, whereas two separate rules still fail
    let interval_ok = r#"{
        "schema_version": 2,
        "presets": {
            "ghost_p": { "visual": { "ghost": true } },
            "chick_p": { "mechanisms": { "chicken_pose": true } }
        },
        "modes": [{
            "id": "iv_ok",
            "enabled": true,
            "name": "IvOk",
            "description": "Interval >= duration prevents overlap",
            "base": {
                "rules": [{
                    "id": "iv",
                    "when": { "trigger": "on_interval", "interval_seconds": 10.0, "team_relation": "enemy" },
                    "do": {
                        "pick_branch": [
                            { "id": "b1", "weight": 1, "do": [{ "action": "apply_preset", "target": "self", "preset": "ghost_p", "duration_seconds": 5.0 }] },
                            { "id": "b2", "weight": 1, "do": [{ "action": "apply_preset", "target": "self", "preset": "chick_p", "duration_seconds": 5.0 }] }
                        ]
                    }
                }]
            }
        }]
    }"#;
    load::Config::parse(interval_ok).expect("interval >= duration prevents same-rule overlap");

    let two_rules_err = r#"{
        "schema_version": 2,
        "presets": {
            "ghost_p": { "visual": { "ghost": true } },
            "chick_p": { "mechanisms": { "chicken_pose": true } }
        },
        "modes": [{
            "id": "two_r_err",
            "enabled": true,
            "name": "TwoRErr",
            "description": "Separate rules can still overlap independently",
            "base": {
                "rules": [
                    { "id": "l1", "when": { "trigger": "on_lethal", "sources": ["enemy_damage"] }, "cooldown_seconds": 10.0, "uses_per_life": 1, "do": [{ "action": "apply_preset", "target": "self", "preset": "ghost_p", "duration_seconds": 5.0 }] },
                    { "id": "l2", "when": { "trigger": "on_lethal", "sources": ["burn"] }, "cooldown_seconds": 10.0, "uses_per_life": 1, "do": [{ "action": "apply_preset", "target": "self", "preset": "chick_p", "duration_seconds": 5.0 }] }
                ]
            }
        }]
    }"#;
    assert!(load::Config::parse(two_rules_err).unwrap_err().contains("chicken_pose"));
}

#[test]
fn per_drawn_entry_requires_auto_delivery() {
    let source = minimal_main(&format!(
        "[{}]",
        minimal_mode(
            "m",
            r#"
        "grants":[{"id":"solo","select":{"kind":"per_drawn_entry","count":2},
                   "delivery":{"kind":"choice_card"},"payload":{"self_pool":[{"inline":{}},{"inline":{}},{"inline":{}}]}}]
    "#
        )
    ));
    let error = Config::parse(&source).unwrap_err();
    assert!(
        error.contains("per_drawn_entry select requires auto delivery; use random_players for choice_card"),
        "{error}"
    );
    Config::parse(&source.replace("per_drawn_entry", "random_players")).expect("random_players supports choice_card");
}

#[test]
fn auras_from_multiple_teammates_validate_the_combined_pack() {
    use serde_json::json;
    for (select, self_draws, reverse_order, conflicts) in [
        (json!({"kind":"all_players"}), 1, false, true),
        (json!({"kind":"per_team","count":2}), 1, false, true),
        (json!({"kind":"random_players","count":2}), 1, false, true),
        (json!({"kind":"per_drawn_entry","count":2}), 1, false, false),
        (json!({"kind":"per_drawn_entry","count":2}), 2, false, true),
        (json!({"kind":"per_team","count":1}), 1, false, false),
        (json!({"kind":"random_players","count":1}), 1, false, false),
        (json!({"kind":"all_players"}), 1, true, true),
    ] {
        let self_pool: Vec<_> = (0..self_draws).map(|i| json!({"inline":{"modifiers":{"health":105+i}}})).collect();
        let bird = if reverse_order {
            json!({"chicken_pose":true, "autostrafe":false})
        } else {
            json!({"chicken_pose":true})
        };
        let aura_pool = if reverse_order { ["strafe", "bird"] } else { ["bird", "strafe"] };
        let config = json!({
            "schema_version":2,
            "presets":{
                "bird":{"mechanisms":bird},
                "strafe":{"mechanisms":{"autostrafe":true}}
            },
            "modes":[{"id":"aura","enabled":true,"name":"Aura","description":"Test",
                "grants":[{"id":"teammate","select":select,"payload":{"self_pool":self_pool,"team_aura_pool":aura_pool}}]
            }]
        });
        let parsed = load::Config::parse(&config.to_string());
        if conflicts {
            let error = parsed.unwrap_err();
            assert!(
                error.contains("grants.teammate.aura") && error.contains("chicken_pose conflicts"),
                "{error}"
            );
            if reverse_order {
                assert!(error.contains("bird+strafe"), "{error}");
            }
        } else {
            assert!(parsed.is_ok(), "{parsed:?}");
        }
    }
}

#[test]
fn same_layer_self_and_aura_validate_only_reachable_orders() {
    use serde_json::json;
    let one = json!(["strafe"]);
    let two = json!(["strafe", {"inline":{"modifiers":{"health":105}}}]);
    let draw_one = json!({"kind":"per_drawn_entry","count":1});
    let draw_two = json!({"kind":"per_drawn_entry","count":2});
    let all_players = json!({"kind":"all_players"});
    for (select, self_pool, include_self, clear_strafe, conflicts) in [
        (&draw_one, &two, false, false, false),
        (&draw_one, &two, true, true, false),
        (&draw_two, &one, true, true, false),
        (&draw_two, &two, false, true, true),
        (&all_players, &one, false, true, true),
        (&all_players, &one, true, true, true),
    ] {
        let bird = if clear_strafe {
            json!({"chicken_pose":true,"autostrafe":false})
        } else {
            json!({"chicken_pose":true})
        };
        let config = json!({
            "schema_version":2,
            "presets":{
                "strafe":{"mechanisms":{"autostrafe":true}},
                "bird":{"mechanisms":bird}
            },
            "modes":[{"id":"aura","enabled":true,"name":"Aura","description":"Test","grants":[{
                "id":"teammate","layer":"team_aura","select":select,
                "payload":{"self_pool":self_pool,"team_aura_pool":["bird"],"aura_include_self":include_self}
            }]}]
        });
        let parsed = load::Config::parse(&config.to_string());
        if conflicts {
            let error = parsed.unwrap_err();
            assert!(
                error.contains("grants.teammate.aura.bird+grants.teammate.strafe") && error.contains("chicken_pose conflicts"),
                "{error}"
            );
        } else {
            assert!(parsed.is_ok(), "{parsed:?}");
        }
    }
}

#[test]
fn v2_error_bag_accumulates_spans_and_caps_at_max_errors() {
    use serde_json::json;

    // Load/resolve phase accumulates independent top-level + preset + world_preset errors with file:line:col#pointer.
    let multi_load = r#"{
        "schema_version": 2,
        "logging": { "retention_days": 0 },
        "presets": { "bad_p": { "loadout": { "weapons": { "give": ["weapon_not_real"] } } } },
        "world_presets": { "bad_wp": { "friction": -1.0 } },
        "modes": [{ "id": "ok", "enabled": true, "name": "Ok", "description": "Ok" }]
    }"#;
    let err = load::Config::parse_set("main.jsonc", multi_load, vec![], vec![], vec![]).unwrap_err();
    assert!(err.contains("main.jsonc:") && err.contains("#/logging/retention_days"), "{err}");
    assert!(err.contains("#/presets/bad_p") && err.contains("weapon_not_real"), "{err}");
    assert!(err.contains("#/world_presets/bad_wp") && err.contains("friction"), "{err}");

    // Semantic validation accumulates errors across inline & fragment modes with their origins.
    let two_bad_modes = load::Config::parse_set(
        "main.jsonc",
        r#"{
            "schema_version": 2,
            "modes": [{ "id": "m1", "enabled": true, "name": "M1", "description": "D", "world": { "ordinary_chickens": true } }]
        }"#,
        vec![],
        vec![],
        vec![(
            "modes/02.jsonc".into(),
            r#"[{ "id": "m2", "enabled": true, "name": "M2", "description": "D", "world": { "win_condition": "team_deathmatch", "teammates_as_enemies": true } }]"#
                .into(),
        )],
    )
    .unwrap_err();
    assert!(
        two_bad_modes.contains("main.jsonc:") && two_bad_modes.contains("#/modes/0/id") && two_bad_modes.contains("ordinary_chickens"),
        "{two_bad_modes}"
    );
    assert!(
        two_bad_modes.contains("modes/02.jsonc:") && two_bad_modes.contains("#/0/id") && two_bad_modes.contains("teammates_as_enemies=true"),
        "{two_bad_modes}"
    );

    // Caps at MAX_ERRORS (25) with trailing summary line.
    let bad_modes: Vec<_> = (0..28)
        .map(|i| json!({ "id": format!("bad_{i}"), "enabled": true, "name": "B", "description": "D", "world": { "ordinary_chickens": true } }))
        .collect();
    let capped = load::Config::parse(&json!({ "schema_version": 2, "modes": bad_modes }).to_string()).unwrap_err();
    assert!(capped.ends_with("\n... and 3 more errors"), "{capped}");
    assert_eq!(capped.lines().count(), crate::jsonc::MAX_ERRORS + 1, "{capped}");
}

#[test]
fn choice_card_capture_triggers_and_clutch_underdog_shape_are_validated() {
    let valid = minimal_main(&format!(
        "[{}]",
        minimal_mode(
            "clutch",
            r#""grants":[{"id":"comeback","select":{"kind":"clutch_underdog","max_alive":1,"min_enemy_alive":3},"delivery":{"kind":"choice_card","passive":true},"payload":{"self_pool":[{"inline":{}},{"inline":{}},{"inline":{}}]}}]"#,
        )
    ));
    let parsed = load::Config::parse(&valid).expect("valid clutch_underdog config");
    assert!(parsed.choice_card.is_none());

    let empty_triggers = format!(
        r#"{{"schema_version":2,"choice_card":{{"capture_triggers":[]}},"modes":[{}]}}"#,
        minimal_mode("ok", "")
    );
    assert_eq!(
        load::Config::parse(&empty_triggers).unwrap().choice_card.unwrap().capture_triggers,
        Vec::<String>::new()
    );

    for bad_triggers in [
        format!(
            r#"{{"schema_version":2,"choice_card":{{"capture_triggers":["say"]}},"modes":[{}]}}"#,
            minimal_mode("ok", "")
        ),
        format!(
            r#"{{"schema_version":2,"choice_card":{{"capture_triggers":["autobuy","AutoBuy"]}},"modes":[{}]}}"#,
            minimal_mode("ok", "")
        ),
        format!(
            r#"{{"schema_version":2,"choice_card":{{"capture_triggers":["bad space"]}},"modes":[{}]}}"#,
            minimal_mode("ok", "")
        ),
    ] {
        assert!(load::Config::parse(&bad_triggers).is_err(), "{bad_triggers}");
    }

    for bad_select in [
        r#"{"kind":"clutch_underdog","max_alive":0}"#,
        r#"{"kind":"clutch_underdog","min_enemy_alive":0}"#,
        r#"{"kind":"clutch_underdog","min_enemy_ratio":0.0}"#,
        r#"{"kind":"clutch_underdog","min_enemy_hp_ratio":-1.0}"#,
    ] {
        let src = minimal_main(&format!(
            "[{}]",
            minimal_mode(
                "bad",
                &format!(r#""grants":[{{"id":"c","select":{bad_select},"payload":{{"self_pool":[{{"inline":{{}}}}]}}}}]"#),
            )
        ));
        assert!(load::Config::parse(&src).is_err(), "{bad_select}");
    }

    let handoff = minimal_main(&format!(
        "[{}]",
        minimal_mode(
            "bad_handoff",
            r#""grants":[{"id":"c","select":{"kind":"clutch_underdog"},"lifecycle":"incumbent_handoff","payload":{"self_pool":[{"inline":{}}]}}]"#,
        )
    ));
    assert!(load::Config::parse(&handoff).unwrap_err().contains("incumbent_handoff"));
}

#[test]
fn ghost_hop_settings_validate_ranges_and_speed_cap_order() {
    let valid = minimal_main(&format!(
        "[{}]",
        minimal_mode(
            "ghost_ok",
            r#""base":{"visual":{"ghost":{"landing_stealth_grace_seconds":0.0,"hop_direction":"non_forward","hop_boost_speed":0.0,"hop_chain_gain":0.0,"hop_max_speed":0.0,"hop_auto_jump":false}}}"#,
        )
    ));
    let parsed = load::Config::parse(&valid).expect("zero-disabled ghost hop settings are valid");
    let resolved = parsed.modes[0].base.visual.ghost.apply(None).unwrap();
    assert_eq!(resolved.landing_stealth_grace_seconds, 0.0);
    assert_eq!(resolved.hop_direction, super::GhostHopDirection::NonForward);

    for bad_ghost in [
        r#"{"speed_reveal_full":0.0}"#,
        r#"{"speed_reveal_full":-10.0}"#,
        r#"{"speed_reveal_start":100.0}"#,
        r#"{"hop_direction":"forward"}"#,
        r#"{"landing_stealth_grace_seconds":-0.1}"#,
        r#"{"landing_stealth_grace_seconds":2.5}"#,
        r#"{"hop_boost_speed":-1.0}"#,
        r#"{"hop_boost_speed":1001.0}"#,
        r#"{"hop_chain_gain":-1.0}"#,
        r#"{"hop_chain_gain":201.0}"#,
        r#"{"hop_max_speed":1201.0}"#,
        r#"{"hop_boost_speed":300.0,"hop_max_speed":250.0}"#,
    ] {
        let src = minimal_main(&format!(
            "[{}]",
            minimal_mode("bad_ghost", &format!(r#""base":{{"visual":{{"ghost":{bad_ghost}}}}}"#))
        ));
        assert!(load::Config::parse(&src).is_err(), "{bad_ghost}");
    }
}

#[test]
fn devour_settings_validate_defaults_bounds_and_mode_compatibility() {
    let valid = minimal_main(&format!("[{}]", minimal_mode("devour_ok", r#""base":{"mechanisms":{"devour":true}}"#,)));
    let parsed = load::Config::parse(&valid).expect("devour bool shorthand is valid");
    let resolved = parsed.modes[0].base.mechanisms.devour.clone().apply(None).unwrap();
    assert_eq!(resolved, super::DevourSettings::default());

    let custom = minimal_main(&format!(
        "[{}]",
        minimal_mode(
            "devour_custom",
            r#""base":{"mechanisms":{"devour":{"trigger":"use","range_units":96,"max_held":3,"digest_seconds":8,"last_enemy_max_seconds":3,"isolate_comms":false,"heal_on_kill":25,"heal_cap_hp":125,"map_layouts":{"de_dust2":{"isolated_points":[{"origin":[0,0,500]}],"return_points":[{"origin":[100,200,64]}]}}}}}"#,
        )
    ));
    let custom_cfg = load::Config::parse(&custom).expect("custom devour settings should parse");
    let custom_devour = custom_cfg.modes[0].base.mechanisms.devour.clone().apply(None).unwrap();
    assert_eq!(custom_devour.trigger, super::DevourTrigger::Use);
    assert_eq!(custom_devour.max_held, 3);
    assert!(!custom_devour.isolate_comms);
    assert_eq!(custom_devour.map_layouts["de_dust2"].isolated_points[0].origin, [0.0, 0.0, 500.0]);

    for bad_devour in [
        r#"{"victim_camera":"isolated_fixed"}"#,
        r#"{"range_units":8.0}"#,
        r#"{"range_units":300.0}"#,
        r#"{"max_held":0}"#,
        r#"{"max_held":9}"#,
        r#"{"digest_seconds":0.0}"#,
        r#"{"last_enemy_max_seconds":-1.0}"#,
        r#"{"carrier_speed_multiplier":0.1}"#,
        r#"{"carrier_scale_per_victim":0.6}"#,
        r#"{"heal_on_kill":-1}"#,
        r#"{"heal_cap_hp":0}"#,
        r#"{"map_layouts":{"":{"isolated_points":[{"origin":[0,0,100]}]}}}"#,
    ] {
        let src = minimal_main(&format!(
            "[{}]",
            minimal_mode("bad_devour", &format!(r#""base":{{"mechanisms":{{"devour":{bad_devour}}}}}"#))
        ));
        assert!(load::Config::parse(&src).is_err(), "{bad_devour}");
    }

    let tdm_devour = minimal_main(&format!(
        "[{}]",
        minimal_mode(
            "tdm_devour",
            r#""world":{"win_condition":"team_deathmatch"},"base":{"mechanisms":{"devour":true}}"#
        )
    ));
    assert!(load::Config::parse(&tdm_devour).unwrap_err().contains("devour"));

    let mine_devour = minimal_main(&format!(
        "[{}]",
        minimal_mode(
            "mine_devour",
            r#""base":{"mechanisms":{"potato_mine":{"arm_seconds":1,"radius":64,"damage":50},"devour":true}}"#
        )
    ));
    assert!(load::Config::parse(&mine_devour).unwrap_err().contains("devour"));
}

#[test]
fn silhouette_glow_validates_defaults_bounds_overrides_and_capabilities() {
    let valid = minimal_main(&format!("[{}]", minimal_mode("glow_ok", r#""base":{"visual":{"silhouette_glow":true}}"#)));
    let parsed = load::Config::parse(&valid).expect("silhouette_glow bool shorthand is valid");
    let resolved = parsed.modes[0].base.visual.silhouette_glow.apply(None).unwrap();
    assert_eq!(resolved, super::SilhouetteGlowSettings::default());
    assert_eq!(resolved.color.resolve(2), [230, 148, 61, 255]);
    assert_eq!(resolved.color.resolve(3), [88, 166, 255, 255]);

    let missing = super::missing_capabilities_for_mode(Capabilities::default(), &parsed.modes[0], &parsed, false);
    assert!(missing.contains(&"silhouette_glow"), "{missing:?}");

    let custom = minimal_main(&format!(
        "[{}]",
        minimal_mode(
            "glow_custom",
            r#""base":{"visual":{"silhouette_glow":{"color":{"kind":"custom","rgba":[10,20,30,200]},"audience":"all","max_distance_u":1800,"min_distance_u":100,"spectators":"follow_target","hidden_targets":"reveal"}}},"teams":{"t":{"visual":{"silhouette_glow":false}}}"#,
        )
    ));
    let parsed_custom = load::Config::parse(&custom).expect("custom silhouette_glow should parse");
    let ct_stack = super::OverlayStack::team_base(&parsed_custom.modes[0], false);
    let t_stack = super::OverlayStack::team_base(&parsed_custom.modes[0], true);
    let mut rng = StdRng::seed_from_u64(1);
    let ct_state = ct_stack.resolve(&mut rng);
    let ct_glow = ct_state.visual.silhouette_glow.expect("ct inherits custom glow");
    assert_eq!(ct_glow.color.resolve(2), [10, 20, 30, 200]);
    assert_eq!(ct_glow.audience, super::SilhouetteGlowAudience::All);
    assert_eq!(ct_glow.max_distance_u, 1800.0);
    assert_eq!(ct_glow.min_distance_u, 100.0);
    assert_eq!(ct_glow.spectators, super::SilhouetteGlowSpectators::FollowTarget);
    assert_eq!(ct_glow.hidden_targets, super::SilhouetteGlowHiddenTargets::Reveal);
    assert!(t_stack.resolve(&mut rng).visual.silhouette_glow.is_none());

    for bad_glow in [
        r#"{"max_distance_u":0}"#,
        r#"{"max_distance_u":40000}"#,
        r#"{"min_distance_u":-1}"#,
        r#"{"max_distance_u":500,"min_distance_u":500}"#,
        r#"{"color":{"kind":"custom"}}"#,
        r#"{"audience":"spectators"}"#,
    ] {
        let src = minimal_main(&format!(
            "[{}]",
            minimal_mode("bad_glow", &format!(r#""base":{{"visual":{{"silhouette_glow":{bad_glow}}}}}"#))
        ));
        assert!(load::Config::parse(&src).is_err(), "{bad_glow}");
    }
}

#[test]
fn view_magnet_and_los_auto_discharge_validate_defaults_bounds_overrides_and_capabilities() {
    let valid = minimal_main(&format!(
        "[{}]",
        minimal_mode("assist_ok", r#""base":{"mechanisms":{"view_magnet":true,"los_auto_discharge":true}}"#)
    ));
    let parsed = load::Config::parse(&valid).expect("assist bool shorthands are valid");
    let resolved_magnet = parsed.modes[0].base.mechanisms.view_magnet.clone().apply(None).unwrap();
    let resolved_los = parsed.modes[0].base.mechanisms.los_auto_discharge.apply(None).unwrap();
    assert_eq!(resolved_magnet, super::ViewMagnetSettings::default());
    assert_eq!(resolved_los, super::LosAutoDischargeSettings::default());

    let missing = super::missing_capabilities_for_mode(Capabilities::default(), &parsed.modes[0], &parsed, false);
    assert!(missing.contains(&"view_magnet"), "{missing:?}");
    assert!(missing.contains(&"los_auto_discharge"), "{missing:?}");
    assert!(missing.contains(&"smoke_line_of_sight"), "{missing:?}");

    let ignore_smoke = minimal_main(&format!(
        "[{}]",
        minimal_mode(
            "assist_ignore_smoke",
            r#""base":{"mechanisms":{"view_magnet":{"smoke":"ignore"},"los_auto_discharge":{"smoke":"ignore"}}}"#
        )
    ));
    let parsed_ignore = load::Config::parse(&ignore_smoke).expect("ignore smoke assist should parse");
    let missing_ignore = super::missing_capabilities_for_mode(Capabilities::default(), &parsed_ignore.modes[0], &parsed_ignore, false);
    assert!(missing_ignore.contains(&"view_magnet"), "{missing_ignore:?}");
    assert!(missing_ignore.contains(&"los_auto_discharge"), "{missing_ignore:?}");
    assert!(!missing_ignore.contains(&"smoke_line_of_sight"), "{missing_ignore:?}");

    let custom = minimal_main(&format!(
        "[{}]",
        minimal_mode(
            "assist_custom",
            r#""base":{"mechanisms":{"view_magnet":{"kind":"omnidirectional","activation":"while_equipped","camera_sync":"silent","fov_degrees":360,"max_turn_deg_per_second":720,"max_distance_u":4096,"target_parts":["chest"],"recoil_compensation":false,"movement_fix":false,"smoke":"ignore","filter_protected":false,"hidden_targets":"reveal"},"los_auto_discharge":{"source":"assisted","max_distance_u":4096,"smoke":"ignore","scope":"auto_scope","grounded_crouch":true,"filter_protected":false,"hidden_targets":"reveal"}}},"teams":{"t":{"mechanisms":{"view_magnet":false,"los_auto_discharge":null}}}"#
        )
    ));
    let parsed_custom = load::Config::parse(&custom).expect("custom assist config should parse");
    let ct_stack = super::OverlayStack::team_base(&parsed_custom.modes[0], false);
    let t_stack = super::OverlayStack::team_base(&parsed_custom.modes[0], true);
    let mut rng = StdRng::seed_from_u64(1);
    let ct_state = ct_stack.resolve(&mut rng);
    let ct_magnet = ct_state.mechanisms.view_magnet.expect("ct inherits view_magnet");
    assert_eq!(ct_magnet.kind, super::ViewMagnetKind::Omnidirectional);
    assert_eq!(ct_magnet.activation, super::ViewMagnetActivation::WhileEquipped);
    assert_eq!(ct_magnet.camera_sync, super::ViewMagnetCameraSync::Silent);
    assert_eq!(ct_magnet.fov_degrees, 360.0);
    assert_eq!(ct_magnet.max_turn_deg_per_second, Some(720.0));
    assert_eq!(ct_magnet.target_parts, vec![super::ViewMagnetTargetPart::Chest]);
    assert!(!ct_magnet.recoil_compensation);
    assert!(!ct_magnet.movement_fix);
    let ct_los = ct_state.mechanisms.los_auto_discharge.expect("ct inherits los_auto_discharge");
    assert_eq!(ct_los.source, super::LosAutoDischargeSource::Assisted);
    assert_eq!(ct_los.scope, super::LosAutoDischargeScope::AutoScope);
    assert!(ct_los.grounded_crouch);
    assert!(!ct_los.filter_protected);
    let t_state = t_stack.resolve(&mut rng);
    assert!(t_state.mechanisms.view_magnet.is_none());
    assert!(t_state.mechanisms.los_auto_discharge.is_none());

    for bad_magnet in [
        r#"{"fov_degrees":0}"#,
        r#"{"kind":"cone","fov_degrees":181}"#,
        r#"{"kind":"omnidirectional","fov_degrees":361}"#,
        r#"{"max_turn_deg_per_second":0}"#,
        r#"{"max_turn_deg_per_second":40000}"#,
        r#"{"max_distance_u":0}"#,
        r#"{"max_distance_u":40000}"#,
        r#"{"target_parts":[]}"#,
        r#"{"target_parts":["head","head"]}"#,
        r#"{"unknown_key":true}"#,
    ] {
        let src = minimal_main(&format!(
            "[{}]",
            minimal_mode("bad_magnet", &format!(r#""base":{{"mechanisms":{{"view_magnet":{bad_magnet}}}}}"#))
        ));
        assert!(load::Config::parse(&src).is_err(), "{bad_magnet}");
    }

    for bad_los in [
        r#"{"max_distance_u":0}"#,
        r#"{"max_distance_u":40000}"#,
        r#"{"scope":"auto"}"#,
        r#"{"unknown_key":true}"#,
    ] {
        let src = minimal_main(&format!(
            "[{}]",
            minimal_mode("bad_los", &format!(r#""base":{{"mechanisms":{{"los_auto_discharge":{bad_los}}}}}"#))
        ));
        assert!(load::Config::parse(&src).is_err(), "{bad_los}");
    }
}
