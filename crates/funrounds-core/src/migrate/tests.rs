// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;

const EXAMPLE: &str = include_str!("fixtures/v1-example.jsonc");
const EN: &str = include_str!("../../../../configs/i18n/en.jsonc");
const ZH_CN: &str = include_str!("../../../../configs/i18n/zh-CN.jsonc");

fn migrate(source: &str) -> Result<MigratedConfigSet, MigrateError> {
    migrate_v1_set(
        &MigrateInput {
            main_path: "fixture.jsonc",
            main_source: source,
            modes: Vec::new(),
            i18n: None,
        },
        &MigrateOptions::default(),
    )
}

#[test]
fn repository_example_and_both_catalogs_round_trip() {
    let input = MigrateInput {
        main_path: "example.jsonc",
        main_source: EXAMPLE,
        modes: Vec::new(),
        i18n: Some(vec![("zh-CN.jsonc".into(), ZH_CN.into()), ("en.jsonc".into(), EN.into())]),
    };
    let legacy = Config::parse(EXAMPLE).unwrap();
    let migrated = migrate_v1_set(&input, &MigrateOptions::default()).unwrap();
    let v2 = migrated.parse().unwrap();
    assert_eq!(
        v2.modes.iter().map(|mode| (&mode.id, mode.enabled)).collect::<Vec<_>>(),
        legacy.modes.iter().map(|mode| (&mode.id, mode.enabled)).collect::<Vec<_>>()
    );
    assert!(migrated.warnings.is_empty());
    assert!(v2.night_vision.is_some());
    for (filename, source) in migrated.i18n {
        assert_eq!(
            serde_json::from_str::<Value>(&source).unwrap()["$schema"],
            "../schemas/i18n.schema.json",
            "{filename}"
        );
    }
}

#[test]
fn migrated_self_interval_waits_for_a_matching_target() {
    let source = r#"{"modes":[{"id":"interval","enabled":true,"name":"Interval","description":"Test",
        "recipes":{"turn":[{"id":"turn","weight":1,"steps":[{"ability":"view_turn","target":"self"}]}]},
        "abilities":{"view_turn":{"yaw_delta_degrees":[20,40]}},
        "triggers":{"interval":{"recipe":"turn","interval_seconds":3,"team_relation":"ally","cooldown_seconds":0,"uses_per_life":1}}
    }]}"#;
    let config = migrate(source).unwrap().parse().unwrap();
    let rule = &config.modes[0].base.rules[0];
    assert_eq!(rule.condition.unwrap().target_present, Some(true));
}

#[test]
fn healthshot_does_not_create_warmup() {
    let output = migrate(
        r#"{"healthshot": {"heal_base_fraction": 0.25},
        "modes": [{"id":"a","name":"A","description":"A","enabled":true}]}"#,
    )
    .unwrap();
    assert!(output.parse().unwrap().warmup.is_none());
}

use crate::v2::{
    GrantDelivery, GrantLayer, GrantLifecycle, GrantSelect, OverlayPriority, OverlayStack, PoolEntry, RuleAction, RuleActionPlan, RuleTrigger,
};
use rand::{Rng, RngExt, SeedableRng, rngs::StdRng, seq::IndexedRandom};

fn fixture(mut main: Value, modes: impl IntoIterator<Item = Value>) -> String {
    main["modes"] = json!(
        modes
            .into_iter()
            .enumerate()
            .map(|(index, mode)| row(&format!("mode_{index}"), mode))
            .collect::<Vec<_>>()
    );
    encode(&main)
}

fn row(id: &str, mut mode: Value) -> Value {
    mode["id"] = json!(id);
    mode["name"] = json!(id);
    mode["description"] = json!("A migration fixture.");
    mode["enabled"] = json!(true);
    mode
}

fn parsed(main: Value, modes: impl IntoIterator<Item = Value>) -> v2::Config {
    migrate(&fixture(main, modes)).unwrap().parse().unwrap()
}

fn state(mode: &v2::Mode, t: bool, extra: Option<(OverlayPriority, &v2::CapabilityPack)>) -> v2::ResolvedPlayerState {
    let mut stack = OverlayStack::default();
    stack.push(OverlayPriority::DefaultsBase, &mode.defaults_base);
    stack.push(OverlayPriority::ModeBase, &mode.base);
    if let Some(team) = if t { &mode.teams.t } else { &mode.teams.ct } {
        stack.push(OverlayPriority::Team, team);
    }
    if let Some((priority, pack)) = extra {
        stack.push(priority, pack);
    }
    stack.resolve(&mut StdRng::seed_from_u64(7))
}

#[test]
fn fragments_keep_their_labels_and_clears_and_warmup_is_independent() {
    let source = r#"{
        "healthshot": {"heal_base_fraction": 0.3, "cap_base_multiple": 5},
        "night_vision": false,
        "prices": {"healthshot_cash": 17},
        "chicken": {},
        "defaults": {
            "loadout": {"give_weapons":"all", "give_knife":"all", "weapons":["ak47","awp","hegrenade"], "ammo":"clip", "replenish":["hegrenade"]},
            "rules": {"respawn":{"team":"all","wave_seconds":9}, "random_spawn":"all"},
            "combat": {"damage":{"weapons":{"ak47":3}}, "reflect_damage":0.5},
            "stats": {"health":150},
            "visual": {"color":[10,20,30], "hide_hud":["radar"], "world_scale":{"dropped_weapon":1.5}}
        },
        "warmup": {"enabled":false, "visual":{"ghost":{"team":"counter_terrorists","slow_walk_alpha":113}},
                   "rules":{"respawn":{"team":"terrorists","delay_seconds":2}}}
    }"#;
    let mut second = row(
        "clear",
        json!({
            "loadout":{"weapons":[],"replenish":[]}, "rules":{"random_spawn":"none","respawn":false,"ordinary_chickens":false},
            "combat":{"damage":{"weapons":null}, "reflect_damage":null},
            "visual":{"color":false,"hide_hud":["crosshair"],"world_scale":{"dropped_weapon":false}},
        }),
    );
    second["enabled"] = json!(false);
    let input = MigrateInput {
        main_path: "main.jsonc",
        main_source: source,
        i18n: None,
        modes: vec![
            ("modes/10-clear.jsonc".into(), encode(&json!({"modes": [second]}))),
            ("2-inherit.jsonc".into(), encode(&json!([row("inherit", json!({}))]))),
        ],
    };
    let migrated = migrate_v1_set(&input, &MigrateOptions::default()).unwrap();
    assert_eq!(
        migrated.modes.iter().map(|(path, _)| path.as_str()).collect::<Vec<_>>(),
        ["modes/2-inherit.jsonc", "modes/10-clear.jsonc"]
    );
    let main: Value = serde_json::from_str(&migrated.main).unwrap();
    assert_eq!(main["$schema"], "schemas/funrounds.schema.json");
    assert_eq!(main["defaults"]["base"]["modifiers"]["health"]["set"], 150);
    let second: Value = serde_json::from_str(&migrated.modes[1].1).unwrap();
    assert_eq!(second["$schema"], "../schemas/modes.schema.json");
    assert_eq!(second["modes"][0]["base"]["mechanisms"]["reflect_damage"], Value::Null);
    let v2 = migrated.parse().unwrap();
    assert!(v2.night_vision.is_none());
    assert_eq!(v2.prices.healthshot_cash, 17);
    assert!(v2.modes[0].world.ordinary_chickens);
    assert!(!v2.modes[1].enabled);
    assert!(!v2.modes[1].world.ordinary_chickens);
    assert_eq!(state(&v2.modes[0], false, None).modifiers.weapon_damage["ak47"], 3.0);
    let cleared = state(&v2.modes[1], false, None);
    assert!(cleared.modifiers.weapon_damage.is_empty());
    assert!(cleared.mechanisms.reflect_damage.is_none() && !cleared.mechanisms.random_spawn);
    assert!(cleared.mechanisms.respawn.is_none());
    assert!(cleared.loadout.weapons.is_empty() && cleared.visual.rgba.is_none());
    assert!(cleared.loadout.replenish.is_empty());
    assert_eq!(state(&v2.modes[0], false, None).loadout.replenish, [crate::GrenadeKind::He]);
    assert_eq!(cleared.loadout.knives, 1);
    assert_eq!(cleared.loadout.ammo, crate::Ammo::Clip);
    assert!(!cleared.visual.hud.hide_radar && cleared.visual.hud.hide_crosshair);
    let warmup = v2.warmup.unwrap();
    assert!(!warmup.enabled);
    let t = state(&warmup.mode, true, None);
    let ct = state(&warmup.mode, false, None);
    assert_eq!(t.modifiers.health, 100);
    assert_eq!(t.loadout.ammo, crate::Ammo::Reserve);
    assert!(t.mechanisms.self_push.is_some());
    assert!(t.visual.ghost.is_none() && ct.visual.ghost.is_some());
    assert_eq!(t.mechanisms.respawn, Some(crate::RespawnTiming::Delay(2.0)));
    assert!(ct.mechanisms.respawn.is_none());
    assert_eq!(ct.mechanisms.healthshot.unwrap().cap_base_multiple, 5);
    assert_eq!(warmup.mode.world.team_names.as_ref().unwrap().ct.as_deref(), Some("潜伏者"));

    let without_pointers = migrate_v1_set(
        &input,
        &MigrateOptions {
            emit_schema_pointers: false,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(serde_json::from_str::<Value>(&without_pointers.modes[0].1).unwrap().is_array());
    assert_eq!(without_pointers.parse().unwrap().modes, v2.modes);
}

#[test]
fn shared_draw_is_the_same_plan_and_sample_across_teams() {
    let source = fixture(
        json!({"defaults":{"loadout":{"give_weapons":"all","weapons":["ak47","awp"],"give_knife":"all"}}}),
        [
            json!({"loadout":{"clear_weapons":"terrorists","give_knife":{"ct":2}}}),
            json!({"loadout":{"give_weapons":"terrorists","ammo":"reserve","kill_loadout":{}}}),
            json!({"loadout":{"weapons":{"pick":[{"from":["ak47","awp"]}],"per_spawn":true}}}),
            json!({"loadout":{"weapons":{"pick":[{"from":["ak47","awp"]}],"per_player":true}}}),
        ],
    );
    let v2 = migrate(&source).unwrap().parse().unwrap();
    let t = state(&v2.modes[0], true, None).loadout;
    let ct = state(&v2.modes[0], false, None).loadout;
    assert!(t.clear && !ct.clear);
    assert_eq!((t.knives, ct.knives), (0, 2));
    let t_key = t.weapons.shared_cache_key().unwrap();
    let ct_key = ct.weapons.shared_cache_key().unwrap();
    let legacy = Config::parse(&fixture(json!({}), [json!({"loadout":{"weapons":["ak47","awp"]}})])).unwrap();
    for seed in 0..16 {
        let mut v1_rng = StdRng::seed_from_u64(seed);
        let mut v2_rng = StdRng::seed_from_u64(seed);
        let v1 = legacy.modes[0].select_equipment(&mut v1_rng);
        let cache = BTreeMap::from([(t_key.clone().0, (t_key.clone().1, t.weapons.sample(&mut v2_rng)))]);
        assert_eq!(cache[&ct_key.0], (ct_key.1.clone(), v1.iter().map(|&item| item.to_owned()).collect()));
    }
    let excluded = state(&v2.modes[1], false, None);
    assert!(excluded.loadout.weapons.is_empty());
    assert_eq!(excluded.loadout.knives, 1);
    assert_eq!(excluded.loadout.ammo, crate::Ammo::Reserve);
    let RuleAction::GrantLoadout {
        mode: v2::GrantLoadoutMode::UpgradeOne,
        weapons: Some(weapons),
    } = excluded.rules[0].iter_actions()[0]
    else {
        panic!("missing upgrade rule");
    };
    assert_eq!(weapons.candidates().collect::<Vec<_>>(), ["ak47", "awp"]);
    assert_eq!(state(&v2.modes[2], false, None).loadout.weapons.draw, v2::WeaponDrawScope::PerSpawn);
    assert_eq!(state(&v2.modes[3], false, None).loadout.weapons.draw, v2::WeaponDrawScope::PerPlayer);
}

#[test]
fn all_legacy_preset_atoms_and_reference_collisions_are_preserved() {
    let main = json!({
        "ability_presets": {
            "root": {
                "speed":2, "gravity":0.5, "damage_multiplier":-2, "grapple":{}, "ghost":{"team":"none"},
                "throwing_knives":true, "bunnyhop":true, "autostrafe":true, "explosive_bullets":{},
                "head_scale":1.25, "body_scale":0.75, "damage_taken_multiplier":0.5, "crouch_damage_taken_multiplier":1.5,
                "fall_damage_multiplier":2, "fixed_outgoing_damage":3, "kill_heal_fraction":0.25, "hit_knockback":100,
                "hit_steal_bullet_chance":0.5, "landing_bounce":128, "recoil_impulse_scale":-0.75, "ammo":"clip",
                "low_hp_ramp":{"max_speed":2,"max_damage":3}, "chain_damage":{"fraction":0.25,"radius":256},
                "revive_once":{"at_death_spot":true}, "self_push":{"impulse_scale":0.75},
                "headshots_only":true, "silent_footsteps":true, "first_hit_invulnerable":true
            },
            "presets":{"speed":2},
            "world_presets":{"gravity":0.5},
            "boss_root":{"speed":3},
            "boss_root_2":{"gravity":0.6},
            "mut_friction":{"speed":1.5},
            "linked":{"include":["@presets","world_presets"],"head_scale":1.5}
        },
        "boss_abilities":{"root":{"include":["linked"],"damage_multiplier":2}},
        "mutator_pools":{"world":["friction","big_head"]}
    });
    let output = migrate(&fixture(
        main,
        [
            json!({"abilities":{"boss_evolution":true}}),
            json!({"mutators":{"all":{"pool":"world","friction":2.5}}}),
        ],
    ))
    .unwrap();
    let config = output.parse().unwrap();
    let body: Value = serde_json::from_str(&output.presets).unwrap();
    let presets = &body["presets"];
    assert_eq!(body["$schema"], "../schemas/presets.schema.json");
    assert_eq!(presets["linked"]["include"], json!(["presets_2", "world_presets_2"]));
    assert_eq!(presets["root"]["name"], "root");
    assert_eq!(presets["root"]["visual"]["ghost"], false);
    assert_eq!(presets["root"]["mechanisms"]["auto_jump"], true);
    assert_eq!(config.world_presets["mut_friction_2"].name.as_deref(), Some("friction"));
    assert!(config.presets.contains_key("boss_root_3"));
    let atoms = &config.presets["root"].pack;
    let resolved = state(&config.modes[0], false, Some((OverlayPriority::Role, atoms)));
    let m = resolved.modifiers;
    assert_eq!((m.speed, m.gravity, m.damage_multiplier), (2.0, 0.5, -2.0));
    assert_eq!(
        (m.damage_taken_multiplier, m.crouch_damage_taken_multiplier, m.fall_damage_scale),
        (0.5, 1.5, Some(2.0))
    );
    assert_eq!(
        (m.head_scale, m.body_scale, m.fixed_outgoing_damage, m.recoil_impulse_scale),
        (Some(1.25), Some(0.75), Some(3.0), Some(-0.75))
    );
    assert_eq!(m.headshots.mode, v2::HeadshotsMode::Only);
    assert_eq!(resolved.loadout.ammo, crate::Ammo::Clip);
    let mech = resolved.mechanisms;
    assert!(mech.throwing_knives.is_some() && mech.autostrafe && mech.auto_jump && mech.silent_footsteps && mech.first_hit_invulnerable);
    assert!(mech.grapple.is_some() && mech.explosive_bullets.is_some() && mech.low_hp_ramp.is_some());
    let push = mech.self_push.unwrap();
    assert_eq!(push.impulse_scale, 0.75);
    assert!(push.forced);
    assert_eq!(mech.landing_bounce, Some(128.0));
    let rules = &atoms.rules;
    assert_eq!(
        rules.iter().map(|rule| rule.slot.as_deref().unwrap()).collect::<Vec<_>>(),
        [
            "kill_heal_fraction",
            "hit_knockback",
            "hit_steal_bullet_chance",
            "chain_damage",
            "revive_once"
        ]
    );
    assert!(matches!(
        rules[0].iter_actions()[0],
        RuleAction::Heal {
            max_health_basis: v2::HealMaxBasis::NativeMaxHealth,
            cap: v2::HealCap::NativeMaxHealth,
            ..
        }
    ));
    assert_eq!(rules[4].limit_scope, v2::LimitScope::RoundConnection);
    assert!(matches!(
        rules[4].iter_actions()[0],
        RuleAction::Revive {
            at_death_spot: true,
            consume_uses_before_chance: true
        }
    ));
}

#[test]
fn one_grant_overrides_a_nonunit_base_without_changing_shared_presets() {
    let base = json!({"ability_presets":{"factor":{"speed":2,"gravity":0.5}, "grant":{"include":["factor"],"speed":1.5,"autostrafe":true}, "other":{"head_scale":1.5}}});
    let pick = json!({"pool":["grant", "other"],"offer_count":2,"allow_skip_random":false});
    let v2 = parsed(
        base,
        [
            json!({"movement":{"speed":0.7,"gravity":2.0},"skill_pick":pick}),
            json!({"skill_pick":pick}),
        ],
    );
    for (index, expected_no_grant) in [(0, (0.7, 2.0)), (1, (1.0, 1.0))] {
        let mode = &v2.modes[index];
        let state_without_grant = state(mode, true, None);
        assert_eq!(
            (state_without_grant.modifiers.speed, state_without_grant.modifiers.gravity),
            expected_no_grant
        );
        let channel = &mode.grants[0];
        assert_eq!(
            (channel.layer, channel.select, channel.lifecycle),
            (GrantLayer::SkillPick, GrantSelect::AllPlayers {}, GrantLifecycle::Round)
        );
        let PoolEntry::Preset(preset) = &channel.payload.self_pool[0] else {
            panic!("expected a preset reference")
        };
        assert_eq!(preset == "grant", index == 1);
        let with_grant = state(mode, true, Some((OverlayPriority::SkillPick, &v2.presets[preset].pack)));
        assert_eq!((with_grant.modifiers.speed, with_grant.modifiers.gravity), (3.0, 0.5));
        assert!(with_grant.mechanisms.autostrafe);
    }
}

#[test]
fn both_numeric_conflicts_require_explicit_opt_in() {
    for (mode, stat, reason) in [
        (
            json!({"movement":{"speed":0.7},"skill_pick":{"pool":["speed","gravity"],"offer_count":2},
            "vip":{"roles":["speed"],"team_buff_pool":["head"]}}),
            "speed",
            "multiple co-reachable grants",
        ),
        (
            json!({"skill_pick":{"pool":["speed","gravity"],"offer_count":2},
            "mutators":{"all":{"pool":"speed_only","speed":1.5}}}),
            "speed",
            "a legacy world or solo mutator",
        ),
        (
            json!({"skill_pick":{"pool":["speed","gravity"],"offer_count":2},
            "mutators":{"solo":{"pool":"gravity_only","gravity":0.75}}}),
            "gravity",
            "a legacy world or solo mutator",
        ),
    ] {
        let source = fixture(
            json!({"ability_presets": {"speed":{"speed":2}, "gravity":{"gravity":0.5}, "head":{"head_scale":1.5}},
            "mutator_pools":{"speed_only":["speed"], "gravity_only":["gravity"]}}),
            [mode],
        );
        let MigrateError::NumericStacking(rejection) = migrate(&source).unwrap_err() else {
            panic!("expected numeric conflict")
        };
        assert_eq!(rejection.mode, "mode_0");
        assert_eq!(rejection.stat, stat);
        assert!(rejection.reason.contains(reason));
        let input = MigrateInput {
            main_path: "stack.jsonc",
            main_source: &source,
            modes: Vec::new(),
            i18n: None,
        };
        let accepted = migrate_v1_set(
            &input,
            &MigrateOptions {
                allow_v2_numeric_stacking: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(accepted.warnings, [rejection]);
        assert!(accepted.warnings[0].to_string().contains("v2 will multiply"));
        let main: Value = serde_json::from_str(&accepted.main).unwrap();
        assert!(main.pointer(&format!("/modes/0/base/modifiers/{stat}/set")).is_none());
    }
}

#[test]
fn combined_mutator_quota_retains_cross_scope_keys_and_vetoes() {
    use crate::{Mutator, MutatorDraw, MutatorRule};
    let source = fixture(
        json!({
            "mutator_pools":{"all":["friction","ground_acceleration","big_head","speed"],"solo":["big_head","self_push"]},
            "defaults":{"mutators":{"all":{"pool":"all","count":2,"friction":1.5,"speed":1.25},"solo":{"pool":"solo","count":2}}}
        }),
        [
            json!({}),
            json!({"movement":{"ground_acceleration":null,"self_push":false}, "abilities":{"big_head":false}}),
        ],
    );
    let v1 = Config::parse(&source).unwrap();
    let v2 = migrate(&source).unwrap().parse().unwrap();
    let world = v2.modes[0].world.mutators.as_ref().unwrap();
    assert_eq!(world.count, v1.modes[0].mutators.all.as_ref().unwrap().count);
    assert_eq!(world.entries.len(), 4);
    assert_eq!(
        world
            .entries
            .iter()
            .filter(|entry| matches!(entry, v2::MutatorEntryRef::WorldPreset(_)))
            .count(),
        2
    );
    let solo = &v2.modes[0].grants[0];
    assert!(matches!(solo.select, GrantSelect::PerDrawnEntry { count: 2, chance: 1.0 }));
    let keys = solo
        .payload
        .self_pool
        .iter()
        .map(|entry| {
            let PoolEntry::Preset(id) = entry else { panic!("expected solo preset") };
            v2.presets[id].mutator_key.unwrap()
        })
        .collect::<Vec<_>>();
    assert_eq!(keys, [v2::MutatorKey::BigHead, v2::MutatorKey::SelfPush]);
    let PoolEntry::Preset(push) = &solo.payload.self_pool[1] else {
        panic!("expected self-push preset");
    };
    let selected = state(&v2.modes[0], true, Some((OverlayPriority::SoloMutator, &v2.presets[push].pack)));
    assert!(selected.mechanisms.self_push.unwrap().forced);
    for entry in &world.entries {
        if let v2::MutatorEntryRef::Preset(id) = entry
            && v2.presets[id].mutator_key == Some(v2::MutatorKey::BigHead)
        {
            assert!(keys.contains(&v2::MutatorKey::BigHead));
        }
    }
    let v1_draw = MutatorRule::draw(v1.modes[0].mutators.solo.as_ref(), &mut StdRng::seed_from_u64(6), |mutator, _| {
        if mutator == Mutator::BigHead {
            Err(crate::MutatorSkip::AllConflict)
        } else {
            Ok(())
        }
    });
    assert!(matches!(v1_draw, MutatorDraw::Rolled { picked, .. } if picked == [(Mutator::SelfPush, ())]));
    let excluded = &v2.modes[1].world.mutators.as_ref().unwrap().exclude_presets;
    assert!(excluded.contains(&"mut_ground_acceleration".into()) && excluded.contains(&"mut_big_head".into()));
    assert!(v2.modes[1].grants.is_empty()); // Both legacy solo entries were vetoed.
}

fn referenced_presets<'a>(config: &'a v2::Config, entries: &[PoolEntry]) -> Vec<&'a v2::Preset> {
    entries
        .iter()
        .map(|entry| {
            let PoolEntry::Preset(id) = entry else {
                panic!("expected a migrated preset reference")
            };
            &config.presets[id]
        })
        .collect()
}

// Exercise an exported pool with the v1 roll order and without-replacement draw.
fn draw_weighted<'a, T>(available: &mut Vec<&'a T>, weight: impl Fn(&T) -> u32, rng: &mut impl Rng) -> &'a T {
    let total = available.iter().map(|entry| u64::from(weight(entry))).sum::<u64>();
    let roll = rng.random_range(0..total);
    let mut cumulative = 0;
    let index = available
        .iter()
        .position(|entry| {
            cumulative += u64::from(weight(entry));
            roll < cumulative
        })
        .unwrap();
    available.swap_remove(index)
}

fn draw_migrated_preset<'a>(available: &mut Vec<&'a v2::Preset>, rng: &mut impl Rng) -> &'a v2::Preset {
    draw_weighted(available, |preset| preset.weight, rng)
}

#[test]
fn choice_card_preserves_weighted_offer_pool_and_fallback_candidates() {
    let source = fixture(
        json!({
            "ability_presets":{"small":{"head_scale":0.75,"weight":1},"large":{"head_scale":1.5,"weight":3},"fast":{"speed":1.5,"weight":2}},
            "choice_card":{"layout_resource":"panorama/layout/custom_game/choice.vxml_c"},
        }),
        [
            json!({"mutators":{"solo":{"presets":["small","large","fast"],"choice_count":2,"timeout_seconds":12}}}),
            json!({"skill_pick":{"pool":["small","large","fast"],"offer_count":2,"timeout_seconds":31,"allow_skip_random":false}}),
            json!({"vip":{"roles":["fast"],"team_buff_pool":["small"],"buff_applies_to_vip":false}}),
        ],
    );
    let v1 = Config::parse(&source).unwrap();
    let v2 = migrate(&source).unwrap().parse().unwrap();
    assert_eq!(v1.choice_card, v2.choice_card);
    for (mode, timeout, allow_skip) in [(0, 12.0, true), (1, 31.0, false)] {
        let grant = &v2.modes[mode].grants[0];
        assert_eq!(
            grant.delivery,
            GrantDelivery::ChoiceCard {
                offer_count: 2,
                timeout_seconds: timeout,
                allow_skip_random: allow_skip,
                passive: None,
            }
        );
        let v1_pool = if mode == 0 {
            v1.modes[mode].mutators.solo.as_ref().unwrap().presets.as_ref().unwrap()
        } else {
            &v1.modes[mode].skill_pick.as_ref().unwrap().pool
        };
        assert_eq!(
            grant.payload.self_pool,
            v1_pool
                .iter()
                .map(|entry| {
                    assert_eq!(v2.presets[&entry.key].weight, entry.weight);
                    PoolEntry::Preset(entry.key.clone())
                })
                .collect::<Vec<_>>()
        );
        let GrantDelivery::ChoiceCard { offer_count, .. } = grant.delivery else {
            unreachable!()
        };
        let presets = referenced_presets(&v2, &grant.payload.self_pool);
        let mut fallback_slots = BTreeSet::new();
        for seed in 0..32 {
            let mut v1_rng = StdRng::seed_from_u64(seed);
            let mut v2_rng = StdRng::seed_from_u64(seed);
            let mut v1_remaining: Vec<_> = v1_pool.iter().collect();
            let legacy_offer: Vec<_> = (0..offer_count)
                .map(|_| draw_weighted(&mut v1_remaining, |entry| entry.weight, &mut v1_rng))
                .collect();
            let mut remaining = presets.clone();
            let offer: Vec<_> = (0..offer_count).map(|_| draw_migrated_preset(&mut remaining, &mut v2_rng)).collect();
            let offers: BTreeSet<_> = offer.iter().map(|preset| preset.id.as_str()).collect();
            assert_eq!(offers.len(), usize::from(offer_count));
            assert_eq!(
                offer.iter().map(|preset| preset.id.as_str()).collect::<Vec<_>>(),
                legacy_offer.iter().map(|entry| entry.key.as_str()).collect::<Vec<_>>()
            );

            // Timeout chooses uniformly from offered cards, not from the weighted pool.
            let picked = offer.choose(&mut v2_rng).unwrap();
            let legacy_pick = legacy_offer.choose(&mut v1_rng).unwrap();
            assert!(offers.contains(picked.id.as_str()));
            assert_eq!(picked.id, legacy_pick.key);
            fallback_slots.insert(offer.iter().position(|preset| preset.id == picked.id).unwrap());
            let priority = if mode == 0 {
                OverlayPriority::SoloMutator
            } else {
                OverlayPriority::SkillPick
            };
            let resolved = state(&v2.modes[mode], true, Some((priority, &v2.presets[&picked.id].pack)));
            assert_eq!(resolved.modifiers.speed, legacy_pick.abilities.speed.unwrap_or(1.0));
            assert_eq!(resolved.modifiers.head_scale, legacy_pick.abilities.head_scale);
        }
        assert_eq!(fallback_slots, BTreeSet::from([0, 1]));
    }
    assert_eq!(v2.modes[0].grants[0].select, GrantSelect::RandomPlayers { count: 1, chance: 1.0 });
    let vip = &v2.modes[2].grants[0];
    assert_eq!(
        (vip.layer, vip.select, vip.lifecycle),
        (GrantLayer::Role, GrantSelect::PerTeam { count: 1 }, GrantLifecycle::AliveBound)
    );
    assert_eq!(vip.payload.team_aura_pool, [PoolEntry::Preset("small".into())]);
    assert!(!vip.payload.aura_include_self);
}

#[test]
fn lethal_recipe_is_self_contained_and_can_be_cleared_or_replaced() {
    let source = fixture(
        json!({"defaults":{
            "abilities":{"visual_invisibility":{"duration_seconds":2}},
            "recipes":{"escape":[{"id":"cloak","weight":3,"steps":[{"ability":"visual_invisibility","target":"self"}]}]},
            "triggers":{"on_lethal":{"recipe":"escape","sources":["fall","burn"],"cooldown_seconds":15,"uses_per_life":1}}
        }}),
        [
            json!({}),
            json!({"recipes":null,"triggers":false}),
            json!({"triggers":{"inspect":{"with":"knife","recipe":"escape","cooldown_seconds":2,"uses_per_life":null}}}),
            json!({"triggers":{"on_lethal":{"recipe":"escape","sources":["fall","burn"],"cooldown_seconds":15,"uses_per_life":2}}}),
        ],
    );
    let legacy = Config::parse(&source).unwrap();
    let v2 = migrate(&source).unwrap().parse().unwrap();
    let lethal = &v2.modes[0].base.rules[0];
    let RuleTrigger::OnLethal { sources } = &lethal.when else {
        panic!("expected lethal interception")
    };
    assert_eq!(lethal.limit_scope, v2::LimitScope::Life);
    assert_eq!((lethal.uses_per_life, lethal.cooldown_seconds), (Some(1), 15.0));
    let RuleActionPlan::PickBranch(branches) = &lethal.action_plan else {
        panic!("expected a branch")
    };
    assert_eq!((branches[0].id.as_str(), branches[0].weight), ("cloak", 3));
    assert_eq!(branches[0].actions, [RuleAction::VisualInvisibility { duration_seconds: 2.0 }]);

    let v1_mode = &legacy.modes[0];
    let v1_rule = v1_mode.triggers.on_lethal.as_ref().unwrap();
    let v1_branch = &v1_mode.recipes[&v1_rule.recipe][0];
    let crate::AbilityStep::Invisibility(seconds) = v1_branch.steps[0].resolve(v1_mode).unwrap() else {
        panic!("expected v1 invisibility action");
    };
    let v1_action = RuleAction::VisualInvisibility { duration_seconds: seconds };

    // Exercise both decoded policies with the same lethal-hit trace. Wave 3
    // owns the engine HP write and dispatch; this model observes the state
    // immediately before the queued action would run.
    #[derive(Debug, Default, PartialEq)]
    struct RescueLife {
        hp: i32,
        used: u32,
        ready_at: f32,
    }
    let mut v1_life = RescueLife::default();
    let mut v2_life = RescueLife::default();
    let intercept = |life: &mut RescueLife, allowed: &[crate::LethalSource], limit: Option<u32>, cooldown, source, now| {
        life.hp = 0;
        if !allowed.contains(&source) || limit.is_some_and(|limit| life.used >= limit) || now < life.ready_at {
            return false;
        }
        life.hp = 1;
        life.used += 1;
        life.ready_at = now + cooldown;
        true
    };
    for (source, time, expected, snapshot) in [
        (crate::LethalSource::EnemyDamage, 1.0, false, RescueLife::default()),
        (
            crate::LethalSource::Fall,
            2.0,
            true,
            RescueLife {
                hp: 1,
                used: 1,
                ready_at: 17.0,
            },
        ),
        (
            crate::LethalSource::Burn,
            18.0,
            false,
            RescueLife {
                hp: 0,
                used: 1,
                ready_at: 17.0,
            },
        ),
    ] {
        let v1_intercepts = intercept(
            &mut v1_life,
            &v1_rule.sources,
            Some(v1_rule.uses_per_life.get()),
            v1_rule.cooldown_seconds,
            source,
            time,
        );
        let v2_intercepts = intercept(&mut v2_life, sources, lethal.uses_per_life, lethal.cooldown_seconds, source, time);
        assert_eq!((v1_intercepts, v2_intercepts), (expected, expected));
        assert_eq!(v1_life, snapshot);
        assert_eq!(v2_life, snapshot);
        assert_eq!(v1_intercepts.then_some(&v1_action), v2_intercepts.then_some(&branches[0].actions[0]));
    }
    assert!(legacy.modes[1].triggers.on_lethal.is_none() && legacy.modes[1].recipes.is_empty());
    assert!(state(&v2.modes[1], false, None).rules.is_empty());
    assert!(legacy.modes[2].triggers.on_lethal.is_none() && legacy.modes[2].triggers.inspect.is_some());
    let [inspect] = &v2.modes[2].base.rules[..] else {
        panic!("expected only the replacement rule")
    };
    assert!(matches!(inspect.when, RuleTrigger::OnInspect { .. }));

    let [two_uses] = &v2.modes[3].base.rules[..] else {
        panic!("expected a single two-use lethal rule")
    };
    let RuleTrigger::OnLethal { sources } = &two_uses.when else {
        panic!("expected lethal interception")
    };
    assert_eq!((two_uses.uses_per_life, two_uses.cooldown_seconds), (Some(2), 15.0));
    let mut life = RescueLife::default();
    for (now, expected, snapshot) in [
        (2.0, true, (1, 1, 17.0)),
        (16.0, false, (0, 1, 17.0)), // One use remains, but the cooldown has not expired.
        (17.0, true, (1, 2, 32.0)),
        (33.0, false, (0, 2, 32.0)), // The cooldown has expired, but no uses remain.
    ] {
        assert_eq!(
            intercept(
                &mut life,
                sources,
                two_uses.uses_per_life,
                two_uses.cooldown_seconds,
                crate::LethalSource::Fall,
                now,
            ),
            expected,
            "lethal hit at {now}s",
        );
        assert_eq!((life.hp, life.used, life.ready_at), snapshot);
    }
}

#[test]
fn boss_evolution_keeps_growth_timing_and_the_positive_weight_handoff_pool() {
    let source = fixture(
        json!({
            "boss_abilities":{"boost":{"speed":2,"weight":5},"heal":{"kill_heal_fraction":0.3}, "disabled":{"weight":0,"gravity":0.5}}
        }),
        [json!({"abilities":{"boss_evolution":{"threshold_hp":{"per_alive_player":250}}}})],
    );
    let v1 = Config::parse(&source).unwrap();
    let v2 = migrate(&source).unwrap().parse().unwrap();
    let legacy = &v1.modes[0];
    let mode = &v2.modes[0];
    let before = legacy.boss_evolution.as_ref().unwrap();
    let after = mode.world.boss_evolution.as_ref().unwrap();
    assert_eq!(
        (before.threshold_hp, crate::BOSS_EVOLUTION_INTERVAL),
        (after.threshold_hp, after.heal_interval_seconds)
    );
    assert_eq!((after.incumbent_heal, after.challenger_heal), (75, 50));
    let mut tracker = crate::PlayerTracker::default();
    tracker.connect(1);
    tracker.connect(2);
    let incumbent = tracker.spawn(1, 1, 1).unwrap();
    let challenger = tracker.spawn(2, 1, 2).unwrap();
    let mut competitors = [(incumbent, 150), (challenger, 100)];
    let (first, _) = crate::boss::boss_evolution_tick(&mut competitors, None, after.threshold_hp);
    assert_eq!(first, Some(incumbent));
    assert_eq!(competitors, [(incumbent, 200), (challenger, 150)]);
    competitors[1].1 = 250;
    let (next, _) = crate::boss::boss_evolution_tick(&mut competitors, first, after.threshold_hp);
    assert_eq!(
        competitors,
        [(incumbent, 200 + after.incumbent_heal), (challenger, 250 + after.challenger_heal)]
    );
    assert_eq!(next, Some(challenger));
    assert_eq!(
        after.boss_pool,
        [PoolEntry::Preset("boss_boost".into()), PoolEntry::Preset("boss_heal".into())]
    );
    assert_eq!(v2.presets["boss_boost"].weight, 5);
    assert_eq!(v2.presets["boss_disabled"].weight, 0);
    let legacy_pool = legacy.boss_abilities.as_ref().unwrap();
    let pool = referenced_presets(&v2, &after.boss_pool);
    let mut crowns = BTreeSet::new();
    let mut handoffs = BTreeSet::new();
    let mut changed_on_handoff = false;
    for seed in 0..32 {
        let mut v1_rng = StdRng::seed_from_u64(seed);
        let mut v2_rng = StdRng::seed_from_u64(seed);
        let mut first_id = None;
        for new_boss in [first.unwrap(), next.unwrap()] {
            let mut legacy_groups: Vec<_> = legacy_pool.groups.iter().collect();
            let old_pick = draw_weighted(&mut legacy_groups, |group| group.weight, &mut v1_rng);
            // On each new crown, sample from the full pool again.
            let pick = draw_migrated_preset(&mut pool.clone(), &mut v2_rng);
            assert_eq!(pick.id.strip_prefix("boss_"), Some(old_pick.key.as_str()));
            let selected = state(mode, true, Some((OverlayPriority::Boss, &pick.pack)));
            assert_eq!(selected.modifiers.speed, old_pick.abilities.speed.unwrap_or(1.0));
            let kill_heal = selected.rules.iter().find(|rule| rule.slot.as_deref() == Some("kill_heal_fraction"));
            if let Some(fraction) = old_pick.abilities.kill_heal_fraction {
                let heal = kill_heal.unwrap();
                assert_eq!(heal.when, RuleTrigger::OnKill { enemy_only: true });
                assert!(matches!(heal.iter_actions()[0], RuleAction::Heal { max_health_fraction: Some(value), .. } if *value == fraction));
            } else {
                assert!(kill_heal.is_none());
            }
            if new_boss == incumbent {
                first_id = Some(pick.id.as_str());
                crowns.insert(pick.id.as_str());
            } else {
                changed_on_handoff |= first_id != Some(pick.id.as_str());
                handoffs.insert(pick.id.as_str());
            }
        }
    }
    assert_eq!(crowns, BTreeSet::from(["boss_boost", "boss_heal"]));
    assert_eq!(handoffs, crowns);
    assert!(changed_on_handoff);
}

#[test]
fn boss_battle_moves_ct_respawn_into_the_fight_gate_only() {
    let source = fixture(
        json!({"boss_abilities":{"boost":{"speed":2}}}),
        [
            json!({"abilities":{"boss_battle":true}}),
            json!({"abilities":{"boss_battle":true},"rules":{"respawn":{"team":"all","wave_seconds":7}}}),
            json!({"abilities":{"boss_battle":true},"rules":{"respawn":false}}),
            json!({"abilities":{"boss_battle":true},"rules":{"respawn":null}}),
            json!({"abilities":{"boss_battle":true},"rules":{"respawn":{"team":"terrorists","delay_seconds":2}}}),
        ],
    );
    let v1 = Config::parse(&source).unwrap();
    let v2 = migrate(&source).unwrap().parse().unwrap();
    let timing = [
        Some(crate::RespawnTiming::Delay(5.0)),
        Some(crate::RespawnTiming::Wave(7.0)),
        None,
        None,
        None,
    ];
    for ((legacy, mode), expected) in v1.modes.iter().zip(&v2.modes).zip(timing) {
        let settings = mode.world.boss_battle.as_ref().unwrap();
        assert_eq!(
            settings.ct_respawn,
            legacy.respawn.filter(|respawn| respawn.team.matches(3)).map(|respawn| respawn.timing)
        );
        assert_eq!(settings.ct_respawn, expected);
        assert_eq!(state(mode, false, None).mechanisms.respawn, None);
        let mut round =
            crate::BossBattleRound::select_roles(settings.count, settings.post_boss_outcome, &[1, 2], &mut StdRng::seed_from_u64(4)).unwrap();
        let ct_respawn_allowed = |round: &crate::BossBattleRound| round.fight_active() && settings.ct_respawn.is_some();
        assert!(round.fight_active());
        assert_eq!(ct_respawn_allowed(&round), expected.is_some());
        let boss = [1, 2].into_iter().find(|&pawn| round.is_boss(pawn)).unwrap();
        assert_eq!(round.eliminate(boss), Some(settings.post_boss_outcome));
        assert!(!round.fight_active());
        assert!(!ct_respawn_allowed(&round));
    }
}

#[test]
fn periodic_and_world_draws_preserve_legacy_distributions() {
    let source = fixture(
        json!({}),
        [json!({
            "movement":{"bunnyhop":true, "periodic_speed":true, "periodic_gravity":"legacy"},
            "rules":{"bomb":{"kind":"native","plant_time":"random"},"random_spawn":"counter_terrorists",
                     "respawn":{"team":"terrorists","delay_seconds":2.5}},
            "visual":{"color":[1,2,3],"translucent":true,"hide_player_identification":true,
                      "world_scale":{"dropped_weapon":{"min":2,"max":2},"c4_chicken":false}}
        })],
    );
    let migrated = migrate(&source).unwrap();
    let main: Value = serde_json::from_str(&migrated.main).unwrap();
    let mode = &main["modes"][0];
    assert_eq!(mode["world"]["world_scale"]["dropped_weapon"], json!({"min":2.0,"max":2.0}));
    assert_eq!(
        mode["world"]["world_scale"]["planted_c4"],
        json!([range(0.75, 3.0, 3), range(0.5, 0.75, 1), range(3.0, 15.0, 1)])
    );
    assert_eq!(
        mode["world"]["bomb"]["plant_time"],
        json!([range(2.0, 5.0, 71), range(0.0, 3.0, 15), range(3.0, 30.0, 15)])
    );
    let v2 = migrated.parse().unwrap();
    let mode = &v2.modes[0];
    assert_eq!(mode.world.periodic_speed.as_ref().unwrap().interval_seconds, 10.0);
    assert_eq!(mode.world.periodic_gravity.as_ref().unwrap().interval_seconds, 10.0);
    assert!(matches!(mode.world.bunnyhop_convar, Some(v2::BunnyhopConvarPolicy::Enabled(_))));
    assert_eq!(mode.world.teamid_overhead, Some(false));
    let t = state(mode, true, None);
    let ct = state(mode, false, None);
    assert_eq!(t.mechanisms.respawn, Some(crate::RespawnTiming::Delay(2.5)));
    assert!(ct.mechanisms.respawn.is_none() && ct.mechanisms.random_spawn && !t.mechanisms.random_spawn);
    assert!(!t.mechanisms.auto_jump);
    assert_eq!(t.visual.rgba, Some([1, 2, 3, 127]));
    assert_eq!(t.visual.hud.hide_player_identification, Some(true));
}

#[test]
fn malformed_v1_reports_the_fragment_and_duplicate_property() {
    let input = MigrateInput {
        main_path: "main",
        main_source: "{}",
        i18n: None,
        modes: vec![("broken.jsonc".into(), r#"[{"id":"a","id":"b"}]"#.into())],
    };
    let error = migrate_v1_set(&input, &MigrateOptions::default()).unwrap_err().to_string();
    assert!(error.contains("modes/broken.jsonc:1:") && error.contains("duplicate property"), "{error}");
}

#[test]
fn replenishment_is_independent_of_spawn_weapon_recipients() {
    let source = fixture(
        json!({}),
        ["terrorists", "none"].map(|recipients| {
            json!({
                "loadout":{"weapons":["hegrenade"],"give_weapons":recipients,"replenish":["hegrenade"]},
            })
        }),
    );
    let config = migrate(&source).unwrap().parse().unwrap();
    for (mode, t_receives_weapon) in config.modes.iter().zip([true, false]) {
        let t = state(mode, true, None).loadout;
        let ct = state(mode, false, None).loadout;
        if t_receives_weapon {
            assert!(t.weapons.contains_candidate("hegrenade"));
        } else {
            assert!(t.weapons.is_empty());
        }
        assert!(ct.weapons.is_empty());
        assert_eq!(t.replenish, [crate::GrenadeKind::He]);
        assert_eq!(ct.replenish, t.replenish);
    }
}

#[test]
fn merged_settings_preserve_typed_gameplay_values() {
    let source = fixture(
        json!({
            "quick_defuse":false, "hostage_rescue_compat":true, "night_vision":{"cooldown_seconds":3},
            "defaults":{
                "movement":{"grapple":{"max_distance":1200,"pull_gain":2}},
                "visual":{"third_person":{"distance":125,"follow_eyes":false}},
                "stats":{"health_decay":true,"health_speed":true,"health_decay_settings":{"interval":3,"percent":5}},
                "abilities":{"regeneration":{"delay_seconds":5,"interval_seconds":3,"heal":7}}
            }
        }),
        [
            json!({"movement":{"grapple":{"max_speed":750}},
                "visual":{"third_person":{"clip_camera_offset":false},"fov":100},
                "stats":{"health_damage":true,"health_decay_settings":{"percent":3}},
                "abilities":{"regeneration":{"heal_percent":3},"weapon_on_fire":{"chance":0.25,"switch_weight":3,"drop_weight":2,"cooldown_seconds":4}},
                "combat":{"fall_damage_scale":2,"spawn_protection":true,"kill_protection":true,"fire_rate":1.5,"recoil":{"view_scale":0.5}},
                "economy":{"buy_time":30,"buy_limit":2,"round_money_floor":1000,"money_income":{"interval":2,"amount":200}}
            }),
            json!({"movement":{"grapple":false},"abilities":{"regeneration":null},"stats":{"health_decay":false}}),
        ],
    );
    let v1 = Config::parse(&source).unwrap();
    let v2 = migrate(&source).unwrap().parse().unwrap();
    let before = &v1.modes[0];
    let after = &v2.modes[0];
    let effective = state(after, true, None);
    assert_eq!(v2.night_vision, v1.night_vision);
    assert!(v2.hostage_rescue_compat);
    assert!(v2.quick_defuse.is_none());
    assert_eq!(effective.visual.third_person, before.third_person);
    assert_eq!(effective.visual.fov, before.fov);
    assert_eq!(effective.mechanisms.grapple, before.grapple);
    assert_eq!(effective.mechanisms.health_decay, Some(before.health_decay_settings));
    let curve = effective.mechanisms.health_curve.unwrap();
    assert_eq!((curve.speed, curve.damage, curve.curve), (true, true, before.health_curve.clone()));
    assert_eq!(effective.mechanisms.regeneration, before.regeneration);
    assert_eq!(effective.modifiers.fall_damage_scale, Some(2.0));
    assert_eq!(effective.modifiers.fire_rate, 1.5);
    assert_eq!(effective.modifiers.recoil_view_scale, Some(0.5));
    assert_eq!(
        (after.world.buy_time, after.world.buy_limit, after.world.round_money_floor),
        (Some(30.0), Some(2), Some(1000))
    );
    let income = effective.mechanisms.money_income.unwrap();
    assert_eq!((income.interval_seconds, income.amount), (2.0, 200));
    let fire = effective.rules.iter().find(|rule| matches!(rule.when, RuleTrigger::OnFire {})).unwrap();
    assert_eq!((fire.chance, fire.cooldown_seconds), (0.25, 4.0));
    assert!(matches!(
        fire.iter_actions()[0],
        RuleAction::DisarmOrSwitchWeapon {
            switch_weight: 3,
            drop_weight: 2
        }
    ));
    let spawn = effective.rules.iter().find(|rule| matches!(rule.when, RuleTrigger::OnSpawn {})).unwrap();
    assert!(matches!(
        spawn.iter_actions()[0],
        RuleAction::Invulnerable {
            duration_seconds: 0.5,
            clear_on_attack: false,
            real_client_only: false
        }
    ));
    let kill = effective.rules.iter().find(|rule| rule.id.as_deref() == Some("kill_protection")).unwrap();
    assert!(matches!(
        kill.iter_actions()[0],
        RuleAction::Invulnerable {
            duration_seconds: 0.5,
            clear_on_attack: false,
            real_client_only: true,
        }
    ));
    let cleared = state(&v2.modes[1], false, None);
    assert!(cleared.mechanisms.grapple.is_none() && cleared.mechanisms.regeneration.is_none() && cleared.mechanisms.health_decay.is_none());
}

#[test]
fn catalog_fallback_still_parses_catalogs_and_resolves_required_labels() {
    let main = r#"{
        "i18n":{"default_language":"en"},
        "modes":[{"id":"custom","enabled":true,"name_key":"mode.custom.name","description":"Example."}]
    }"#;
    let mut input = MigrateInput {
        main_path: "catalog.jsonc",
        main_source: main,
        modes: Vec::new(),
        i18n: Some(vec![("en.jsonc".into(), r#"{"messages":{"mode.custom.name":"Custom"}}"#.into())]),
    };
    let strict = migrate_v1_set(&input, &MigrateOptions::default()).unwrap_err().to_string();
    assert!(strict.contains("missing") && strict.contains("en"), "{strict}");
    let fallback = MigrateOptions {
        allow_i18n_fallback: true,
        ..Default::default()
    };
    assert!(migrate_v1_set(&input, &fallback).is_ok());
    input.i18n.as_mut().unwrap()[0].1 = r#"{"messages":{"other.key":"Other"}}"#.into();
    for opts in [MigrateOptions::default(), fallback] {
        let missing = migrate_v1_set(&input, &opts).unwrap_err().to_string();
        assert!(
            missing.contains("missing default-language text key") && missing.contains("mode.custom.name"),
            "{missing}"
        );
    }
    input.i18n.as_mut().unwrap()[0].1 = r#"{"messages":{"mode.custom.name":99}}"#.into();
    let invalid = migrate_v1_set(&input, &fallback).unwrap_err().to_string();
    assert!(invalid.contains("i18n/en.jsonc") && invalid.contains("expected a string"), "{invalid}");
    input.i18n = None;
    for opts in [MigrateOptions::default(), fallback] {
        let missing = migrate_v1_set(&input, &opts).unwrap_err().to_string();
        assert!(missing.contains("mode.custom.name"), "{missing}");
    }
}

#[test]
fn clamped_preset_includes_materialize_without_changing_descendant_dag_math() {
    let source = fixture(
        json!({"ability_presets":{
            "atom":{"speed":8,"gravity":0.01,"damage_multiplier":1e30,"damage_taken_multiplier":20,
                    "crouch_damage_taken_multiplier":20,"fall_damage_multiplier":20,"recoil_impulse_scale":-100,"bunnyhop":true},
            "saturated":{"name":"Clamped","include":["atom"],"speed":2,"gravity":0.01,"damage_multiplier":2,
                         "damage_taken_multiplier":20,"crouch_damage_taken_multiplier":20,"fall_damage_multiplier":20,"recoil_impulse_scale":3},
            "undo":{"include":["saturated","atom"],"speed":0.5,"gravity":20e-1,"damage_multiplier":0.25,
                    "damage_taken_multiplier":0.125,"crouch_damage_taken_multiplier":0.125,"fall_damage_multiplier":0.125,"recoil_impulse_scale":0.25}
        }}),
        [json!({})],
    );
    let legacy = Config::parse(&source).unwrap();
    let migrated = migrate(&source).unwrap();
    let definitions: Value = serde_json::from_str(&migrated.presets).unwrap();
    let config = migrated.parse().unwrap();
    for id in ["saturated", "undo"] {
        assert!(definitions["presets"][id].get("include").is_none());
        let expected = legacy.ability_presets[id].abilities;
        let resolved = state(&config.modes[0], true, Some((OverlayPriority::SkillPick, &config.presets[id].pack)));
        let m = resolved.modifiers;
        assert_eq!(
            [
                Some(m.speed),
                Some(m.gravity),
                Some(m.damage_multiplier),
                Some(m.damage_taken_multiplier),
                Some(m.crouch_damage_taken_multiplier),
                m.fall_damage_scale,
                m.recoil_impulse_scale
            ],
            expected.multipliers(),
            "{id}",
        );
        assert!(resolved.mechanisms.auto_jump);
    }
    assert_eq!(config.presets["saturated"].name.as_deref(), Some("Clamped"));
    assert_eq!(
        state(&config.modes[0], false, Some((OverlayPriority::SkillPick, &config.presets["undo"].pack)))
            .modifiers
            .speed,
        8.0
    );
}

#[test]
fn cross_grant_clamps_include_three_layers_and_skip_mutually_exclusive_vip_pools() {
    let caps = json!({"damage_taken_multiplier":5,"crouch_damage_taken_multiplier":5,"fall_damage_multiplier":5,"recoil_impulse_scale":-5,
                      "speed":2.5,"gravity":0.05,"damage_multiplier":1e12});
    let main = json!({"ability_presets":{"boost":caps,"other":{"head_scale":1.5}}});
    let mode = |self_aura| {
        json!({
            "vip":{"roles":["boost"],"team_buff_pool":["boost"],"buff_applies_to_vip":self_aura},
            "skill_pick":{"pool":["boost","other"],"offer_count":2}
        })
    };
    let source = fixture(main.clone(), [mode(true)]);
    let input = MigrateInput {
        main_path: "stacked.jsonc",
        main_source: &source,
        modes: Vec::new(),
        i18n: None,
    };
    let MigrateError::NumericStacking(warning) = migrate_v1_set(&input, &MigrateOptions::default()).unwrap_err() else {
        panic!("expected cross-grant clamp rejection");
    };
    assert_eq!(warning.stat, "speed");
    assert!(warning.reason.contains("v1 clamp"));
    let output = migrate_v1_set(
        &input,
        &MigrateOptions {
            allow_v2_numeric_stacking: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        output.warnings.iter().map(|warning| warning.stat).collect::<Vec<_>>(),
        [
            "speed",
            "gravity",
            "damage_multiplier",
            "damage_taken_multiplier",
            "crouch_damage_taken_multiplier",
            "fall_damage_scale",
            "recoil_impulse_scale",
        ]
    );
    let config = output.parse().unwrap();
    let mode_v2 = &config.modes[0];
    let mut stack = OverlayStack::default();
    stack.push(OverlayPriority::DefaultsBase, &mode_v2.defaults_base);
    stack.push(OverlayPriority::ModeBase, &mode_v2.base);
    for priority in [OverlayPriority::TeamAura, OverlayPriority::SkillPick, OverlayPriority::Role] {
        stack.push(priority, &config.presets["boost"].pack);
    }
    assert_eq!(stack.resolve(&mut StdRng::seed_from_u64(7)).modifiers.fall_damage_scale, Some(125.0));
    assert!(migrate(&fixture(main, [mode(false)])).unwrap().warnings.is_empty());
}

#[test]
fn boss_evolution_replacement_and_world_draws_use_resolved_values() {
    let boss_random = json!({"tiers":[{"weight":1,"kind":"attacker_heal","min":11.25,"max":16.75}]});
    let static_random = json!({"tiers":[{"weight":3,"kind":"multiplier","min":-0.123456789,"max":1.987654321}]});
    let source = fixture(
        json!({
            "boss_abilities":{"boost":{"speed":2}},
            "defaults":{
                "abilities":{"boss_evolution":{"random_damage":boss_random}},
                "visual":{"world_scale":{"dropped_weapon":{"min":0.765432198,"max":2.347654321},"planted_c4":2.345678912}}
            },
        }),
        [
            json!({}),
            json!({"abilities":{"boss_evolution":{"threshold_hp":4000}}, "combat":{"damage":{"random":static_random}},
               "visual":{"world_scale":{"planted_c4":false}}}),
            json!({"abilities":{"boss_evolution":true}, "combat":{"damage":{"random":null}}}),
        ],
    );
    let legacy = Config::parse(&source).unwrap();
    let migrated = migrate(&source).unwrap();
    let config = migrated.parse().unwrap();
    let wire: Value = serde_json::from_str(&migrated.main).unwrap();
    for (before, after) in legacy.modes.iter().zip(&config.modes) {
        assert_eq!(
            before.boss_evolution.as_ref().unwrap().random_damage,
            after.world.boss_evolution.as_ref().unwrap().random_damage
        );
        assert_eq!(before.damage.random, state(after, true, None).modifiers.random_damage);
    }
    assert!(config.modes[1].world.boss_evolution.as_ref().unwrap().random_damage.is_none());
    assert!(config.modes[2].world.boss_evolution.as_ref().unwrap().random_damage.is_none());
    assert_eq!(wire["modes"][2]["base"]["modifiers"]["random_damage"], Value::Null);
    let crate::WorldScalePolicy::Range { min, max } = legacy.modes[0].world_scale.dropped_weapon else {
        panic!("expected a range")
    };
    assert_eq!(
        wire["modes"][0]["world"]["world_scale"]["dropped_weapon"],
        json!({"min": min, "max": max})
    );
    assert!(config.modes[1].world.world_scale.planted_c4.is_none());
}

#[test]
fn boss_only_presets_keep_raw_values_but_included_presets_keep_v1_clamps() {
    let main = json!({
        "ability_presets":{
            "fast":{"speed":2.0}, "other":{"head_scale":1.5}, "low":{"gravity":0.01}
        },
        "boss_abilities":{
            "raw":{"gravity":0.0005},
            "composed":{"include":["low"],"gravity":0.01}
        }
    });
    let source = fixture(main.clone(), [json!({"abilities":{"boss_evolution":true}})]);
    let legacy = Config::parse(&source).unwrap();
    let output = migrate(&source).unwrap();
    assert!(output.warnings.is_empty());
    let config = output.parse().unwrap();
    let mode = &config.modes[0];
    let v1_gravities: Vec<_> = legacy.modes[0]
        .boss_abilities
        .as_ref()
        .unwrap()
        .groups
        .iter()
        .map(|group| group.abilities.gravity)
        .collect();
    assert_eq!(v1_gravities, [Some(0.001), Some(0.0005)]);
    for (id, expected) in [("boss_raw", 0.0005), ("boss_composed", 0.001)] {
        let preset = &config.presets[id];
        assert_eq!(state(mode, true, Some((OverlayPriority::Boss, &preset.pack))).modifiers.gravity, expected);
    }
    let wire: Value = serde_json::from_str(&output.presets).unwrap();
    assert!(wire["presets"]["boss_composed"].get("include").is_none());

    // The additional grant need not contribute gravity to trigger v1 composition.
    let source = fixture(
        main,
        [json!({
            "abilities":{"boss_evolution":true},
            "skill_pick":{"pool":["fast","other"],"offer_count":2}
        })],
    );
    let MigrateError::NumericStacking(warning) = migrate(&source).unwrap_err() else {
        panic!("expected a standalone boss clamp conflict");
    };
    assert_eq!(warning.stat, "gravity");
    assert_eq!(
        warning.reason,
        "standalone boss multiplier outside the v1 clamp coexists with another grant"
    );
    let input = MigrateInput {
        main_path: "boss.jsonc",
        main_source: &source,
        modes: Vec::new(),
        i18n: None,
    };
    let accepted = migrate_v1_set(
        &input,
        &MigrateOptions {
            allow_v2_numeric_stacking: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(accepted.warnings, [warning]);
    let config = accepted.parse().unwrap();
    let mut stack = OverlayStack::default();
    stack.push(OverlayPriority::DefaultsBase, &config.modes[0].defaults_base);
    stack.push(OverlayPriority::ModeBase, &config.modes[0].base);
    stack.push(OverlayPriority::Boss, &config.presets["boss_raw"].pack);
    stack.push(OverlayPriority::SkillPick, &config.presets["fast"].pack);
    let stats = stack.resolve(&mut StdRng::seed_from_u64(7)).modifiers;
    assert_eq!((stats.gravity, stats.speed), (0.0005, 2.0));
}

#[test]
fn legacy_solo_big_head_does_not_clamp_a_standalone_boss_multiplier() {
    let source = fixture(
        json!({
            "boss_abilities":{"raw":{"gravity":0.0005}},
            "mutator_pools":{"heads":["big_head"]}
        }),
        [json!({
            "abilities":{"boss_evolution":true},
            "mutators":{"solo":{"pool":"heads","chance":1.0}}
        })],
    );
    let output = migrate(&source).unwrap();
    assert!(output.warnings.is_empty());
    let config = output.parse().unwrap();
    let mode = &config.modes[0];
    let [solo] = &mode.grants[..] else {
        panic!("expected the legacy solo mutator grant")
    };
    assert_eq!(solo.select, GrantSelect::PerDrawnEntry { count: 1, chance: 1.0 });
    let [head] = &referenced_presets(&config, &solo.payload.self_pool)[..] else {
        panic!("expected one solo preset")
    };
    let mut stack = OverlayStack::default();
    stack.push(OverlayPriority::DefaultsBase, &mode.defaults_base);
    stack.push(OverlayPriority::ModeBase, &mode.base);
    stack.push(OverlayPriority::Boss, &config.presets["boss_raw"].pack);
    stack.push(OverlayPriority::SoloMutator, &head.pack);
    let stats = stack.resolve(&mut StdRng::seed_from_u64(7)).modifiers;
    assert_eq!(stats.gravity, 0.0005);
    assert_eq!(stats.head_scale, Some(1.5));
}

#[test]
fn standalone_boss_damage_outside_the_v2_wire_range_is_not_silently_clamped() {
    let source = fixture(
        json!({"boss_abilities":{"raw":{"damage_multiplier":1e35}}}),
        [json!({"abilities":{"boss_evolution":true}})],
    );
    assert!(Config::parse(&source).is_ok());
    let MigrateError::InvalidV2(reason) = migrate(&source).unwrap_err() else {
        panic!("expected v2 range validation");
    };
    assert!(reason.contains("boss_raw") && reason.contains("damage_multiplier"), "{reason}");
}
