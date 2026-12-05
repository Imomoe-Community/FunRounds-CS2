// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;

use rand::{RngExt, SeedableRng, rngs::StdRng};
use serde_json::{Value, json};

const MINIMAL: &str = include_str!("../../../../tests/fixtures/configs/minimal.jsonc");

#[test]
fn big_head_target_is_one_inheritable_choice() {
    use crate::BigHeadTarget::{All, Solo};
    let config = Config::parse(
        r#"{
        "defaults":{"abilities":{"big_head":{"chance":0.5,"target":{"kind":"solo","scale":1.5}}}},
        "modes":[
            {"id":"solo","enabled":true,"name":"Solo","description":"C"},
            {"id":"all","enabled":true,"name":"All","description":"C","abilities":{"big_head":{"target":{"kind":"all"}}}},
            {"id":"off","enabled":true,"name":"Off","description":"C","abilities":{"big_head":false}}
        ]
    }"#,
    )
    .unwrap();
    assert_eq!(config.modes[0].big_head.unwrap().target, Solo { scale: 1.5 });
    assert_eq!(config.modes[1].big_head.unwrap().target, All {});
    assert_eq!(config.modes[1].big_head.unwrap().chance, 0.5);
    assert!(config.modes[2].big_head.is_none());

    let field = "/modes/0/abilities/big_head";
    for invalid in [
        json!(null),
        json!({"kind":"solo"}),
        json!({"kind":"solo","scale":0}),
        json!({"kind":"all","scale":2}),
    ] {
        assert!(Config::parse(&setting(MINIMAL, field, json!({"target":invalid}))).is_err(), "{invalid}");
    }
    let error = Config::parse(&setting(
        MINIMAL,
        "/warmup/abilities/big_head",
        json!({"target":{"kind":"solo","scale":1.5}}),
    ))
    .unwrap_err();
    assert!(error.contains("warmup: big_head solo target"), "{error}");
}

#[test]
fn carrier_chicken_opts_in_on_native_bombs_only() {
    let field = "/modes/0/rules/bomb";
    for policy in [json!("blast"), json!("drop_instant_defuse"), json!({"blast":3,"drop_instant_defuse":2})] {
        let bomb = json!({"kind":"native","carrier_chicken":{"on_carrier_death":policy}});
        assert!(
            Config::parse(&setting(MINIMAL, field, bomb)).unwrap().modes[0]
                .bomb
                .as_ref()
                .unwrap()
                .carrier_chicken
                .is_some()
        );
    }
    for bad in [
        json!({"kind":"carry","carrier_chicken":{"on_carrier_death":"blast"}}),
        json!({"carrier_chicken":{"on_carrier_death":{"blast":0,"drop_instant_defuse":0}}}),
    ] {
        assert!(Config::parse(&setting(MINIMAL, field, bad)).is_err());
    }
    let defaults = setting(MINIMAL, "/defaults/rules/bomb", json!({"carrier_chicken":{"on_carrier_death":"blast"}}));
    assert!(
        Config::parse(&setting(&defaults, field, json!({"carrier_chicken":false}))).unwrap().modes[0]
            .bomb
            .as_ref()
            .unwrap()
            .carrier_chicken
            .is_none()
    );
}

#[test]
fn knife_fan_must_be_enabled_independently_and_is_configurable() {
    let fan = "/modes/0/abilities/knife_fan";
    let knife = setting(MINIMAL, "/modes/0/loadout/give_knife", json!("all"));
    let ordinary = setting(&knife, "/modes/0/abilities/throwing_knives", json!(true));
    assert!(Config::parse(&ordinary).unwrap().modes[0].knife_fan.is_none());
    let object = json!({"knives": 4, "cooldown_seconds": 1.0});
    let fan_only = Config::parse(&setting(&knife, fan, object.clone())).unwrap();
    assert!(!fan_only.modes[0].throwing_knives);
    assert_eq!(fan_only.modes[0].knife_fan.unwrap().knives, 4);
    let configured = Config::parse(&setting(&ordinary, fan, object.clone())).unwrap();
    assert_eq!(
        configured.modes[0].knife_fan,
        Some(KnifeFan {
            knives: 4,
            cooldown_seconds: 1.0
        })
    );
    let inherited = setting(&ordinary, "/defaults/abilities/knife_fan", object);
    assert!(
        Config::parse(&setting(&inherited, fan, json!(false))).unwrap().modes[0]
            .knife_fan
            .is_none()
    );
    for bad in [json!({"knives":0, "cooldown_seconds": 1}), json!({"knives":4, "cooldown_seconds": -1})] {
        assert!(Config::parse(&setting(&ordinary, fan, bad)).is_err());
    }
}

#[test]
fn helmet_headshot_block_uses_whole_percent_and_can_override_defaults_with_zero() {
    let field = "combat/helmet_headshot_block_percent";
    let defaults = format!("/defaults/{field}");
    let mode = format!("/modes/0/{field}");
    let min = Config::parse(MINIMAL).unwrap();
    assert_eq!(min.modes[0].helmet_headshot_block_percent, 0);
    let inherited = setting(MINIMAL, &defaults, json!(100));
    let full = Config::parse(&inherited).unwrap();
    assert_eq!(full.modes[0].helmet_headshot_block_percent, 100);
    let off = Config::parse(&setting(&inherited, &mode, json!(0))).unwrap();
    let mut rng = StdRng::seed_from_u64(7);
    assert!(full.modes[0].roll_helmet_headshot_block(&mut rng));
    assert!(!off.modes[0].roll_helmet_headshot_block(&mut rng));
    for path in [defaults, mode] {
        assert!(Config::parse(&setting(MINIMAL, &path, json!(101))).is_err());
    }
}

#[test]
fn night_vision_keeps_defaults_and_accepts_only_false_or_valid_settings() {
    assert_eq!(Config::parse(MINIMAL).unwrap().night_vision, Some(NightVisionSettings::default()));
    assert_eq!(
        Config::parse(&setting(MINIMAL, "/night_vision", json!(false))).unwrap().night_vision,
        None
    );
    let settings = Config::parse(&setting(
        MINIMAL,
        "/night_vision",
        json!({
            "exposure_min": 0.5, "exposure_max": 2.0, "fade_seconds": 1.0, "cooldown_seconds": 3.0,
            "cue_on": "test.on", "cue_off": null
        }),
    ))
    .unwrap()
    .night_vision
    .unwrap();
    assert_eq!(settings.exposure_min, 0.5);
    assert_eq!(settings.exposure_max, 2.0);
    assert_eq!(settings.fade_seconds, 1.0);
    assert_eq!(settings.cooldown_seconds, 3.0);
    assert_eq!(settings.cue_on.as_deref(), Some("test.on"));
    assert!(settings.cue_off.is_none());
    for invalid in [
        json!(true),
        json!(null),
        json!({"exposure_min":1.6}),
        json!({"exposure_max":0.49}),
        json!({"fade_seconds":1.01}),
        json!({"cooldown_seconds":3.000000001}),
        json!({"cue_off":" "}),
        json!({"exposure_max":"2.0"}),
        json!({"unexpected":1}),
    ] {
        assert!(Config::parse(&setting(MINIMAL, "/night_vision", invalid.clone())).is_err(), "{invalid}");
    }
}

#[test]
fn world_scale_resolves_each_leaf_and_keeps_warmup_independent() {
    let source = setting(
        MINIMAL,
        "/defaults/visual/world_scale",
        json!({
            "dropped_weapon":{"min":0.5,"max":1.2}, "planted_c4":false,"c4_chicken":3.0
        }),
    );
    let source = setting(
        &source,
        "/modes/0/visual/world_scale",
        json!({
            "planted_c4":"legacy", "c4_chicken":null
        }),
    );
    let source = setting(&source, "/warmup", json!({"visual":{"world_scale":{"dropped_weapon":false}}}));
    let config = Config::parse(&source).unwrap();
    assert_eq!(
        config.modes[0].world_scale,
        WorldScale {
            dropped_weapon: WorldScalePolicy::Range { min: 0.5, max: 1.2 },
            planted_c4: WorldScalePolicy::Legacy,
            c4_chicken: WorldScalePolicy::Disabled,
        }
    );
    assert_eq!(
        config.warmup.unwrap().mode.world_scale,
        WorldScale {
            dropped_weapon: WorldScalePolicy::Disabled,
            ..WorldScale::default()
        }
    );
    assert_eq!(Config::parse(MINIMAL).unwrap().modes[0].world_scale, WorldScale::default());
    let mut rng = StdRng::seed_from_u64(1);
    assert_eq!(WorldScalePolicy::Range { min: 15.0, max: 15.0 }.sample(&mut rng), Some(15.0));
    assert_eq!(WorldScalePolicy::Disabled.sample(&mut rng), None);
}

#[test]
fn world_scale_rejects_invalid_ranges_and_container_clears() {
    let field = "/modes/0/visual/world_scale";
    for invalid in [
        json!(true),
        json!("[0.5,1.0]"),
        json!("1.5"),
        json!(15.00000001),
        json!(0.49),
        json!({"min":2.0}),
        json!({"min":2.0,"max":1.0}),
        json!({"min":1.0,"max":1.5,"extra":true}),
    ] {
        assert!(
            Config::parse(&setting(MINIMAL, field, json!({"dropped_weapon":invalid.clone()}))).is_err(),
            "{invalid}"
        );
    }
    for invalid in [json!(false), json!(null), json!({"unknown":"legacy"})] {
        assert!(Config::parse(&setting(MINIMAL, field, invalid.clone())).is_err(), "{invalid}");
    }
    let wrong_defaults = setting(MINIMAL, "/defaults/visual/world_scale", json!({"planted_c4":true}));
    let overridden = setting(&wrong_defaults, field, json!({"planted_c4":false}));
    assert!(Config::parse(&overridden).is_err());
}

#[test]
fn round_bgm_cue_inherits_can_be_cleared_and_rejects_tactical_cues() {
    let defaults = ModeSettings {
        round_bgm_cue: Some(OptionalOverride::Value("funrounds.flavor.knife_round_start".into())),
        ..ModeSettings::default()
    };
    let mode = || ModeSettings {
        id: Some("knife".into()),
        enabled: Some(true),
        name: Some("Knife".into()),
        description: Some("Knife mode".into()),
        ..ModeSettings::default()
    };
    assert_eq!(
        mode().into_mode(&defaults, &BTreeMap::new()).unwrap().round_bgm_cue.as_deref(),
        Some("funrounds.flavor.knife_round_start")
    );
    assert!(
        ModeSettings {
            round_bgm_cue: Some(OptionalOverride::Clear(false)),
            ..mode()
        }
        .into_mode(&defaults, &BTreeMap::new())
        .unwrap()
        .round_bgm_cue
        .is_none()
    );
    assert!(
        ModeSettings {
            round_bgm_cue: Some(OptionalOverride::Value("funrounds.tactical.ghost_breath".into())),
            ..mode()
        }
        .into_mode(&defaults, &BTreeMap::new())
        .is_err()
    );
}

#[test]
fn composed_abilities_merge_fields_clear_with_false_and_do_not_leak_into_warmup() {
    let source = r#"{
    "defaults": {
        "stats": {
            "healing_cap_base_multiple": 1.75
        },
        "abilities": {
            "regeneration": {
                "delay_seconds": 7.0,
                "interval_seconds": 2.0,
                "heal": 4
            },
            "chicken_aura": {
                "radius": 240.0,
                "interval_seconds": 3.0,
                "heal": 6
            },
            "big_head": {
                "chance": 0.25,
                "min_scale": 0.75,
                "max_scale": 1.5
            },
            "dont_stop": {
                "minimum_horizontal_speed": 25.0,
                "grace_seconds": 2.0
            },
            "hot_floor": {
                "grounded_seconds": 3.0,
                "damage": 4
            },
            "weapon_on_fire": {
                "chance": 0.2,
                "switch_weight": 1,
                "drop_weight": 0
            },
            "long_flash": {
                "duration_multiplier": 2.0,
                "duration_cap_seconds": 8.0
            }
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "regeneration": {
                    "heal": 5
                },
                "big_head": {
                    "max_scale": 1.75
                },
                "dont_stop": {
                    "grace_seconds": 2.5
                },
                "hot_floor": {
                    "burn_duration_seconds": 6.0
                },
                "weapon_on_fire": {
                    "chance": 0.3
                },
                "long_flash": {
                    "duration_multiplier": 2.5
                }
            }
        },
        {
            "id": "clear",
            "enabled": true,
            "name": "Clear",
            "description": "Clear inherited abilities",
            "abilities": {
                "regeneration": false,
                "chicken_aura": false,
                "big_head": false,
                "dont_stop": false,
                "hot_floor": false,
                "weapon_on_fire": false,
                "long_flash": false
            }
        }
    ],
    "warmup": {
        "enabled": true
    }
}"#;
    let config = Config::parse(source).unwrap();
    let inherited = &config.modes[0];
    assert_eq!(inherited.healing_cap_base_multiple, 1.75);
    assert_eq!(
        inherited.regeneration,
        Some(RegenerationSettings {
            delay_seconds: 7.0,
            interval_seconds: 2.0,
            heal: HealingAmount::Fixed(5)
        })
    );
    assert_eq!(
        inherited.chicken_aura,
        Some(ChickenAuraSettings {
            radius: 240.0,
            interval_seconds: 3.0,
            heal: HealingAmount::Fixed(6)
        })
    );
    assert_eq!(
        inherited.big_head,
        Some(BigHeadSettings {
            chance: 0.25,
            min_scale: 0.75,
            max_scale: 1.75,
            target: crate::BigHeadTarget::All {},
        })
    );
    assert_eq!(
        inherited.dont_stop,
        Some(DontStopSettings {
            minimum_horizontal_speed: 25.0,
            grace_seconds: 2.5,
            ..DontStopSettings::default()
        })
    );
    assert_eq!(
        inherited.hot_floor,
        Some(HotFloorSettings {
            grounded_seconds: 3.0,
            damage: 4,
            burn_duration_seconds: 6.0,
            ..HotFloorSettings::default()
        })
    );
    assert_eq!(
        inherited.weapon_on_fire,
        Some(WeaponOnFireSettings {
            chance: 0.3,
            switch_weight: 1,
            drop_weight: 0,
            ..WeaponOnFireSettings::default()
        })
    );
    assert_eq!(
        inherited.long_flash,
        Some(LongFlashSettings {
            duration_multiplier: 2.5,
            duration_cap_seconds: 8.0
        })
    );
    let cleared = &config.modes[1];
    assert_eq!(cleared.regeneration, None);
    assert_eq!(cleared.chicken_aura, None);
    assert_eq!(cleared.big_head, None);
    assert_eq!(cleared.dont_stop, None);
    assert_eq!(cleared.hot_floor, None);
    assert_eq!(cleared.weapon_on_fire, None);
    assert_eq!(cleared.long_flash, None);
    let warmup = &config.warmup.unwrap().mode;
    assert_eq!(warmup.regeneration, None);
    assert_eq!(warmup.chicken_aura, None);
    assert_eq!(warmup.big_head, None);
    assert_eq!(warmup.dont_stop, None);
    assert_eq!(warmup.hot_floor, None);
    assert_eq!(warmup.weapon_on_fire, None);
    assert_eq!(warmup.long_flash, None);
    assert_eq!(warmup.healing_cap_base_multiple, 1.0);
}

#[test]
fn regeneration_and_chicken_aura_allow_fixed_or_percentage_healing_over_defaults() {
    let percentage = r#"{
    "defaults": {
        "abilities": {
            "regeneration": {
                "heal": 4
            },
            "chicken_aura": {
                "heal": 6
            }
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "regeneration": {
                    "heal_percent": 5.0
                },
                "chicken_aura": {
                    "heal_percent": 20.0
                }
            }
        }
    ]
}"#;
    let config = Config::parse(percentage).unwrap();
    let mode = &config.modes[0];
    assert_eq!(mode.regeneration.unwrap().heal, HealingAmount::Percent(5.0));
    assert_eq!(mode.chicken_aura.unwrap().heal, HealingAmount::Percent(20.0));

    let fixed = r#"{
    "defaults": {
        "abilities": {
            "regeneration": {
                "heal_percent": 15.0
            },
            "chicken_aura": {
                "heal_percent": 25.0
            }
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "regeneration": {
                    "heal": 3
                },
                "chicken_aura": {
                    "heal": 7
                }
            }
        }
    ]
}"#;
    let config = Config::parse(fixed).unwrap();
    let mode = &config.modes[0];
    assert_eq!(mode.regeneration.unwrap().heal, HealingAmount::Fixed(3));
    assert_eq!(mode.chicken_aura.unwrap().heal, HealingAmount::Fixed(7));
}

#[test]
fn healing_amount_modes_reject_ambiguous_and_nonpositive_percentages() {
    for settings in [
        json!({"heal":2,"heal_percent":10.0}),
        json!({"heal_percent":0.0}),
        json!({"heal_percent":-1.0}),
        json!({"heal_percent":"nonfinite"}),
    ] {
        let source = setting(MINIMAL, "/modes/0/abilities/regeneration", settings.clone());
        assert!(Config::parse(&source).is_err(), "accepted invalid regeneration settings: {settings}");
    }
    for settings in [json!({"heal":2,"heal_percent":10.0}), json!({"heal_percent":0.0})] {
        let source = setting(MINIMAL, "/modes/0/abilities/chicken_aura", settings.clone());
        assert!(Config::parse(&source).is_err(), "accepted invalid chicken aura settings: {settings}");
    }
}

#[test]
fn explosive_bullets_damage_multiplier_and_friendly_fire_heal_merge_and_clear() {
    let source = r#"{
    "defaults": {
        "combat": {
            "damage": {"multiplier": 0.5}
        },
        "abilities": {
            "explosive_bullets": {
                "cooldown_seconds": 2.0,
                "damage": {
                    "min": 80,
                    "max": 120
                },
                "radius": 300
            },
            "friendly_fire_heal": {
                "kind": "damage_ratio",
                "ratio": 0.25
            }
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "explosive_bullets": {
                    "cooldown_seconds": 0.0
                },
                "friendly_fire_heal": {
                    "kind": "fixed",
                    "amount": 12
                }
            }
        },
        {
            "id": "inherit",
            "enabled": true,
            "name": "Inherit",
            "description": "Keep inherited ratio"
        },
        {
            "id": "clear",
            "enabled": true,
            "name": "Clear",
            "description": "Clear inherited D1/D2 fields",
            "combat": {
                "damage": {"multiplier": false}
            },
            "abilities": {
                "explosive_bullets": false,
                "friendly_fire_heal": false
            }
        }
    ]
}"#;
    let config = Config::parse(source).unwrap();
    let inherited = &config.modes[0];
    assert_eq!(inherited.damage.multiplier, 0.5);
    assert_eq!(
        inherited.explosive_bullets,
        Some(ExplosiveBulletsSettings {
            cooldown_seconds: 0.0,
            damage: AttributeValue::Range(AttributeRange { min: 80, max: 120 }),
            radius: AttributeValue::Fixed(300),
        })
    );
    assert_eq!(
        inherited.friendly_fire_heal,
        Some(FriendlyFireHealSettings {
            kind: FriendlyFireHealKind::Fixed { amount: 12 }
        })
    );
    assert_eq!(
        config.modes[1].friendly_fire_heal,
        Some(FriendlyFireHealSettings {
            kind: FriendlyFireHealKind::DamageRatio { ratio: 0.25 }
        })
    );
    let cleared = &config.modes[2];
    assert_eq!(cleared.damage.multiplier, 1.0);
    assert_eq!(cleared.explosive_bullets, None);
    assert_eq!(cleared.friendly_fire_heal, None);

    let defaults = Config::parse(MINIMAL).unwrap();
    let mode = &defaults.modes[0];
    assert_eq!(mode.damage.multiplier, 1.0);
    assert_eq!(mode.friendly_fire_heal, None);
    assert_eq!(mode.explosive_bullets, None);

    let fixed = Config::parse(
        r#"{
    "modes": [
        {
            "id": "fixed",
            "enabled": true,
            "name": "Fixed",
            "description": "Fixed damage and radius",
            "abilities": {
                "explosive_bullets": {
                    "damage": 100,
                    "radius": 320
                }
            }
        }
    ]
}"#,
    )
    .unwrap();
    assert_eq!(
        fixed.modes[0].explosive_bullets,
        Some(ExplosiveBulletsSettings {
            damage: AttributeValue::Fixed(100),
            radius: AttributeValue::Fixed(320),
            ..ExplosiveBulletsSettings::default()
        })
    );
}

#[test]
fn native_effect_settings_inherit_override_and_clear_independently() {
    let source = r#"{
    "defaults": {
        "combat": {
            "inferno_damage": 8192.0,
            "teamkill_limit": 3
        },
        "abilities": {
            "hegrenade_impulse": {
                "impulse": 240.0
            }
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "combat": {
                "inferno_damage": 0.0,
                "teamkill_limit": 1
            },
            "abilities": {
                "hegrenade_impulse": {
                    "impulse": 0.0
                }
            }
        },
        {
            "id": "inherit",
            "enabled": true,
            "name": "Inherit",
            "description": "Inherit native effects"
        },
        {
            "id": "clear",
            "enabled": true,
            "name": "Clear",
            "description": "Clear native effects",
            "combat": {
                "inferno_damage": false,
                "teamkill_limit": false
            },
            "abilities": {
                "hegrenade_impulse": false
            }
        }
    ]
}"#;
    let config = Config::parse(source).unwrap();
    assert_eq!(config.modes[0].inferno_damage, Some(0.0));
    assert_eq!(config.modes[0].teamkill_limit, Some(1));
    assert_eq!(config.modes[0].hegrenade_impulse, Some(HeGrenadeImpulseSettings { impulse: 0.0 }));
    assert_eq!(config.modes[1].inferno_damage, Some(8192.0));
    assert_eq!(config.modes[1].teamkill_limit, Some(3));
    assert_eq!(config.modes[1].hegrenade_impulse, Some(HeGrenadeImpulseSettings { impulse: 240.0 }));
    assert_eq!(config.modes[2].inferno_damage, None);
    assert_eq!(config.modes[2].teamkill_limit, None);
    assert_eq!(config.modes[2].hegrenade_impulse, None);

    let enabled_without_values = Config::parse(
        r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "hegrenade_impulse": {}
            }
        }
    ]
}"#,
    )
    .unwrap();
    assert_eq!(
        enabled_without_values.modes[0].hegrenade_impulse,
        Some(HeGrenadeImpulseSettings::default())
    );
}

#[test]
fn native_effect_settings_reject_invalid_values_and_true_clear_aliases() {
    for value in ["-1.0", "nan", "inf", "true"] {
        assert!(
            Config::parse(&format!(
                r#"{{
    "modes": [
        {{
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "combat": {{
                "inferno_damage": {value}
            }}
        }}
    ]
}}"#
            ))
            .is_err(),
            "accepted inferno_damage={value}"
        );
    }
    for value in ["0", "-1", "1.0", "true"] {
        assert!(
            Config::parse(&format!(
                r#"{{
    "modes": [
        {{
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "combat": {{
                "teamkill_limit": {value}
            }}
        }}
    ]
}}"#
            ))
            .is_err(),
            "accepted teamkill_limit={value}"
        );
    }
    for value in ["-1.0", "nan", "inf"] {
        assert!(
            Config::parse(&format!(
                r#"{{
    "modes": [
        {{
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {{
                "hegrenade_impulse": {{
                    "impulse": {value}
                }}
            }}
        }}
    ]
}}"#
            ))
            .is_err(),
            "accepted hegrenade_impulse impulse={value}"
        );
    }
    for path in [
        "/modes/0/combat/inferno_damage",
        "/modes/0/combat/teamkill_limit",
        "/modes/0/abilities/hegrenade_impulse",
    ] {
        assert!(Config::parse(&setting(MINIMAL, path, json!(true))).is_err(), "{path}");
    }
    assert!(
        Config::parse(
            r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "hegrenade_impulse": {
                    "impulse": 20.0,
                    "unknown": true
                }
            }
        }
    ]
}"#
        )
        .is_err()
    );
    let legacy = Config::parse(
        r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "he_shockwave": {
                "impulse": 3000.0
            }
        }
    ]
}"#,
    )
    .unwrap_err();
    assert!(legacy.contains("/he_shockwave"));

    for (path, invalid, valid) in [
        ("combat/inferno_damage", json!("nan"), json!(1.0)),
        ("combat/teamkill_limit", json!(0), json!(false)),
        ("abilities/hegrenade_impulse", json!({"impulse":"inf"}), json!(false)),
    ] {
        let base = setting(MINIMAL, &format!("/defaults/{path}"), invalid);
        let source = setting(&base, &format!("/modes/0/{path}"), valid);
        assert!(Config::parse(&source).is_err(), "invalid default at {path}");
    }
}

#[test]
fn friendly_fire_scale_preserves_finite_nonnegative_native_values() {
    for value in [0.0_f32, 0.65, 1.0, 2.0] {
        let config = Config::parse(&format!(
            r#"{{
    "modes": [
        {{
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "combat": {{
                "friendly_fire_scale": {value}
            }}
        }}
    ]
}}"#
        ))
        .unwrap();
        assert_eq!(config.modes[0].friendly_fire_scale, Some(value));
    }
    for value in ["-1.0", "nan", "inf", "-inf"] {
        assert!(
            Config::parse(&format!(
                r#"{{
    "modes": [
        {{
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "combat": {{
                "friendly_fire_scale": {value}
            }}
        }}
    ]
}}"#
            ))
            .is_err(),
            "accepted friendly_fire_scale={value}"
        );
    }
}

#[test]
fn friendly_fire_heal_requires_parameters_for_the_selected_kind() {
    for settings in [
        json!({"kind":"damage_ratio"}),
        json!({"kind":"fixed","ratio":0.25}),
        json!({"kind":"damage_ratio","amount":10,"ratio":0.25}),
        json!({"kind":"damage_ratio","ratio":0.0}),
        json!({"kind":"damage_ratio","ratio":-0.1}),
        json!({"kind":"damage_ratio","ratio":"nonfinite"}),
        json!({"kind":"fixed","amount":0}),
    ] {
        assert!(
            Config::parse(&setting(MINIMAL, "/modes/0/abilities/friendly_fire_heal", settings.clone())).is_err(),
            "accepted invalid friendly_fire_heal settings: {settings}"
        );
    }
    for settings in [
        json!({"cooldown_seconds":-1.0}),
        json!({"damage":0}),
        json!({"damage":{"min":8,"max":2}}),
        json!({"damage":65536}),
        json!({"radius":0}),
        json!({"radius":{"min":2,"max":65536}}),
    ] {
        assert!(
            Config::parse(&setting(MINIMAL, "/modes/0/abilities/explosive_bullets", settings.clone())).is_err(),
            "accepted invalid explosive_bullets settings: {settings}"
        );
    }
    for multiplier in ["nan", "inf", "true", "1e100"] {
        assert!(
            Config::parse(&format!(
                r#"{{
    "modes": [
        {{
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "combat": {{
                "damage": {{"multiplier": {multiplier}}}
            }}
        }}
    ]
}}"#
            ))
            .is_err()
        );
    }
}

#[test]
fn proximity_fuse_uses_defaults_replaces_grenade_lists_and_can_be_cleared() {
    let source = r#"{
    "defaults": {
        "abilities": {
            "proximity_fuse": {
                "radius": 128.0,
                "delay_seconds": 0.1,
                "grenades": [
                    "hegrenade",
                    "flashbang",
                    "smokegrenade"
                ]
            }
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "proximity_fuse": {
                    "grenades": [
                        "hegrenade"
                    ],
                    "delay_seconds": 0.0
                }
            }
        },
        {
            "id": "inherit",
            "enabled": true,
            "name": "Inherit",
            "description": "Inherit proximity fuse"
        },
        {
            "id": "clear",
            "enabled": true,
            "name": "Clear",
            "description": "Clear proximity fuse",
            "abilities": {
                "proximity_fuse": false
            }
        }
    ]
}"#;
    let config = Config::parse(source).unwrap();
    assert_eq!(
        config.modes[0].proximity_fuse,
        Some(ProximityFuseSettings {
            radius: 128.0,
            delay_seconds: 0.0,
            grenades: vec![GrenadeKind::He],
        })
    );
    assert_eq!(
        config.modes[1].proximity_fuse,
        Some(ProximityFuseSettings {
            radius: 128.0,
            delay_seconds: 0.1,
            grenades: vec![GrenadeKind::He, GrenadeKind::Flash, GrenadeKind::Smoke],
        })
    );
    assert_eq!(config.modes[2].proximity_fuse, None);

    let defaults = ProximityFuseSettings::default();
    assert_eq!(defaults.delay_seconds, 0.0, "omitted delay keeps immediate behavior");
    assert_eq!(
        defaults.grenades,
        [
            GrenadeKind::He,
            GrenadeKind::Flash,
            GrenadeKind::Smoke,
            GrenadeKind::Molotov,
            GrenadeKind::Incendiary
        ]
    );
}

#[test]
fn grenade_aliases_are_rejected_with_canonical_item_hints() {
    let proximity = r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "proximity_fuse": {
                    "grenades": [
                        "he"
                    ]
                }
            }
        }
    ]
}"#
    .to_string();
    let error = Config::parse(&proximity).unwrap_err();
    assert!(error.contains("canonical item ID 'hegrenade'"), "{error}");
    assert!(!error.contains("did not match any variant of untagged enum OptionalOverride"), "{error}");

    let replenishment = r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "loadout": {
                "replenish": [
                    "he"
                ]
            }
        }
    ]
}"#
    .to_string();
    let error = Config::parse(&replenishment).unwrap_err();
    assert!(error.contains("canonical item ID 'hegrenade'"), "{error}");

    let classname = r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "proximity_fuse": {
                    "grenades": [
                        "weapon_hegrenade"
                    ]
                }
            }
        }
    ]
}"#
    .to_string();
    let error = Config::parse(&classname).unwrap_err();
    assert!(
        error.contains("use canonical item ID 'hegrenade' without the 'weapon_' prefix"),
        "{error}"
    );
}

#[test]
fn movement_abilities_inherit_fields_use_defaults_and_can_be_disabled() {
    let source = r#"{
    "defaults": {
        "movement": {
            "wall_hang": true,
            "grapple": {
                "max_distance": 500.0,
                "max_speed": 600.0
            }
        },
        "abilities": {
            "grenade_guidance": {
                "range": 900.0,
                "max_speed": 700.0,
                "max_guidance_seconds": 6.0
            }
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "movement": {
                "grapple": {
                    "max_speed": 250.0
                }
            },
            "abilities": {
                "grenade_guidance": {
                    "turn_rate_degrees_per_second": 60.0,
                    "max_guidance_seconds": 3.5
                }
            }
        },
        {
            "id": "clear",
            "enabled": true,
            "name": "Clear movement",
            "description": "Clear movement abilities",
            "movement": {
                "wall_hang": false,
                "grapple": false
            },
            "abilities": {
                "grenade_guidance": false
            }
        },
        {
            "id": "defaults",
            "enabled": true,
            "name": "Movement defaults",
            "description": "Use ability defaults",
            "movement": {
                "grapple": {}
            },
            "abilities": {
                "grenade_guidance": {}
            }
        }
    ],
    "warmup": {
        "enabled": true
    }
}"#
    .to_string();
    let config = Config::parse(&source).unwrap();
    assert!(config.modes[0].wall_hang);
    assert_eq!(
        config.modes[0].grapple,
        Some(GrappleSettings {
            max_distance: 500.0,
            max_speed: 250.0,
            pull_gain: 6.0
        })
    );
    assert_eq!(
        config.modes[0].grenade_guidance,
        Some(GrenadeGuidanceSettings {
            grenades: GrenadeSet::HE,
            range: 900.0,
            turn_rate_degrees_per_second: 60.0,
            max_speed: 700.0,
            max_guidance_seconds: 3.5
        })
    );
    assert!(!config.modes[1].wall_hang);
    assert_eq!(config.modes[1].grapple, None);
    assert_eq!(config.modes[1].grenade_guidance, None);
    assert_eq!(
        config.modes[2].grapple,
        Some(GrappleSettings {
            max_distance: 500.0,
            max_speed: 600.0,
            pull_gain: 6.0
        })
    );
    let warmup = config.warmup.unwrap().mode;
    assert!(!warmup.wall_hang);
    assert_eq!(warmup.grapple, None);
    assert_eq!(warmup.grenade_guidance, None);

    let defaults_only = Config::parse(
        r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "grenade_guidance": {}
            }
        }
    ]
}"#,
    )
    .unwrap();
    assert_eq!(
        defaults_only.modes[0].grenade_guidance,
        Some(GrenadeGuidanceSettings {
            grenades: GrenadeSet::HE,
            range: 2400.0,
            turn_rate_degrees_per_second: 120.0,
            max_speed: 1200.0,
            max_guidance_seconds: 8.0,
        })
    );
    assert_eq!(
        config.modes[2].grenade_guidance,
        Some(GrenadeGuidanceSettings {
            grenades: GrenadeSet::HE,
            range: 900.0,
            turn_rate_degrees_per_second: 120.0,
            max_speed: 700.0,
            max_guidance_seconds: 6.0
        })
    );
}

#[test]
fn throwable_fuse_settings_preserve_legacy_he_default_and_allow_explicit_kinds() {
    let source = r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "grenade_guidance": {
                    "grenades": [
                        "smokegrenade",
                        "decoy",
                        "incgrenade"
                    ]
                },
                "random_grenade_fuse": {
                    "grenades": [
                        "flashbang",
                        "molotov"
                    ],
                    "short_seconds": [
                        0.6
                    ]
                }
            }
        }
    ]
}"#
    .to_string();
    let config = Config::parse(&source).unwrap();
    let mode = &config.modes[0];
    assert_eq!(
        mode.grenade_guidance.unwrap().grenades.iter().collect::<Vec<_>>(),
        [GrenadeKind::Smoke, GrenadeKind::Decoy, GrenadeKind::Incendiary]
    );
    assert_eq!(
        mode.random_grenade_fuse.as_ref().unwrap().grenades.iter().collect::<Vec<_>>(),
        [GrenadeKind::Flash, GrenadeKind::Molotov]
    );
    assert!(
        Config::parse(&setting(
            &source,
            "/modes/0/abilities/random_grenade_fuse/grenades",
            json!(["flashbang", "flashbang"])
        ))
        .is_err()
    );
    assert!(Config::parse(&setting(&source, "/modes/0/abilities/random_grenade_fuse/grenades", json!([]))).is_err());

    let legacy = Config::parse(
        r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "grenade_guidance": {},
                "random_grenade_fuse": {
                    "short_seconds": [
                        1
                    ]
                }
            }
        }
    ]
}"#,
    )
    .unwrap();
    assert_eq!(legacy.modes[0].grenade_guidance.unwrap().grenades, GrenadeSet::HE);
    assert_eq!(legacy.modes[0].random_grenade_fuse.as_ref().unwrap().grenades, GrenadeSet::HE);
}

#[test]
fn movement_ability_settings_reject_unknown_nonpositive_and_nonfinite_values() {
    for (section, settings) in [
        ("grapple", json!({"max_distance":0.0})),
        ("grapple", json!({"max_speed":-1.0})),
        ("grapple", json!({"pull_gain":"nonfinite"})),
        ("grapple", json!({"unexpected":1})),
        ("grenade_guidance", json!({"range":0.0})),
        ("grenade_guidance", json!({"turn_rate_degrees_per_second":"nonfinite"})),
        ("grenade_guidance", json!({"max_speed":-1.0})),
        ("grenade_guidance", json!({"max_guidance_seconds":0.0})),
        ("grenade_guidance", json!({"max_guidance_seconds":-1.0})),
        ("grenade_guidance", json!({"max_guidance_seconds":"nonfinite"})),
        ("grenade_guidance", json!({"max_guidance_seconds":"nonfinite"})),
        ("grenade_guidance", json!({"unexpected":1})),
    ] {
        assert!(
            Config::parse(&setting(
                MINIMAL,
                &format!(
                    "{}/{section}",
                    if section == "grapple" {
                        "/modes/0/movement"
                    } else {
                        "/modes/0/abilities"
                    }
                ),
                settings.clone()
            ))
            .is_err(),
            "accepted invalid {section} settings: {settings}"
        );
    }
    for source in [
        r#"{
    "defaults": {
        "movement": {
            "grapple": {
                "max_speed": 0.0
            }
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "movement": {
                "grapple": false
            }
        }
    ]
}"#
        .to_string(),
        r#"{
    "defaults": {
        "abilities": {
            "grenade_guidance": {
                "range": "nonfinite"
            }
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "grenade_guidance": false
            }
        }
    ]
}"#
        .to_owned(),
        r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "movement": {
                "grapple": true
            }
        }
    ]
}"#
        .to_string(),
        r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "grenade_guidance": true
            }
        }
    ]
}"#
        .to_string(),
    ] {
        assert!(Config::parse(&source).is_err(), "accepted invalid defaults or clear alias: {source}");
    }
}

#[test]
fn proximity_fuse_rejects_empty_invalid_radius_and_unknown_types() {
    for settings in [
        json!({"radius":0.0}),
        json!({"radius":-1.0}),
        json!({"radius":"nonfinite"}),
        json!({"delay_seconds":-0.001}),
        json!({"delay_seconds":"nonfinite"}),
        json!({"delay_seconds":"nonfinite"}),
        json!({"grenades":[]}),
        json!({"grenades":["hegrenade","unknown"]}),
    ] {
        assert!(
            Config::parse(&setting(MINIMAL, "/modes/0/abilities/proximity_fuse", settings.clone())).is_err(),
            "accepted invalid proximity_fuse settings: {settings}"
        );
    }
    let decoy = Config::parse(&setting(MINIMAL, "/modes/0/abilities/proximity_fuse", json!({"grenades":["decoy"]}))).unwrap();
    assert_eq!(decoy.modes[0].proximity_fuse.as_ref().unwrap().grenades, [GrenadeKind::Decoy]);

    let invalid_default = r#"{
    "defaults": {
        "abilities": {
            "proximity_fuse": {
                "grenades": [
                    "unknown"
                ]
            }
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "proximity_fuse": false
            }
        }
    ]
}"#;
    assert!(
        Config::parse(invalid_default).is_err(),
        "a mode clear must not hide unsupported default grenade types"
    );
}

#[test]
fn composed_ability_settings_reject_invalid_values_and_unknown_fields() {
    for (table, patch) in [
        ("regeneration", json!({"delay_seconds":0.0})),
        ("chicken_aura", json!({"radius":-1.0})),
        ("dont_stop", json!({"damage":0})),
        ("hot_floor", json!({"ignite_after_seconds":0.0})),
        ("on_fire", json!({"chance":1.1})),
        ("long_flash", json!({"duration_cap_seconds":-1.0})),
        ("big_head", json!({"min_scale":2.0,"max_scale":1.0})),
        ("big_head", json!({"chance":-0.01})),
        ("big_head", json!({"chance":1.01})),
        ("big_head", json!({"chance":null})),
    ] {
        assert!(
            Config::parse(&setting(
                MINIMAL,
                &format!("{}/{table}", if table == "grapple" { "/modes/0/movement" } else { "/modes/0/abilities" }),
                patch.clone()
            ))
            .is_err(),
            "{table}: {patch}"
        );
    }
    assert!(
        Config::parse(
            r#"{
    "defaults": {
        "stats": {
            "healing_cap_base_multiple": 0.0
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        }
    ]
}"#
        )
        .is_err()
    );
    assert!(
        Config::parse(
            r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "regeneration": {
                    "unknown": 1
                }
            }
        }
    ]
}"#
        )
        .is_err()
    );
    assert!(
        Config::parse(
            r#"{
    "defaults": {
        "abilities": {
            "regeneration": true
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        }
    ]
}"#
        )
        .is_err()
    );
}

#[test]
fn ground_reverse_is_composable_inherited_and_requires_a_zero_global_acceleration() {
    let inherited = setting(MINIMAL, "/defaults/movement/ground_reverse", json!(5.5));
    assert_eq!(Config::parse(&inherited).unwrap().modes[0].ground_reverse, Some(5.5));
    assert_eq!(
        Config::parse(&setting(&inherited, "/modes/0/movement/ground_reverse", json!(false)))
            .unwrap()
            .modes[0]
            .ground_reverse,
        None
    );
    for movement in [
        json!({"ground_reverse":10.0}),
        json!({"ground_reverse":10.0,"ground_acceleration":0.0}),
        json!({"ground_reverse":10.0,"ground_acceleration":false}),
    ] {
        let mode = Config::parse(&setting(MINIMAL, "/modes/0/movement", movement)).unwrap().modes.remove(0);
        assert_eq!(mode.ground_reverse, Some(10.0));
    }
    for value in [json!(0), json!(-5.5), json!("nan"), json!("inf"), json!("-inf"), json!(true)] {
        assert!(Config::parse(&setting(MINIMAL, "/modes/0/movement/ground_reverse", value)).is_err());
    }
    let reversed = setting(MINIMAL, "/modes/0/movement/ground_reverse", json!(5.5));
    assert!(Config::parse(&setting(&reversed, "/modes/0/movement/ground_acceleration", json!(5.5))).is_err());
    let conflict = setting(&reversed, "/defaults/movement/ground_acceleration", json!(5.5));
    assert!(Config::parse(&conflict).is_err());
    assert!(Config::parse(&setting(&conflict, "/modes/0/movement/ground_acceleration", json!(false))).is_ok());
}

#[test]
fn player_ground_as_world_is_opt_in_and_can_clear_inheritance() {
    let absent = Config::parse(MINIMAL).unwrap();
    assert!(!absent.modes[0].player_ground_as_world);
    let source = r#"{
    "defaults": {
        "movement": {
            "player_ground_as_world": true
        }
    },
    "warmup": {
        "enabled": true
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        },
        {
            "id": "plain",
            "enabled": true,
            "name": "Plain",
            "description": "Keep player ground",
            "movement": {
                "player_ground_as_world": false
            }
        }
    ]
}"#;
    let config = Config::parse(source).unwrap();
    assert!(config.modes[0].player_ground_as_world);
    assert!(!config.modes[1].player_ground_as_world);
    assert!(!config.warmup.unwrap().mode.player_ground_as_world);
    assert!(Capabilities::default().missing_for(&config.modes[0]).contains(&"player_ground_as_world"));
    assert!(!Capabilities::default().missing_for(&config.modes[1]).contains(&"player_ground_as_world"));
}

#[test]
fn dropped_grenade_shot_setting_is_optional_and_mode_false_overrides_default_true() {
    let inherited = Config::parse(
        r#"{
    "defaults": {
        "combat": {
            "shoot_dropped_grenades": true
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        }
    ]
}"#,
    )
    .unwrap();
    assert_eq!(inherited.modes[0].shoot_dropped_grenades, Some(true));

    let disabled = Config::parse(
        r#"{
    "defaults": {
        "combat": {
            "shoot_dropped_grenades": true
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "combat": {
                "shoot_dropped_grenades": false
            }
        }
    ]
}"#,
    )
    .unwrap();
    assert_eq!(disabled.modes[0].shoot_dropped_grenades, Some(false));

    let omitted = Config::parse(MINIMAL).unwrap();
    assert_eq!(omitted.modes[0].shoot_dropped_grenades, None);
}

#[test]
fn ghost_settings_inherit_fieldwise_can_be_cleared_and_conflict_with_translucent() {
    let source = r#"{
    "defaults": {
        "visual": {
            "ghost": {
                "crouch_alpha": 0,
                "slow_walk_alpha": 13,
                "normal_alpha": 127,
                "breath_interval": 8.0,
                "speed_multiplier": 1.1
            }
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "visual": {
                "ghost": {
                    "breath_distance": 500.0
                }
            }
        }
    ]
}"#;
    let config = Config::parse(source).unwrap();
    let ghost = config.modes[0].ghost.unwrap();
    assert_eq!(ghost.team, TeamFilter::Terrorists);
    assert_eq!(ghost.crouch_alpha, 0);
    assert_eq!(ghost.slow_walk_alpha, 13);
    assert_eq!(ghost.normal_alpha, 127);
    assert_eq!(ghost.breath_interval, 8.0);
    assert_eq!(ghost.speed_multiplier, 1.1);
    assert_eq!(ghost.breath_distance, 500.0);

    let team_override = Config::parse(
        r#"{
    "defaults": {
        "visual": {
            "ghost": {
                "team": "all"
            }
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "visual": {
                "ghost": {
                    "team": "counter_terrorists"
                }
            }
        }
    ]
}"#,
    )
    .unwrap();
    assert_eq!(team_override.modes[0].ghost.unwrap().team, TeamFilter::CounterTerrorists);
    assert!(TeamFilter::All.matches(2) && TeamFilter::All.matches(3));
    assert!(TeamFilter::CounterTerrorists.matches(3) && !TeamFilter::CounterTerrorists.matches(2));

    let mut rows: Value = serde_json::from_str(source).unwrap();
    rows["modes"].as_array_mut().unwrap().push(json!({
        "id":"clear","enabled":true,"name":"Clear ghost","description":"Clear ghost","visual":{"ghost":false}
    }));
    let cleared_source = rows.to_string();
    let cleared = Config::parse(&cleared_source).unwrap();
    assert_eq!(cleared.modes[1].ghost, None);

    let conflict = r#"{
    "defaults": {
        "visual": {
            "ghost": {
                "crouch_alpha": 0
            }
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        },
        {
            "id": "conflict",
            "enabled": true,
            "name": "Conflict",
            "description": "Conflicting effects",
            "visual": {
                "translucent": true
            }
        }
    ]
}"#;
    assert!(Config::parse(conflict).is_err());
}

#[test]
fn ghost_speed_limits_are_validated_after_fieldwise_merge_or_clear() {
    let merged = Config::parse(
        r#"{
    "defaults": {
        "visual": {
            "ghost": {
                "speed_reveal_start": 200.0
            }
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "visual": {
                "ghost": {
                    "speed_reveal_full": 300.0
                }
            }
        }
    ]
}"#,
    )
    .unwrap();
    let ghost = merged.modes[0].ghost.unwrap();
    assert_eq!(ghost.speed_reveal_start, 200.0);
    assert_eq!(ghost.speed_reveal_full, 300.0);

    let cleared = Config::parse(
        r#"{
    "defaults": {
        "visual": {
            "ghost": {
                "speed_reveal_start": 200.0
            }
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "visual": {
                "ghost": false
            }
        }
    ]
}"#,
    )
    .unwrap();
    assert_eq!(cleared.modes[0].ghost, None);

    for full in ["150.0", "200.0", "nan", "inf"] {
        assert!(
            Config::parse(&format!(
                r#"{{
    "defaults": {{
        "visual": {{
            "ghost": {{
                "speed_reveal_start": 200.0
            }}
        }}
    }},
    "modes": [
        {{
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "visual": {{
                "ghost": {{
                    "speed_reveal_full": {full}
                }}
            }}
        }}
    ]
}}"#
            ))
            .is_err()
        );
    }
}

#[test]
fn ghost_raw_input_errors_are_not_hidden_by_mode_overrides() {
    for patch in [
        json!({"speed_reveal_start":"fast"}),
        json!({"speed_reveal_start":true}),
        json!({"unknown":200.0}),
    ] {
        assert!(
            Config::parse(&setting(
                &setting(MINIMAL, "/defaults/visual/ghost", patch),
                "/modes/0/visual/ghost",
                json!(false)
            ))
            .is_err()
        );
    }
    assert!(
        Config::parse(
            r#"{
    "defaults": {
        "visual": {
            "ghost": true
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "visual": {
                "ghost": false
            }
        }
    ]
}"#
        )
        .is_err()
    );
}

#[test]
fn warmup_uses_its_own_safe_defaults_and_does_not_join_the_mode_pool() {
    let source = r#"{
    "defaults": {
        "abilities": {
            "suicide": true
        },
        "movement": {
            "time_scale": 3.0,
            "self_push": false
        },
        "rules": {
            "c4_count": 2
        },
        "loadout": {
            "fast_switch": false
        }
    },
    "warmup": {
        "loadout": {
            "weapons": [
                "ak47",
                "glock",
                "hegrenade"
            ]
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        }
    ]
}"#;
    let config = Config::parse(source).unwrap();
    assert_eq!(config.modes.len(), 1);
    assert_ne!(config.modes[0].id, "warmup");
    let warmup = config.warmup.as_ref().unwrap();
    assert!(warmup.enabled);
    assert_eq!(warmup.mode.health, AttributeValue::Fixed(100));
    assert_eq!(warmup.mode.armor, AttributeValue::Fixed(100));
    assert_eq!(warmup.mode.ammo, Ammo::Reserve);
    assert!(warmup.mode.fast_switch);
    assert_eq!(warmup.mode.self_push, SelfPush::Preference(true));
    assert_eq!(warmup.mode.respawn.unwrap().team, TeamFilter::All);
    assert_eq!(warmup.mode.respawn.unwrap().timing, RespawnTiming::Delay(1.0));
    assert_eq!(warmup.mode.clear_weapons, TeamFilter::All);
    assert_eq!(warmup.mode.give_weapons, TeamFilter::All);
    assert_eq!(warmup.mode.give_knife.recipients(), TeamFilter::All);
    assert!(!warmup.mode.suicide);
    assert!(!warmup.mode.spawn_protection);
    assert!(!warmup.mode.kill_protection);
    assert_eq!(warmup.mode.time_scale, None);
    assert_eq!(warmup.mode.c4_count, None);
    assert_eq!(warmup.mode.round_respawn, RoundRespawn::Disabled);

    let mut rng = StdRng::seed_from_u64(41);
    let equipment = warmup.mode.select_equipment(&mut rng);
    assert_eq!(equipment, ["ak47", "glock", "hegrenade"]);
}

#[test]
fn warmup_accepts_mode_capabilities_and_validates_them_like_modes() {
    let source = r#"{
    "warmup": {
        "loadout": {
            "weapons": [
                "ak47",
                "glock"
            ],
            "kill_loadout": {},
            "ammo": "clip",
            "give_knife": "none"
        },
        "stats": {
            "armor": {
                "min": 25,
                "max": 75
            }
        },
        "abilities": {
            "suicide": true
        },
        "movement": {
            "bunnyhop": true
        },
        "combat": {
            "recoil": {
                "no_spread": true,
                "impulse_scale": 0.0
            }
        },
        "rules": {
            "random_spawn": "all"
        },
        "visual": {
            "ghost": {
                "team": "counter_terrorists"
            }
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        }
    ]
}"#;
    let config = Config::parse(source).unwrap();
    let mode = &config.warmup.unwrap().mode;
    assert!(mode.suicide && mode.recoil_impulse == Some(0.0) && mode.kill_loadout.is_some());
    assert_eq!(mode.bunnyhop, Some(true));
    assert_eq!(mode.no_spread, Some(true));
    assert_eq!(mode.random_spawn, Some(TeamFilter::All));
    assert_eq!(mode.ammo, Ammo::Clip);
    assert_eq!(mode.give_knife.recipients(), TeamFilter::None);
    assert_eq!(mode.ghost.unwrap().team, TeamFilter::CounterTerrorists);
    for mut warmup in [
        json!({"stats":{"health":0}}),
        json!({"stats":{"health": crate::MAX_SETTLED_HEALTH + 1}}),
        json!({"stats":{"armor": crate::MAX_NATIVE_ARMOR + 1}}),
        json!({"loadout":{"weapons":["shield"]}}),
        json!({"rules":{"respawn":{"delay_seconds":"nonfinite"}}}),
        json!({"rules":{"respawn":{"delay_seconds":-1.0}}}),
        json!({"movement":{"speed":-1.0}}),
        json!({"movement":{"friction":-1.0}}),
        json!({"combat":{"recoil":{"view_scale":-1.0}}}),
        json!({"unknown_effect":true}),
        json!({"loadout":{"kill_loadout":{}}}),
        json!({"visual":{"ghost":true}}),
        json!({"visual":{"translucent":true},"warmup":{"ghost":{"speed_reveal_start":200.0,"speed_reveal_full":100.0}}}),
        json!({"visual":{"hide_radar":true}}),
        json!({"respawn_delay":2.0,"rules":{"respawn":false}}),
        json!({"rules":{"win_condition":"team_deathmatch"}}),
        json!({"rules":{"round_respawn":"all"}}),
        json!({"id":"custom"}),
        json!({"name":"Custom warmup"}),
    ] {
        warmup["enabled"] = json!(false);
        let source = setting(MINIMAL, "/warmup", warmup.clone());
        assert!(Config::parse(&source).is_err(), "accepted warmup: {warmup}");
    }
}

#[test]
fn warmup_composes_combat_abilities_without_inheriting_formal_defaults() {
    let source = setting(
        MINIMAL,
        "/warmup",
        json!({"abilities": {
            "weapon_charge": {},
            "grenade_launcher": {"shots_per_life": 3, "cooldown_seconds": 0, "payloads": [{"kind": "he", "weight": 1}]},
            "wood_build": {"placements_per_round": 5},
            "grenade_rain": {},
            "knife_bullet_parry": {"window_seconds": 0.2, "half_angle_degrees": 45}
        }}),
    );
    let config = Config::parse(&setting(&source, "/defaults/abilities/weapon_charge", json!({"hold_seconds": 1}))).unwrap();
    let mode = config.warmup.unwrap().mode;
    assert!(mode.fast_switch);
    assert_eq!(mode.weapon_charge.unwrap().hold_seconds, 0.5);
    assert_eq!(mode.grenade_launcher.unwrap().shots_per_life, 3);
    assert_eq!(mode.wood_build.unwrap().placements_per_round.get(), 5);
    assert_eq!(mode.grenade_rain, Some(GrenadeRainSettings::default()));
    assert_eq!(mode.knife_bullet_parry.unwrap().half_angle_degrees, 45.0);
    assert_eq!(config.modes[0].weapon_charge.as_ref().unwrap().hold_seconds, 1.0);
    assert!(config.modes[0].grenade_launcher.is_none());
    assert!(Config::parse(&setting(&source, "/warmup/abilities/weapon_charge/hold_seconds", json!(0))).is_err());
}

#[test]
fn grenade_launcher_accepts_charge_but_not_an_inspect_recipe() {
    let source = setting(
        MINIMAL,
        "/modes/0/abilities",
        json!({
            "grenade_launcher": {"shots_per_life": 1, "cooldown_seconds": 0, "payloads": [{"kind": "he", "weight": 1}]},
            "weapon_charge": {},
            "visual_invisibility": {"duration_seconds": 1}
        }),
    );
    let source = setting(
        &source,
        "/modes/0/recipes",
        json!({"cloak": [{
            "id": "cloak", "weight": 1, "steps": [{"ability": "visual_invisibility", "target": "self"}]
        }]}),
    );
    assert!(Config::parse(&source).is_ok());
    let conflict = setting(
        &source,
        "/modes/0/triggers/inspect",
        json!({
            "with": "knife", "recipe": "cloak", "cooldown_seconds": 0, "uses_per_life": null
        }),
    );
    assert!(Config::parse(&conflict).unwrap_err().contains("grenade_launcher and the Inspect trigger"));
}

#[test]
fn warmup_supports_partial_loadouts_and_explicit_respawn_overrides() {
    for warmup in [
        json!({}),
        json!({"loadout":{"weapons":["ak47"]}}),
        json!({"loadout":{"weapons":["glock","hegrenade"]}}),
    ] {
        assert!(Config::parse(&setting(MINIMAL, "/warmup", warmup)).is_ok());
    }
    let config = Config::parse(
        r#"{
    "warmup": {
        "rules": {
            "respawn": false
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        }
    ]
}"#,
    )
    .unwrap();
    assert_eq!(config.warmup.unwrap().mode.respawn, None);
    let config = Config::parse(
        r#"{
    "warmup": {
        "rules": {
            "respawn": {
                "team": "terrorists",
                "delay_seconds": 2.5
            }
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        }
    ]
}"#,
    )
    .unwrap();
    let respawn = config.warmup.unwrap().mode.respawn.unwrap();
    assert_eq!(respawn.team, TeamFilter::Terrorists);
    assert_eq!(respawn.timing, RespawnTiming::Delay(2.5));
    let config = Config::parse(
        r#"{
    "warmup": {
        "rules": {
            "respawn": {
                "delay_seconds": 2.0
            }
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        }
    ]
}"#,
    )
    .unwrap();
    assert_eq!(config.warmup.unwrap().mode.respawn.unwrap().timing, RespawnTiming::Delay(2.0));
    let disabled = Config::parse(
        r#"{
    "warmup": {
        "enabled": false
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        }
    ]
}"#,
    )
    .unwrap();
    assert!(!disabled.warmup.unwrap().enabled);
}

#[test]
fn chicken_pose_inherits_overrides_and_excludes_only_eating() {
    let source = r#"{
    "defaults": {
        "abilities": {
            "chicken_pose": true
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "chicken_eating": true
            }
        },
        {
            "id": "human",
            "enabled": true,
            "name": "Human",
            "description": "Not transformed",
            "abilities": {
                "chicken_pose": false
            }
        }
    ],
    "chicken": {
        "eating": {
            "enabled": true
        }
    }
}"#;
    let config = Config::parse(source).unwrap();
    let eating = config.chicken.unwrap().eating;
    let transformed = &config.modes[0];
    assert!(transformed.chicken_pose);
    assert!(transformed.ordinary_chickens);
    assert!(!transformed.allows_chicken_eating(eating));
    assert!(Capabilities::default().missing_for(transformed).contains(&"chicken_pose"));
    let human = &config.modes[1];
    assert!(human.allows_chicken_eating(eating));
    assert!(!Capabilities::default().missing_for(human).contains(&"chicken_pose"));
    assert!(!Config::parse(MINIMAL).unwrap().modes[0].chicken_pose);
}

#[test]
fn chicken_and_healthshot_config_merge_defaults_without_activating_chickens() {
    let omitted = Config::parse(MINIMAL).unwrap();
    assert_eq!(omitted.prices, CashPrices::default());
    assert!(omitted.chicken.is_none());
    assert_eq!(omitted.healthshot, None);
    assert!(omitted.modes[0].ordinary_chickens);
    assert_eq!(omitted.modes[0].chicken_eating, None);

    let source = r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "chicken_eating": false
            }
        }
    ],
    "prices": {
        "c4_cash": 12000,
        "healthshot_cash": 4500,
        "chicken_cash": 2
    },
    "chicken": {
        "spawn": {
            "minimum": 4
        },
        "eating": {
            "risk_per_undigested": 9,
            "damage": {
                "kind": "fixed",
                "amount": 17
            }
        },
        "kill_blast": {
            "damage": 600.0
        },
        "damage_chain": {
            "allow_fire": true,
            "allow_explosion": true,
            "allow_chicken_explosion": true
        }
    },
    "healthshot": {
        "heal_base_fraction": 0.75
    }
}"#
    .to_string();
    let config = Config::parse(&source).unwrap();
    let chicken = config.chicken.unwrap();
    assert_eq!(
        config.prices,
        CashPrices {
            c4_cash: 12000,
            healthshot_cash: 4500,
            chicken_cash: 2,
        }
    );
    assert_eq!(config.modes.len(), 1);
    assert!(config.modes[0].ordinary_chickens);
    assert_eq!(config.modes[0].chicken_eating, Some(false));
    assert!(!chicken.eating.enabled_for_mode(config.modes[0].chicken_eating));
    assert_eq!(chicken.spawn.per_player, 2);
    assert_eq!(chicken.spawn.minimum, 4);
    assert_eq!(chicken.eating.risk_per_undigested, 9);
    assert_eq!(chicken.eating.risk_offset, 0);
    assert_eq!(chicken.eating.damage, ChickenDamageRule::Fixed { amount: 17 });
    assert_eq!(chicken.kill_blast.damage, 600.0);
    assert_eq!(chicken.kill_blast.radius, 1000.0);
    assert_eq!(chicken.risk_blast.damage, 2000.0);
    assert_eq!(chicken.risk_blast.radius, 1000.0);
    assert!(chicken.damage_chain.allow_fire);
    assert!(chicken.damage_chain.allow_explosion);
    assert!(chicken.damage_chain.allow_chicken_explosion);
    assert!(!filters_chicken_damage_chain(chicken.damage_chain, ChickenDamageCause::Fire));
    assert!(!filters_chicken_damage_chain(chicken.damage_chain, ChickenDamageCause::Explosion));
    assert!(!filters_chicken_damage_chain(chicken.damage_chain, ChickenDamageCause::ChickenExplosion));
    let healthshot = config.healthshot.expect("explicit section opts in to the custom capability");
    assert_eq!(healthshot.heal_base_fraction, 0.75);
    assert_eq!(healthshot.cap_base_multiple, 3);

    let global_disabled = r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        }
    ],
    "chicken": {
        "eating": {
            "enabled": false
        }
    }
}"#
    .to_string();
    let config = Config::parse(&global_disabled).unwrap();
    assert!(!config.chicken.unwrap().eating.enabled_for_mode(Some(true)));

    let independent_bases = r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        }
    ],
    "chicken": {
        "eating": {
            "heal": {
                "basis": "base"
            },
            "damage": {
                "kind": "percent",
                "basis": "current",
                "min": 0.2,
                "max": 0.2
            }
        }
    }
}"#
    .to_string();
    let config = Config::parse(&independent_bases).unwrap();
    let chicken = config.chicken.unwrap();
    assert_eq!(chicken.eating.heal.basis, ChickenHealthBasis::Base);
    assert_eq!(
        chicken.eating.damage,
        ChickenDamageRule::Percent {
            basis: ChickenHealthBasis::Current,
            percent: ChickenPercentRange { min: 0.2, max: 0.2 },
        }
    );
}

#[test]
fn ordinary_chickens_inherit_default_true_and_mode_opt_out_is_independent_of_eating() {
    let legacy = Config::parse(MINIMAL).unwrap();
    assert!(legacy.chicken.is_none());
    assert!(legacy.modes[0].ordinary_chickens);

    let config = Config::parse(
        r#"{
    "chicken": {
        "eating": {
            "enabled": true
        }
    },
    "defaults": {
        "rules": {
            "ordinary_chickens": false
        }
    },
    "modes": [
        {
            "id": "inherit-off",
            "enabled": true,
            "name": "Inherit off",
            "description": "Inherits the defaults ordinary-chicken opt-out"
        },
        {
            "id": "explicit-on",
            "enabled": true,
            "name": "Explicit on",
            "description": "Enables ordinary chickens for this mode",
            "rules": {
                "ordinary_chickens": true
            },
            "abilities": {
                "chicken_eating": false
            }
        },
        {
            "id": "explicit-off",
            "enabled": true,
            "name": "Explicit off",
            "description": "Disables ordinary chickens for this mode",
            "rules": {
                "ordinary_chickens": false
            }
        }
    ]
}"#,
    )
    .unwrap();

    assert_eq!(
        config.modes.iter().map(|mode| mode.ordinary_chickens).collect::<Vec<_>>(),
        [false, true, false]
    );
    assert_eq!(config.modes[1].chicken_eating, Some(false));
    assert!(config.chicken.unwrap().eating.enabled);
}

#[test]
fn clip_ammo_applies_to_standard_primary_and_secondary_loadouts() {
    let config = Config::parse(
        r#"{
    "modes": [
        {
            "id": "clip-rifles",
            "enabled": true,
            "name": "Clip rifles",
            "description": "Clip ammo works with ordinary firearms",
            "loadout": {
                "weapons": [
                    "ak47",
                    "glock"
                ],
                "ammo": "clip"
            }
        }
    ]
}"#,
    )
    .unwrap();
    let mode = &config.modes[0];
    assert_eq!(mode.ammo, Ammo::Clip);
    assert!(mode.contains_candidate("ak47"));
    assert!(mode.contains_candidate("glock"));
}

#[test]
fn chicken_and_healthshot_configuration_reject_invalid_ranges_and_missing_fixed_amount() {
    for source in [
        r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        }
    ],
    "chicken": {
        "eating": {
            "heal": {
                "min": 2.0,
                "max": 1.0
            }
        }
    }
}"#
        .to_string(),
        r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        }
    ],
    "chicken": {
        "eating": {
            "digestion_seconds": 0.0
        }
    }
}"#
        .to_string(),
        r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        }
    ],
    "chicken": {
        "eating": {
            "damage": {
                "kind": "fixed"
            }
        }
    }
}"#
        .to_string(),
        r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        }
    ],
    "healthshot": {
        "heal_base_fraction": "nonfinite"
    }
}"#
        .to_string(),
        r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        }
    ],
    "healthshot": {
        "cap_base_multiple": 0
    }
}"#
        .to_string(),
    ] {
        assert!(Config::parse(&source).is_err(), "accepted invalid configuration: {source}");
    }
}

#[test]
fn cash_price_defaults_merge_partial_values_and_reject_negative_or_unknown_fields() {
    let config = Config::parse(
        r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        }
    ],
    "prices": {
        "healthshot_cash": 0
    }
}"#,
    )
    .unwrap();
    assert_eq!(config.healthshot, None);
    assert_eq!(
        config.prices,
        CashPrices {
            c4_cash: 10_000,
            healthshot_cash: 0,
            chicken_cash: 1,
        }
    );
    for prices in [json!({"c4_cash":-1}), json!({"unknown_cash":25})] {
        let source = setting(MINIMAL, "/prices", prices.clone());
        assert!(Config::parse(&source).is_err(), "accepted [prices]: {prices}");
    }
}

#[test]
fn time_and_ground_movement_inherit_and_clear() {
    let source = r#"{
    "defaults": {
        "movement": {
            "time_scale": 2.0,
            "ground_acceleration": 5.5
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        }
    ]
}"#;
    let mode = Config::parse(source).unwrap().modes.remove(0);
    assert_eq!(mode.time_scale, Some(2.0));
    assert_eq!(mode.ground_acceleration, Some(5.5));

    let cleared = Config::parse(&setting(
        source,
        "/modes/0/movement",
        json!({"time_scale":false,"ground_acceleration":false}),
    ))
    .unwrap()
    .modes
    .remove(0);
    assert_eq!(cleared.time_scale, None);
    assert_eq!(cleared.ground_acceleration, None);
    for (scale, acceleration) in [(0.85, 0.0), (1.0, 5.5), (2.0, 8.0)] {
        let mode = Config::parse(&format!(
            r#"{{
    "modes": [
        {{
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "movement": {{
                "time_scale": {scale},
                "ground_acceleration": {acceleration}
            }}
        }}
    ]
}}"#
        ))
        .unwrap()
        .modes
        .remove(0);
        assert_eq!(mode.time_scale, Some(scale));
        assert_eq!(mode.ground_acceleration, Some(acceleration));
    }
}

#[test]
fn spawn_and_kill_protection_inherit_and_override_independently() {
    let defaults = setting(MINIMAL, "/defaults/combat", json!({"spawn_protection":true,"kill_protection":false}));
    for (combat, expected) in [
        (json!({}), (true, false)),
        (json!({"spawn_protection":false}), (false, false)),
        (json!({"kill_protection":true}), (true, true)),
        (json!({"spawn_protection":false,"kill_protection":true}), (false, true)),
    ] {
        let mode = Config::parse(&setting(&defaults, "/modes/0/combat", combat)).unwrap().modes.remove(0);
        assert_eq!((mode.spawn_protection, mode.kill_protection), expected);
    }

    for path in ["/defaults/combat", "/modes/0/combat"] {
        let error = Config::parse(&setting(MINIMAL, path, json!({"combat_protection":true}))).unwrap_err();
        assert!(error.to_string().contains("unknown field `combat_protection`"), "{error}");
    }
}

#[test]
fn invalid_movement_values_and_legacy_aliases_are_rejected() {
    for (field, values) in [
        ("time_scale", &["0", "-1.0", "nan", "inf", "-inf", "true"][..]),
        ("ground_acceleration", &["-5.5", "nan", "inf", "-inf", "true"][..]),
        ("bounce", &["nan", "inf", "-inf", "true"][..]),
        ("hosttime", &["2.0"][..]),
        ("backwards", &["true"][..]),
    ] {
        for value in values {
            let typed = serde_json::from_str(value).unwrap_or_else(|_| json!(value));
            let path = format!("/modes/0/movement/{field}");
            assert!(Config::parse(&setting(MINIMAL, &path, typed)).is_err(), "{field}={value}");
        }
    }
    let inherited_negative = r#"{
    "defaults": {
        "movement": {
            "ground_acceleration": -5.5
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        }
    ]
}"#;
    assert!(
        Config::parse(inherited_negative)
            .unwrap_err()
            .contains("ground acceleration must be finite and non-negative")
    );
    let cleared_negative_default = r#"{
    "defaults": {
        "movement": {
            "ground_acceleration": -5.5
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "movement": {
                "ground_acceleration": false
            }
        }
    ]
}"#;
    assert_eq!(Config::parse(cleared_negative_default).unwrap().modes[0].ground_acceleration, None);
}

#[test]
fn view_punch_decay_accepts_finite_nonnegative_custom_values() {
    for value in [0.0_f32, 12.5, 9999999.0] {
        let config = Config::parse(&format!(
            r#"{{
    "modes": [
        {{
            "id": "custom-camera",
            "enabled": true,
            "name": "Custom camera",
            "description": "An administrator-defined mode",
            "loadout": {{
                "weapons": [
                    "ak47"
                ]
            }},
            "combat": {{
                "recoil": {{
                    "view_punch_decay": {value}
                }}
            }}
        }}
    ]
}}"#
        ))
        .unwrap();
        assert_eq!(config.modes[0].view_punch_decay, Some(value));
    }
    for value in ["-1.0", "nan", "inf"] {
        assert!(
            Config::parse(&format!(
                r#"{{
    "modes": [
        {{
            "id": "custom-camera",
            "enabled": true,
            "name": "Custom camera",
            "description": "An administrator-defined mode",
            "loadout": {{
                "weapons": [
                    "ak47"
                ]
            }},
            "combat": {{
                "recoil": {{
                    "view_punch_decay": {value}
                }}
            }}
        }}
    ]
}}"#
            ))
            .is_err()
        );
    }
}

#[test]
fn round_respawn_and_display_flags_preserve_legacy_and_optional_contracts() {
    let source = r#"{
    "defaults": {
        "rules": {
            "round_respawn": "all"
        },
        "visual": {
            "hide_hud": ["radar"],
            "hide_player_identification": false
        }
    },
    "modes": [
        {
            "id": "inherits",
            "enabled": true,
            "name": "Inherited settings",
            "description": "Synthetic optional settings"
        },
        {
            "id": "overrides",
            "enabled": true,
            "name": "Overrides",
            "description": "Per-mode overrides",
            "rules": {
                "round_respawn": "disabled"
            },
            "visual": {
                "hide_hud": [],
                "hide_player_identification": true
            }
        },
        {
            "id": "dead-only",
            "enabled": true,
            "name": "Dead respawn",
            "description": "Dead-only round respawn setting",
            "rules": {
                "round_respawn": "dead"
            }
        }
    ]
}"#;
    let config = Config::parse(source).unwrap();
    assert_eq!(config.modes[0].round_respawn, RoundRespawn::All);
    assert!(config.modes[0].hide_radar);
    assert_eq!(config.modes[0].hide_player_identification, Some(false));
    assert_eq!(config.modes[1].round_respawn, RoundRespawn::Disabled);
    assert!(!config.modes[1].hide_radar);
    assert_eq!(config.modes[1].hide_player_identification, Some(true));
    assert_eq!(config.modes[2].round_respawn, RoundRespawn::Dead);
    assert!(config.modes[2].hide_radar);
    assert_eq!(config.modes[0].round_respawn.to_string(), "all");
    assert_eq!(config.modes[1].round_respawn.to_string(), "disabled");
    assert_eq!(config.modes[2].round_respawn.to_string(), "dead");

    for invalid in ["true", "false", "\"true\"", "1"] {
        let invalid_config = format!(
            r#"{{
    "defaults": {{
        "rules": {{
            "round_respawn": "all"
        }}
    }},
    "modes": [
        {{
            "id": "invalid",
            "enabled": false,
            "name": "Invalid",
            "description": "Invalid choice",
            "rules": {{
                "round_respawn": {invalid}
            }}
        }}
    ]
}}"#
        );
        assert!(Config::parse(&invalid_config).is_err(), "accepted round_respawn={invalid}");
    }

    for visual in [json!({"hide_radar":true}), json!({"hide_player_identification":1})] {
        let mut document: Value = serde_json::from_str(source).unwrap();
        document["modes"].as_array_mut().unwrap().push(json!({
            "id":"invalid","enabled":false,"name":"Invalid","description":"Invalid display flag","visual":visual
        }));
        assert!(Config::parse(&document.to_string()).is_err());
    }

    for invalid in ["\"bogus\"", "false", "true", "1"] {
        let invalid_defaults = format!(
            r#"{{
    "defaults": {{
        "rules": {{
            "round_respawn": {invalid}
        }}
    }},
    "modes": [
        {{
            "id": "override",
            "enabled": true,
            "name": "Override",
            "description": "Invalid default must not be hidden",
            "rules": {{
                "round_respawn": "disabled"
            }}
        }}
    ]
}}"#
        );
        assert!(
            Config::parse(&invalid_defaults).is_err(),
            "accepted overridden default round_respawn={invalid}"
        );
    }

    let omitted = Config::parse(MINIMAL).unwrap();
    assert_eq!(omitted.modes[0].round_respawn, RoundRespawn::Disabled);
    assert!(!omitted.modes[0].hide_radar);
    assert_eq!(omitted.modes[0].hide_player_identification, None);
}

#[test]
fn hud_selection_resolves_flags_and_replaces_defaults() {
    let empty_override = Config::parse(
        r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "visual": {
                "hide_hud": []
            }
        }
    ]
}"#,
    )
    .unwrap();
    assert_eq!(empty_override, Config::parse(MINIMAL).unwrap());

    let defaults = setting(MINIMAL, "/defaults/visual", json!({"hide_hud":["radar","crosshair"]}));
    for (visual, radar, crosshair, all) in [
        (json!({}), true, true, false),
        (json!({"hide_hud":[]}), false, false, false),
        (json!({"hide_hud":["radar"]}), true, false, false),
        (json!({"hide_hud":["crosshair"]}), false, true, false),
        (json!({"hide_hud":["all"]}), false, false, true),
    ] {
        let config = Config::parse(&setting(&defaults, "/modes/0/visual", visual)).unwrap();
        assert_eq!(config.modes[0].hide_radar, radar);
        assert_eq!(config.modes[0].hide_crosshair, crosshair);
        assert_eq!(config.modes[0].hide_all_hud, all);
    }
}

#[test]
fn hud_selection_rejects_invalid_or_removed_inputs_even_in_overridden_defaults() {
    for visual in [
        json!({"hide_hud":"radar"}),
        json!({"hide_hud":true}),
        json!({"hide_hud":[1]}),
        json!({"hide_hud":["all","unknown"]}),
        json!({"hide_radar":false}),
        json!({"hide_crosshair_after":0.5}),
    ] {
        assert!(
            Config::parse(&setting(MINIMAL, "/modes/0/visual", visual.clone())).is_err(),
            "accepted mode {visual}"
        );
        assert!(
            Config::parse(&setting(
                &setting(MINIMAL, "/defaults/visual", visual.clone()),
                "/modes/0/visual/hide_hud",
                json!([])
            ))
            .is_err(),
            "accepted overridden default {visual}",
        );
    }
}

#[test]
fn hud_selection_requires_only_the_selected_capabilities() {
    let capabilities = Capabilities::default();
    for (selection, radar, crosshair, all) in [
        ("[]", false, false, false),
        ("[\"radar\"]", true, false, false),
        ("[\"crosshair\"]", false, true, false),
        ("[\"radar\", \"crosshair\"]", true, true, false),
        ("[\"all\"]", false, false, true),
        ("[\"all\", \"radar\"]", true, false, true),
        ("[\"all\", \"crosshair\"]", false, true, true),
    ] {
        let config = Config::parse(&format!(
            r#"{{
    "modes": [
        {{
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "visual": {{
                "hide_hud": {selection}
            }}
        }}
    ]
}}"#
        ))
        .unwrap();
        let missing = capabilities.missing_for(&config.modes[0]);
        assert_eq!(missing.contains(&"hide_radar"), radar, "{selection}");
        assert_eq!(missing.contains(&"hide_crosshair"), crosshair, "{selection}");
        assert_eq!(missing.contains(&"hide_all_hud"), all, "{selection}");
    }
}

#[test]
fn team_filters_match_only_playing_teams() {
    assert!(!TeamFilter::None.matches(2));
    assert!(!TeamFilter::None.matches(3));
    assert!(TeamFilter::All.matches(2));
    assert!(TeamFilter::All.matches(3));
    assert!(!TeamFilter::All.matches(0));
    assert!(!TeamFilter::All.matches(1));
    assert!(TeamFilter::Terrorists.matches(2));
    assert!(!TeamFilter::Terrorists.matches(3));
    assert!(TeamFilter::CounterTerrorists.matches(3));
    assert!(!TeamFilter::CounterTerrorists.matches(2));
}

#[test]
fn numeric_self_damage_and_reflection_reject_ambiguous_or_nonfinite_values() {
    let source = r#"{
    "modes": [
        {
            "id": "combat",
            "enabled": true,
            "name": "Combat",
            "description": "Synthetic combat settings",
            "combat": {
                "self_damage": {
                    "kind": "native",
                    "amount": 5.0
                },
                "reflect_damage": 0.95,
                "damage": {"weapons": {
                    "taser": 10.0,
                    "knife": 20.0
                }},
                "headshots": "only"
            },
            "visual": {
                "color": [
                    0,
                    0,
                    255
                ]
            },
            "loadout": {
                "ammo": "reserve"
            }
        }
    ]
}"#;
    for value in [json!(-1.0), json!("nan"), json!("inf")] {
        for path in ["/modes/0/combat/self_damage/amount", "/modes/0/combat/reflect_damage"] {
            assert!(Config::parse(&setting(source, path, value.clone())).is_err());
        }
    }
    for removed in [
        "unlimited_reserve",
        "unlimited_clip",
        "single_shot",
        "blue",
        "pink",
        "no_headshots",
        "headshots_only",
        "miss_damage",
        "no_knife_damage",
        "electric_damage",
    ] {
        assert!(Config::parse(&setting(source, &format!("/modes/0/{removed}"), json!(true))).is_err());
    }
    for (path, value) in [
        ("/modes/0/combat/self_damage", json!(0.1)),
        ("/modes/0/visual/color", json!([0, 0, 256])),
        ("/modes/0/visual/color", json!([0, 0])),
        ("/modes/0/combat/headshots", json!("sometimes")),
        ("/modes/0/loadout/ammo", json!("all")),
    ] {
        assert!(Config::parse(&setting(source, path, value)).is_err());
    }
    let config = Config::parse(&setting(source, "/modes/0/combat/self_damage/amount", json!(0))).unwrap();
    assert_eq!(config.modes[0].self_damage, Some(SelfDamage::Native { amount: 0.0 }));
}

#[test]
fn removed_classic_key_is_rejected_as_an_unknown_field() {
    for value in ["false", "true"] {
        let source = format!(
            r#"{{
    "classic": {value},
    "modes": [
        {{
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        }}
    ]
}}"#
        );
        let error = Config::parse(&source).unwrap_err();
        assert!(error.contains("unknown field") && error.contains("classic"), "{error}");
    }
}

#[test]
fn mode_text_keys_cannot_be_declared_in_capability_defaults() {
    for key in ["name_key", "description_key"] {
        let source = setting(MINIMAL, &format!("/defaults/{key}"), json!("warmup.name"));
        let error = Config::parse(&source).unwrap_err();
        assert!(error.contains(&format!("#/defaults/{key}")), "{error}");
    }
}

#[test]
fn explicit_empty_legacy_mode_text_is_rejected_even_when_a_key_is_present() {
    for name in ["", "   ", "Line 1\nLine 2"] {
        let source = format!(
            r#"{{
    "modes": [
        {{
            "id": "custom",
            "enabled": true,
            "name": {name:?},
            "name_key": "missing.name",
            "description": "Custom"
        }}
    ]
}}"#
        );
        let error = Config::parse(&source).unwrap_err();
        assert!(error.contains("explicit name must be nonempty single-line text"), "{error}");
    }
    let legacy_wins = Config::parse(
        r#"{
    "modes": [
        {
            "id": "custom",
            "enabled": true,
            "name": "Legacy",
            "name_key": "missing.name",
            "description": "Custom"
        }
    ]
}"#,
    )
    .unwrap();
    assert_eq!(legacy_wins.modes[0].name, "Legacy");
}

#[test]
fn old_bundled_mode_fields_are_not_a_second_schema() {
    for removed in [
        "no_spread_recoil",
        "periodic_movement",
        "replenish_he",
        "replenish_decoy",
        "team_deathmatch",
        "disable_c4",
    ] {
        let source = setting(MINIMAL, &format!("/modes/0/{removed}"), json!(true));
        let error = Config::parse(&source).unwrap_err();
        assert!(error.contains("unknown field"), "old field accepted: {removed}: {error}");
    }
}

#[test]
fn defaults_merge_fieldwise_with_explicit_false_empty_lists_and_whole_objects() {
    let source = r#"{
    "defaults": {
        "combat": {
            "recoil": {
                "no_spread": true
            },
            "damage": {"weapons": {
                "taser": 2.0,
                "knife": 3.0,
                "hegrenade": 0.0
            }}
        },
        "movement": {
            "bunnyhop": true
        },
        "loadout": {
            "weapons": [
                "hegrenade",
                "glock"
            ],
            "replenish": [
                "hegrenade"
            ]
        },
        "rules": {
            "bomb": {
                "kind": "chicken",
                "bounce": true
            },
            "c4_count": 1,
            "random_spawn": "all"
        },
        "economy": {
            "c4_buy": true
        }
    },
    "modes": [
        {
            "id": "merge",
            "enabled": true,
            "name": "Merge",
            "description": "Per-field defaults",
            "loadout": {
                "weapons": [],
                "replenish": []
            },
            "combat": {
                "recoil": {
                    "no_spread": false
                },
                "damage": {"weapons": {
                    "knife": 0.0,
                    "hegrenade": 1.0,
                    "ak47": 0.5
                }}
            },
            "movement": {
                "bunnyhop": false
            },
            "rules": {
                "bomb": {
                    "kind": "native"
                },
                "c4_count": false,
                "random_spawn": "none"
            }
        }
    ]
}"#;
    let config = Config::parse(source).unwrap();
    let mode = &config.modes[0];
    assert_eq!(mode.no_spread, Some(false));
    assert_eq!(mode.bunnyhop, Some(false));
    assert!(mode.weapons.is_empty());
    assert!(mode.replenish.is_empty());
    assert_eq!(mode.bomb.as_ref().unwrap().kind, BombKind::Native);
    assert!(!mode.bomb.as_ref().unwrap().bounce);
    assert_eq!(mode.c4_count, None);
    assert!(mode.c4_buy);
    assert_eq!(mode.random_spawn, Some(TeamFilter::None));
    assert_eq!(mode.damage.weapons.multiplier("taser"), 2.0);
    assert_eq!(mode.damage.weapons.multiplier("knife"), 0.0);
    assert_eq!(mode.damage.weapons.configured("hegrenade"), Some(1.0));
    assert_eq!(mode.damage.weapons.multiplier("ak47"), 0.5);
    assert_eq!(mode.damage.weapons.multiplier("awp"), 1.0);
    let old = Config::parse(&source.replace(r#""ak47": 0.5"#, r#""weapon_ak47": 0.5"#)).unwrap_err();
    assert!(old.contains("use damage.weapons.ak47"));

    let inherited = Config::parse(
        r#"{
    "defaults": {
        "combat": {
            "recoil": {
                "no_spread": true
            }
        },
        "movement": {
            "bunnyhop": true
        },
        "loadout": {
            "replenish": [
                "hegrenade"
            ]
        },
        "rules": {
            "c4_count": 1
        }
    },
    "modes": [
        {
            "id": "inherit",
            "enabled": true,
            "name": "Inherited",
            "description": "Defaults stay per-field",
            "loadout": {
                "weapons": [
                    "hegrenade"
                ]
            }
        }
    ]
}"#,
    )
    .unwrap();
    assert_eq!(inherited.modes[0].no_spread, Some(true));
    assert_eq!(inherited.modes[0].bunnyhop, Some(true));
    assert_eq!(inherited.modes[0].replenish, [GrenadeKind::He]);
    assert_eq!(inherited.modes[0].c4_count, Some(1));
}

#[test]
fn named_weapon_groups_resolve_for_defaults_modes_and_warmup() {
    let config = Config::parse(
        r#"{
    "weapon_groups": {
        "standard": [
            "ak47",
            "glock",
            "ak47"
        ],
        "alternate": [
            "hegrenade",
            "glock"
        ],
        "warmup_pool": [
            "awp",
            "taser"
        ]
    },
    "defaults": {
        "loadout": {
            "weapons": [
                "@standard",
                "healthshot",
                "@alternate"
            ]
        }
    },
    "modes": [
        {
            "id": "inherits",
            "enabled": true,
            "name": "Inherited",
            "description": "Uses the default group"
        },
        {
            "id": "override",
            "enabled": true,
            "name": "Override",
            "description": "Selects another group",
            "loadout": {
                "weapons": "@alternate"
            }
        },
        {
            "id": "empty",
            "enabled": true,
            "name": "Empty",
            "description": "Keeps the explicit empty list",
            "loadout": {
                "weapons": []
            }
        },
        {
            "id": "array",
            "enabled": true,
            "name": "Array",
            "description": "Keeps legacy order and duplicates",
            "loadout": {
                "weapons": [
                    "flashbang",
                    "glock",
                    "flashbang"
                ]
            }
        },
        {
            "id": "mixed",
            "enabled": true,
            "name": "Mixed",
            "description": "A group plus an extra item replaces the default list",
            "loadout": {
                "weapons": [
                    "@alternate",
                    "healthshot"
                ]
            }
        }
    ],
    "warmup": {
        "loadout": {
            "weapons": [
                "@warmup_pool",
                "@alternate"
            ]
        }
    }
}"#,
    )
    .unwrap();

    assert_eq!(
        config.modes[0].weapons_candidates().collect::<Vec<_>>(),
        ["ak47", "glock", "ak47", "healthshot", "hegrenade", "glock"]
    );
    assert_eq!(config.modes[1].weapons_candidates().collect::<Vec<_>>(), ["hegrenade", "glock"]);
    assert!(config.modes[2].weapons.is_empty());
    assert_eq!(
        config.modes[3].weapons_candidates().collect::<Vec<_>>(),
        ["flashbang", "glock", "flashbang"]
    );
    assert_eq!(
        config.modes[4].weapons_candidates().collect::<Vec<_>>(),
        ["hegrenade", "glock", "healthshot"]
    );
    assert_eq!(
        config.warmup.unwrap().mode.weapons_candidates().collect::<Vec<_>>(),
        ["awp", "taser", "hegrenade", "glock"]
    );

    let warmup_without_weapons = Config::parse(
        r#"{
    "weapon_groups": {
        "standard": [
            "ak47"
        ]
    },
    "defaults": {
        "loadout": {
            "weapons": "@standard"
        }
    },
    "warmup": {},
    "modes": [
        {
            "id": "inherits",
            "enabled": true,
            "name": "Inherited",
            "description": "Defaults apply only to modes"
        }
    ]
}"#,
    )
    .unwrap();
    assert_eq!(warmup_without_weapons.modes[0].weapons_candidates().collect::<Vec<_>>(), ["ak47"]);
    assert!(warmup_without_weapons.warmup.unwrap().mode.weapons.is_empty());

    let shared_group = Config::parse(
        r#"{
    "weapon_groups": {
        "shared": [
            "ak47",
            "healthshot"
        ]
    },
    "defaults": {
        "loadout": {
            "weapons": "@shared"
        }
    },
    "warmup": {
        "loadout": {
            "weapons": "@shared"
        }
    },
    "modes": [
        {
            "id": "inherits",
            "enabled": true,
            "name": "Inherited",
            "description": "Defaults and warmup reference the same group"
        }
    ]
}"#,
    )
    .unwrap();
    assert_eq!(shared_group.modes[0].weapons_candidates().collect::<Vec<_>>(), ["ak47", "healthshot"]);
    assert_eq!(
        shared_group.warmup.unwrap().mode.weapons_candidates().collect::<Vec<_>>(),
        ["ak47", "healthshot"]
    );
}

#[test]
fn named_weapon_groups_reject_bad_references_and_contents() {
    for source in [
        r#"{
    "defaults": {
        "loadout": {
            "weapons": "@missing"
        }
    },
    "modes": [
        {
            "id": "m",
            "enabled": true,
            "name": "Mode",
            "description": "Mode"
        }
    ]
}"#,
        r#"{
    "weapon_groups": {
        "only": [
            "ak47"
        ]
    },
    "modes": [
        {
            "id": "m",
            "enabled": true,
            "name": "Mode",
            "description": "Mode",
            "loadout": {
                "weapons": "plain string"
            }
        }
    ]
}"#,
        r#"{
    "weapon_groups": {
        "only": [
            "knife"
        ]
    },
    "modes": [
        {
            "id": "m",
            "enabled": true,
            "name": "Mode",
            "description": "Mode"
        }
    ]
}"#,
        r#"{
    "weapon_groups": {
        "valid": [
            "ak47"
        ],
        "nested": [
            "@valid"
        ]
    },
    "modes": [
        {
            "id": "m",
            "enabled": true,
            "name": "Mode",
            "description": "Mode"
        }
    ]
}"#,
    ] {
        assert!(Config::parse(source).is_err(), "accepted invalid weapon group config: {source}");
    }

    let error = Config::parse(
        r#"{
    "weapon_groups": {
        "valid": [
            "awp"
        ]
    },
    "modes": [
        {
            "id": "m",
            "enabled": true,
            "name": "Mode",
            "description": "Unknown group",
            "loadout": {
                "weapons": [
                    "@valid",
                    "@missing",
                    "healthshot"
                ]
            }
        }
    ]
}"#,
    )
    .unwrap_err();
    assert!(error.contains("m.weapons references unknown weapon group 'missing'"), "{error}");
}

#[test]
fn respawn_wave_keeps_team_independent_and_replaces_inherited_delay() {
    let config = r#"{
    "defaults": {
        "rules": {
            "respawn": {
                "team": "counter_terrorists",
                "delay_seconds": 2.5
            }
        }
    },
    "modes": [
        {
            "id": "waves",
            "enabled": true,
            "name": "Waves",
            "description": "Wave respawn",
            "rules": {
                "respawn": {
                    "wave_seconds": 5
                }
            }
        }
    ]
}"#;
    let mode = Config::parse(config).unwrap().modes.remove(0);
    let respawn = mode.respawn.unwrap();
    assert_eq!(respawn.team, TeamFilter::CounterTerrorists);
    assert_eq!(respawn.timing, RespawnTiming::Wave(5.0));
    for (now, due) in [(20.0, 25.0), (24.9, 25.0), (25.0, 30.0)] {
        assert_eq!(respawn.timing.due_at(now, Some(20.0)), Some(due));
    }
    assert_eq!(respawn.timing.due_at(24.0, None), None);
    let fractional = RespawnTiming::Wave(1.2);
    assert_eq!(fractional.due_at(111.9, Some(100.0)), Some(112.0));
    assert_eq!(fractional.due_at(112.0, Some(100.0)), Some(113.2));
    assert_eq!(RespawnTiming::Delay(2.5).due_at(24.0, Some(20.0)), Some(26.5));

    let inherited = config
        .replace(r#""delay_seconds": 2.5"#, r#""wave_seconds": 8"#)
        .replace(r#""wave_seconds": 5"#, r#""team": "all""#);
    let respawn = Config::parse(&inherited).unwrap().modes[0].respawn.unwrap();
    assert_eq!(
        respawn,
        RespawnSettings {
            team: TeamFilter::All,
            timing: RespawnTiming::Wave(8.0)
        }
    );
    let fixed = inherited.replace(r#""team": "all""#, r#""delay_seconds": 0"#);
    assert_eq!(Config::parse(&fixed).unwrap().modes[0].respawn.unwrap().timing, RespawnTiming::Delay(0.0));

    for invalid in ["wave_seconds = 0", "wave_seconds = inf", "wave_seconds = 5, delay_seconds = 3"] {
        assert!(Config::parse(&config.replace(r#""wave_seconds": 5"#, invalid)).is_err(), "{invalid}");
    }
}

#[test]
fn bomb_and_respawn_settings_merge_fields_without_mixing_bomb_kinds() {
    let source = r#"{
    "defaults": {
        "rules": {
            "bomb": {
                "kind": "chicken",
                "plant_time": 8.0,
                "explode_time": 60.0,
                "bounce": true
            },
            "respawn": {
                "team": "all",
                "delay_seconds": 3.0
            }
        },
        "combat": {
            "self_damage": {
                "kind": "native",
                "amount": 0.1
            }
        }
    },
    "modes": [
        {
            "id": "same-kind",
            "enabled": true,
            "name": "Same kind",
            "description": "Partial nested overrides inherit matching defaults",
            "rules": {
                "bomb": {
                    "kind": "chicken",
                    "explode_time": 30.0
                },
                "respawn": {
                    "delay_seconds": 5.0
                }
            },
            "combat": {
                "self_damage": {
                    "amount": 0.25
                }
            }
        },
        {
            "id": "new-kind",
            "enabled": true,
            "name": "New kind",
            "description": "Changing bomb kind replaces prior type parameters",
            "rules": {
                "bomb": {
                    "kind": "native",
                    "explode_time": 20.0
                },
                "respawn": {
                    "team": "terrorists"
                }
            },
            "combat": {
                "self_damage": {
                    "kind": "miss_penalty"
                }
            }
        },
        {
            "id": "cleared",
            "enabled": true,
            "name": "Cleared",
            "description": "False clears optional settings",
            "rules": {
                "bomb": false,
                "respawn": false
            },
            "combat": {
                "self_damage": false
            }
        }
    ]
}"#;
    let config = Config::parse(source).unwrap();
    let same_kind = &config.modes[0];
    let bomb = same_kind.bomb.as_ref().unwrap();
    assert_eq!(bomb.kind, BombKind::Chicken);
    assert_eq!(bomb.plant_time, PlantTime::Seconds(8.0));
    assert_eq!(bomb.explode_time, 30.0);
    assert!(bomb.bounce);
    assert_eq!(same_kind.respawn.unwrap().team, TeamFilter::All);
    assert_eq!(same_kind.respawn.unwrap().timing, RespawnTiming::Delay(5.0));
    assert_eq!(same_kind.self_damage, Some(SelfDamage::Native { amount: 0.25 }));

    let new_kind = &config.modes[1];
    let bomb = new_kind.bomb.as_ref().unwrap();
    assert_eq!(bomb.kind, BombKind::Native);
    assert_eq!(bomb.plant_time, default_plant_time());
    assert_eq!(bomb.explode_time, 20.0);
    assert!(!bomb.bounce);
    assert_eq!(new_kind.respawn.unwrap().team, TeamFilter::Terrorists);
    assert_eq!(new_kind.respawn.unwrap().timing, RespawnTiming::Delay(3.0));
    assert_eq!(new_kind.self_damage, Some(SelfDamage::MissPenalty));

    let random = Config::parse(&source.replace(r#""plant_time": 8.0"#, r#""plant_time": "random""#)).unwrap();
    assert_eq!(random.modes[0].bomb.as_ref().unwrap().plant_time, PlantTime::Random);
    assert_eq!(random.modes[1].bomb.as_ref().unwrap().plant_time, default_plant_time());
    assert!(random.modes[2].bomb.is_none());
    let fixed = setting(
        &setting(source, "/defaults/rules/bomb/plant_time", json!("random")),
        "/modes/0/rules/bomb/plant_time",
        json!(0),
    );
    assert_eq!(
        Config::parse(&fixed).unwrap().modes[0].bomb.as_ref().unwrap().plant_time,
        PlantTime::Seconds(0.0)
    );

    assert_eq!(config.modes[2].bomb, None);
    assert_eq!(config.modes[2].respawn, None);
    assert_eq!(config.modes[2].self_damage, None);

    let switched_to_native = Config::parse(
        r#"{
    "defaults": {
        "combat": {
            "self_damage": {
                "kind": "miss_penalty"
            }
        }
    },
    "modes": [
        {
            "id": "native",
            "enabled": true,
            "name": "Native",
            "description": "A new native type needs its own amount",
            "combat": {
                "self_damage": {
                    "kind": "native",
                    "amount": 0.25
                }
            }
        }
    ]
}"#,
    )
    .unwrap();
    assert_eq!(switched_to_native.modes[0].self_damage, Some(SelfDamage::Native { amount: 0.25 }));

    let inherited_amount = Config::parse(
        r#"{
    "defaults": {
        "combat": {
            "self_damage": {
                "kind": "native",
                "amount": 0.1
            }
        }
    },
    "modes": [
        {
            "id": "inherited-amount",
            "enabled": true,
            "name": "Inherited amount",
            "description": "The same kind inherits its missing amount",
            "combat": {
                "self_damage": {
                    "kind": "native"
                }
            }
        }
    ]
}"#,
    )
    .unwrap();
    assert_eq!(inherited_amount.modes[0].self_damage, Some(SelfDamage::Native { amount: 0.1 }));

    let amount_without_native_kind = r#"{
    "defaults": {
        "combat": {
            "self_damage": {
                "kind": "miss_penalty"
            }
        }
    },
    "modes": [
        {
            "id": "ambiguous",
            "enabled": true,
            "name": "Ambiguous",
            "description": "An amount cannot apply to miss penalty",
            "combat": {
                "self_damage": {
                    "amount": 0.25
                }
            }
        }
    ]
}"#;
    assert!(Config::parse(amount_without_native_kind).is_err());
}

#[test]
fn self_damage_defaults_merge_before_the_final_kind_is_validated() {
    let source = r#"{
    "defaults": {
        "combat": {
            "self_damage": {
                "kind": "native"
            }
        }
    },
    "modes": [
        {
            "id": "switch-kind",
            "enabled": true,
            "name": "Switch kind",
            "description": "An override may replace an incomplete default",
            "combat": {
                "self_damage": {
                    "kind": "miss_penalty"
                }
            }
        },
        {
            "id": "complete-default",
            "enabled": true,
            "name": "Complete default",
            "description": "An override may supply a missing parameter",
            "combat": {
                "self_damage": {
                    "amount": 0.25
                }
            }
        }
    ]
}"#;
    let config = Config::parse(source).unwrap();
    assert_eq!(config.modes[0].self_damage, Some(SelfDamage::MissPenalty));
    assert_eq!(config.modes[1].self_damage, Some(SelfDamage::Native { amount: 0.25 }));

    let unresolved = r#"{
    "defaults": {
        "combat": {
            "self_damage": {
                "kind": "native"
            }
        }
    },
    "modes": [
        {
            "id": "unresolved",
            "enabled": true,
            "name": "Unresolved",
            "description": "The merged object must be complete"
        }
    ]
}"#;
    assert!(Config::parse(unresolved).is_err());
}

#[test]
fn seeded_custom_configs_preserve_fieldwise_defaults_and_overrides() {
    let mut rng = StdRng::seed_from_u64(0x5eed_c0de);
    for seed in 0..32 {
        let suffix = rng.random_range(0..1_000_000_u32);
        let default_health = rng.random_range(1..=500_i32);
        let override_health = rng.random_range(1..=500_i32);
        let default_view = rng.random_range(0..=10_000_u32) as f32 / 10.0;
        let override_view = rng.random_range(0..=10_000_u32) as f32 / 10.0;
        let default_amount = rng.random_range(1..=100_u16) as f32 / 10.0;
        let override_amount = rng.random_range(1..=100_u16) as f32 / 10.0;
        let inherited_id = format!("inherited-{seed}-{suffix}");
        let override_id = format!("override-{seed}-{suffix}");
        let inherited_name = format!("Inherited profile {suffix}");
        let override_name = format!("Override profile {suffix}");
        let source = format!(
            r#"{{
    "defaults": {{
        "stats": {{
            "health": {default_health}
        }},
        "combat": {{
            "recoil": {{
                "view_punch_decay": {default_view}
            }},
            "self_damage": {{
                "kind": "native",
                "amount": {default_amount}
            }}
        }}
    }},
    "modes": [
        {{
            "id": "{inherited_id}",
            "enabled": true,
            "name": "{inherited_name}",
            "description": "Generated inherited mode"
        }},
        {{
            "id": "{override_id}",
            "enabled": true,
            "name": "{override_name}",
            "description": "Generated partial override",
            "stats": {{
                "health": {override_health}
            }},
            "combat": {{
                "recoil": {{
                    "view_punch_decay": {override_view}
                }},
                "self_damage": {{
                    "amount": {override_amount}
                }}
            }}
        }}
    ]
}}"#
        );
        let config = Config::parse(&source).unwrap_or_else(|error| panic!("seed={seed}; config={source}; error={error}"));
        let inherited = &config.modes[0];
        assert_eq!(inherited.id, inherited_id, "seed={seed}; config={source}");
        assert_eq!(inherited.name, inherited_name, "seed={seed}; config={source}");
        assert_eq!(inherited.health, AttributeValue::Fixed(default_health), "seed={seed}; config={source}");
        assert_eq!(inherited.view_punch_decay, Some(default_view), "seed={seed}; config={source}");
        assert_eq!(
            inherited.self_damage,
            Some(SelfDamage::Native { amount: default_amount }),
            "seed={seed}; config={source}"
        );

        let overridden = &config.modes[1];
        assert_eq!(overridden.id, override_id, "seed={seed}; config={source}");
        assert_eq!(overridden.name, override_name, "seed={seed}; config={source}");
        assert_eq!(overridden.health, AttributeValue::Fixed(override_health), "seed={seed}; config={source}");
        assert_eq!(overridden.view_punch_decay, Some(override_view), "seed={seed}; config={source}");
        assert_eq!(
            overridden.self_damage,
            Some(SelfDamage::Native { amount: override_amount }),
            "seed={seed}; config={source}"
        );
    }
}

#[test]
fn raw_field_types_are_checked_before_mode_overrides() {
    let invalid = r#"{
    "defaults": {
        "stats": {
            "health": "not an integer"
        }
    },
    "modes": [
        {
            "id": "typed",
            "enabled": true,
            "name": "Typed",
            "description": "Invalid defaults must fail before merge",
            "stats": {
                "health": 100
            }
        }
    ]
}"#;
    assert!(Config::parse(invalid).is_err());
    assert!(
        Config::parse(
            r#"{
    "modes": [
        {
            "id": "bad",
            "enabled": true,
            "name": "Bad",
            "description": "Boolean is not a C4 count",
            "rules": {
                "c4_count": "1"
            }
        }
    ]
}"#
        )
        .is_err()
    );
}

#[test]
fn logging_settings_default_independently_and_reject_invalid_values() {
    let defaults = Config::parse(MINIMAL).unwrap().logging;
    assert_eq!(
        (defaults.file_level, defaults.console_level, defaults.retention_days),
        (LogLevel::Info, LogLevel::Warn, 30)
    );
    let parse = |key: &str, value: Value| {
        let mut main: Value = serde_json::from_str(MINIMAL).unwrap();
        main[key] = value;
        Config::parse(&main.to_string())
    };
    let selected = parse("logging", json!({"console_level": "debug", "retention_days": 1})).unwrap().logging;
    assert_eq!(
        (selected.file_level, selected.console_level, selected.retention_days),
        (LogLevel::Info, LogLevel::Debug, 1)
    );
    for value in [json!({"file_level": "trace"}), json!({"retention_days": 0}), json!({"days": 3})] {
        assert!(parse("logging", value).is_err());
    }
    assert!(parse("diagnostics", json!(true)).is_err());
}

#[test]
fn hostage_rescue_compat_defaults_off_and_requires_an_explicit_boolean() {
    assert!(!Config::parse(MINIMAL).unwrap().hostage_rescue_compat);
    assert!(
        Config::parse(
            r#"{
    "hostage_rescue_compat": true,
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        }
    ]
}"#
        )
        .unwrap()
        .hostage_rescue_compat
    );
    assert!(
        !Config::parse(
            r#"{
    "hostage_rescue_compat": false,
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        }
    ]
}"#
        )
        .unwrap()
        .hostage_rescue_compat
    );
    assert!(
        Config::parse(
            r#"{
    "hostage_rescue_compat": 1,
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        }
    ]
}"#
        )
        .is_err()
    );
}

#[test]
fn economy_capabilities_inherit_clear_and_validate_independently_of_mode_ids() {
    let source = r#"{
    "defaults": {
        "economy": {
            "round_money_floor": 24000,
            "money_income": {
                "interval": 5.0,
                "amount": 50
            },
            "buy_access": "all",
            "buy_anywhere": "terrorists"
        }
    },
    "modes": [
        {
            "id": "admin-defined-a",
            "enabled": true,
            "name": "First",
            "description": "Inherits economy defaults"
        },
        {
            "id": "admin-defined-b",
            "enabled": true,
            "name": "Second",
            "description": "Overrides and clears economy defaults",
            "economy": {
                "round_money_floor": false,
                "money_income": false,
                "buy_access": "counter_terrorists",
                "buy_anywhere": false
            }
        }
    ]
}"#;
    let config = Config::parse(source).unwrap();
    let inherited = &config.modes[0];
    assert_eq!(inherited.round_money_floor, Some(24000));
    assert_eq!(inherited.money_income, Some(MoneyIncome { interval: 5.0, amount: 50 }));
    assert_eq!(inherited.buy_access, Some(TeamFilter::All));
    assert_eq!(inherited.buy_anywhere, Some(TeamFilter::Terrorists));

    let overridden = &config.modes[1];
    assert_eq!(overridden.round_money_floor, None);
    assert_eq!(overridden.money_income, None);
    assert_eq!(overridden.buy_access, Some(TeamFilter::CounterTerrorists));
    assert_eq!(overridden.buy_anywhere, None);

    let missing = Capabilities::default().missing_for(inherited);
    assert!(missing.contains(&"money"));
    assert!(missing.contains(&"buy_access"));
    assert!(missing.contains(&"buy_anywhere"));
    let invalid = [
        source.replace(r#""interval": 5.0"#, r#""interval": 0.0"#),
        source.replace(r#""amount": 50"#, r#""amount": 0"#),
        source.replace(r#""buy_access": "all""#, r#""buy_access": "spectators""#),
        setting(source, "/defaults/economy/money_income/bonus", json!(1)),
    ];
    for invalid in invalid {
        assert!(Config::parse(&invalid).is_err(), "accepted invalid economy config: {invalid}");
    }
}

#[test]
fn death_explosion_quota_and_air_assist_gate_only_modes_that_request_them() {
    let source = r#"{
    "defaults": {
        "abilities": {
            "death_explosion": {
                "t": 1,
                "ct": 2
            }
        },
        "movement": {
            "autostrafe": true
        }
    },
    "modes": [
        {
            "id": "inherits",
            "enabled": true,
            "name": "Inherits",
            "description": "Both settings enabled"
        },
        {
            "id": "off",
            "enabled": true,
            "name": "Off",
            "description": "Keeps the old rules",
            "abilities": {
                "death_explosion": {
                    "t": 0
                }
            },
            "movement": {
                "autostrafe": false
            }
        }
    ]
}"#;
    let config = Config::parse(source).unwrap();
    assert_eq!(config.modes[0].death_explosion, DeathExplosion { t: 1, ct: 2 });
    assert_eq!(config.modes[1].death_explosion, DeathExplosion::default());
    let caps = Capabilities::default();
    for name in ["death_explosion", "autostrafe"] {
        assert!(caps.missing_for(&config.modes[0]).contains(&name));
        assert!(!caps.missing_for(&config.modes[1]).contains(&name));
    }
    assert!(
        Config::parse(
            r#"{
    "warmup": {
        "abilities": {
            "death_explosion": {
                "ct": 1
            }
        }
    },
    "defaults": {
        "abilities": {
            "death_explosion": {
                "t": 1,
                "ct": 2
            }
        },
        "movement": {
            "autostrafe": true
        }
    },
    "modes": [
        {
            "id": "inherits",
            "enabled": true,
            "name": "Inherits",
            "description": "Both settings enabled"
        },
        {
            "id": "off",
            "enabled": true,
            "name": "Off",
            "description": "Keeps the old rules",
            "abilities": {
                "death_explosion": {
                    "t": 0
                }
            },
            "movement": {
                "autostrafe": false
            }
        }
    ]
}"#
        )
        .unwrap_err()
        .contains("competitive round")
    );
}

#[test]
fn omitted_suicide_and_random_damage_fields_keep_legacy_configs_disabled() {
    let config = Config::parse(MINIMAL).unwrap();
    assert!(config.modes.iter().all(|mode| !mode.suicide && mode.damage.random.is_none()));
    let mode = config.modes.first().unwrap();
    let capabilities = Capabilities {
        suicide: false,
        random_damage: false,
        ..Capabilities::default()
    };
    assert!(!capabilities.missing_for(mode).contains(&"suicide"));
    assert!(!capabilities.missing_for(mode).contains(&"random_damage"));
}

#[test]
fn new_effect_fields_are_strict_and_reject_invalid_values() {
    let source = r#"{
    "modes": [
        {
            "id": "effects",
            "enabled": true,
            "name": "Effects",
            "description": "Synthetic optional effects",
            "visual": {
                "fov": 150,
                "hide_hud": [
                    "crosshair"
                ]
            },
            "rules": {
                "c4_count": 0
            }
        }
    ]
}"#;
    for invalid in [
        source.replace(r#""fov": 150"#, r#""fov": 181"#),
        source.replace(r#""crosshair""#, r#""bogus""#),
        source.replace(r#""c4_count": 0"#, r#""c4_count": "zero""#),
        source.replace(r#""id": "effects""#, "id = \"effects\"\ndisable_c4 = true"),
    ] {
        assert!(Config::parse(&invalid).is_err(), "unexpected acceptance: {invalid}");
    }
}

#[test]
fn rejects_ambiguous_or_unsupported_configuration() {
    let source = r#"{
    "modes": [
        {
            "id": "valid",
            "enabled": true,
            "name": "Valid",
            "description": "Synthetic valid mode",
            "stats": {
                "health": 35
            },
            "movement": {
                "gravity": 1.0
            },
            "loadout": {
                "weapons": [
                    "ak47"
                ]
            }
        }
    ]
}"#;
    for invalid in [
        source.replace(r#""id": "valid""#, r#""id": "bad id""#),
        source.replace(r#""enabled": true"#, r#""enabled": false"#),
        source.replace(r#""health": 35"#, r#""health": 0"#),
        source.replace(r#""gravity": 1.0"#, r#""gravity": NaN"#),
        source.replace("ak47", "shield"),
        source.replace(r#""health": 35"#, "health = 35\nunlimited_ammo = true"),
    ] {
        assert!(Config::parse(&invalid).is_err(), "unexpected acceptance: {invalid}");
    }
}

#[test]
fn rejects_invalid_v02_values_and_requires_replenishment_candidates() {
    let example = r#"{
    "modes": [
        {
            "id": "grenades",
            "enabled": true,
            "name": "Grenades",
            "description": "Synthetic replenishment mode",
            "loadout": {
                "weapons": [
                    "hegrenade",
                    "taser"
                ],
                "replenish": [
                    "hegrenade"
                ]
            },
            "combat": {
                "taser_charge": 0.5,
                "recoil": {
                    "view_scale": 100.0
                }
            },
            "movement": {
                "friction": 4.0
            }
        }
    ]
}"#;
    for invalid in [
        example.replace(r#""taser_charge": 0.5"#, r#""taser_charge": -0.5"#),
        example.replace(r#""friction": 4.0"#, r#""friction": Infinity"#),
        example.replace(r#""view_scale": 100.0"#, r#""view_scale": -1.0"#),
    ] {
        assert!(Config::parse(&invalid).is_err(), "unexpected acceptance: {invalid}");
    }

    let without_he = setting(example, "/modes/0/loadout/weapons", json!(["taser"]));
    assert!(Config::parse(&without_he).is_err());

    let mixed_extra = setting(example, "/modes/0/loadout/weapons", json!(["flashbang", "hegrenade", "taser"]));
    let mixed_config = Config::parse(&mixed_extra).unwrap();
    let grenades = &mixed_config.modes[0];
    assert_eq!(grenades.weapons_candidates().collect::<Vec<_>>(), ["flashbang", "hegrenade", "taser"]);
    assert_eq!(grenades.replenish, [GrenadeKind::He]);
}

#[test]
fn knife_counts_extend_allocation_without_changing_legacy_prerequisites() {
    let parse = |allocation: &str| {
        Config::parse(&format!(
            r#"{{
    "modes": [
        {{
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "loadout": {{
                "give_knife": {allocation}
            }}
        }}
    ]
}}"#
        ))
    };
    let legacy = parse("\"all\"").unwrap();
    let singles = parse(r#"{ "all":1 }"#).unwrap();
    assert_eq!(legacy.modes[0].give_knife, singles.modes[0].give_knife);
    let caps = Capabilities {
        give_knife: true,
        ..Default::default()
    };
    assert!(!caps.missing_for(&singles.modes[0]).contains(&"ground_knives"));

    let extras = parse(r#"{ "ct":1, "t":2 }"#).unwrap();
    let allocation = extras.modes[0].give_knife;
    assert_eq!((allocation.extras_for(2), allocation.extras_for(3)), (1, 0));
    assert!(caps.missing_for(&extras.modes[0]).contains(&"ground_knives"));
    let only_t = parse(r#"{ "t":2 }"#).unwrap();
    assert_eq!(only_t.modes[0].give_knife.recipients(), TeamFilter::Terrorists);
    assert!(parse(r#"{ "all":2, "t":0 }"#).is_err());
    assert!(parse(r#"{ "ct":9 }"#).is_err());
    assert!(
        Config::parse(
            r#"{
    "warmup": {
        "loadout": {
            "give_knife": {
                "all": 2
            }
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        }
    ]
}"#
        )
        .is_err()
    );
}

#[test]
fn reload_sync_and_full_magazine_policy_have_independent_gates() {
    let sync = Config::parse(
        r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "loadout": {
                "reload_sync": true
            }
        }
    ]
}"#,
    )
    .unwrap();
    let full = Config::parse(
        r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "loadout": {
                "allow_full_magazine_reload": true
            }
        }
    ]
}"#,
    )
    .unwrap();
    let caps = Capabilities {
        reload_sync: true,
        ..Default::default()
    };
    assert!(!caps.missing_for(&sync.modes[0]).contains(&"reload_sync"));
    assert!(!caps.missing_for(&sync.modes[0]).contains(&"allow_full_magazine_reload"));
    assert!(caps.missing_for(&full.modes[0]).contains(&"allow_full_magazine_reload"));
    assert!(!full.modes[0].reload_sync);
}

#[test]
fn grenade_rain_inherits_cadence_and_kinds_and_only_forces_self_attributed_fire() {
    let input = r#"{
    "defaults": {
        "abilities": {
            "grenade_rain": {
                "grenades": ["hegrenade", "incgrenade"],
                "interval_seconds": 4.0,
                "targets": 2,
                "fall_speed": 240
            }
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "grenade_rain": {
                    "attribution": "self"
                }
            }
        }
    ]
}"#;
    let settings = Config::parse(input).unwrap().modes[0].grenade_rain.unwrap();
    assert_eq!((settings.interval_seconds, settings.targets, settings.fall_speed), (4.0, 2, 240.0));
    assert_eq!(GrenadeRainSettings::default().fall_speed, 100.0);
    assert_eq!(GrenadeRainSettings::default().grenades, GrenadeSet::MOLOTOV);
    assert_eq!(settings.grenades.iter().collect::<Vec<_>>(), [GrenadeKind::He, GrenadeKind::Incendiary]);
    assert_eq!(settings.fire_grenades().iter().collect::<Vec<_>>(), [GrenadeKind::Incendiary]);
    let he_only = Config::parse(&setting(input, "/modes/0/abilities/grenade_rain/grenades", json!(["hegrenade"]))).unwrap();
    let he_only = he_only.modes[0].grenade_rain.unwrap();
    assert_eq!(he_only.grenades, GrenadeSet::HE);
    assert!(!he_only.forces_own_inferno_damage());
    assert!(settings.forces_own_inferno_damage());
    assert!(!GrenadeRainSettings::default().forces_own_inferno_damage());
    assert!(
        Config::parse(
            r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "grenade_rain": {
                    "interval_seconds": "nonfinite"
                }
            }
        }
    ]
}"#
        )
        .is_err()
    );
    assert!(
        Config::parse(
            r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "grenade_rain": {
                    "targets": 65
                }
            }
        }
    ]
}"#
        )
        .is_err()
    );
}

#[test]
fn chrono_requires_recharging_zeus_and_disallows_warmup() {
    let source = setting(MINIMAL, "/modes/0/loadout/weapons", json!(["taser"]));
    let source = setting(&source, "/modes/0/abilities/chrono", json!(true));
    assert!(Config::parse(&setting(&source, "/modes/0/combat/taser_charge", json!(0))).is_err());
    let charged = setting(&source, "/modes/0/combat/taser_charge", json!(2));
    assert!(Config::parse(&charged).unwrap().modes[0].chrono);
    assert!(Config::parse(&setting(&charged, "/warmup/abilities/chrono", json!(true))).is_err());
}

#[test]
fn football_layouts_inherit_and_require_usable_separate_goals() {
    let source = r#"{
    "defaults": {
        "abilities": {
            "football": {
                "reset_drop_height": 500.0,
                "maps": {
                    "de_example": {
                        "kickoff": [
                            0.0,
                            0.0,
                            0.0
                        ],
                        "ct_goal": {
                            "min": [
                                10.0,
                                -5.0,
                                -5.0
                            ],
                            "max": [
                                20.0,
                                5.0,
                                5.0
                            ]
                        },
                        "t_goal": {
                            "min": [
                                -20.0,
                                -5.0,
                                -5.0
                            ],
                            "max": [
                                -10.0,
                                5.0,
                                5.0
                            ]
                        }
                    }
                }
            }
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "football": {
                    "reset_drop_height": 900.0
                }
            }
        }
    ]
}"#
    .to_string();
    let config = Config::parse(&source).unwrap();
    let football = config.modes[0].football.as_ref().unwrap();
    assert_eq!(football.reset_drop_height, 900.0);
    assert!(football.field_for_map("DE_EXAMPLE").is_some());
    assert!(football.field_for_map("de_other").is_none());
    assert!(Config::parse(&source.replacen(r#""football": {"#, r#""football": false, "football": {"#, 1)).is_err());
    assert!(
        Config::parse(
            r#"{
    "defaults": {
        "abilities": {
            "football": {
                "maps": {
                    "de_example": {
                        "kickoff": [
                            0.0,
                            0.0,
                            0.0
                        ],
                        "ct_goal": {
                            "min": [
                                10.0,
                                -5.0,
                                -5.0
                            ],
                            "max": [
                                20.0,
                                5.0,
                                5.0
                            ]
                        },
                        "t_goal": {
                            "min": [
                                -20.0,
                                -5.0,
                                -5.0
                            ],
                            "max": [
                                -10.0,
                                5.0,
                                5.0
                            ]
                        }
                    }
                }
            }
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "football": false
            }
        }
    ]
}"#
        )
        .unwrap()
        .modes[0]
            .football
            .is_none()
    );
    assert!(
        Config::parse(
            r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "football": {
                    "reset_drop_height": 0.0,
                    "maps": {
                        "de_example": {
                            "kickoff": [
                                0.0,
                                0.0,
                                0.0
                            ],
                            "ct_goal": {
                                "min": [
                                    10.0,
                                    -5.0,
                                    -5.0
                                ],
                                "max": [
                                    20.0,
                                    5.0,
                                    5.0
                                ]
                            },
                            "t_goal": {
                                "min": [
                                    -20.0,
                                    -5.0,
                                    -5.0
                                ],
                                "max": [
                                    -10.0,
                                    5.0,
                                    5.0
                                ]
                            }
                        }
                    }
                }
            }
        }
    ]
}"#
        )
        .is_err()
    );
    assert!(
        Config::parse(
            &r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "abilities": {
                "football": {
                    "maps": {
                        "de_example": {
                            "kickoff": [
                                0.0,
                                0.0,
                                0.0
                            ],
                            "ct_goal": {
                                "min": [
                                    10.0,
                                    -5.0,
                                    -5.0
                                ],
                                "max": [
                                    20.0,
                                    5.0,
                                    5.0
                                ]
                            },
                            "t_goal": {
                                "min": [
                                    -20.0,
                                    -5.0,
                                    -5.0
                                ],
                                "max": [
                                    -10.0,
                                    5.0,
                                    5.0
                                ]
                            }
                        }
                    }
                }
            }
        }
    ]
}"#
            .to_string()
            .replace("-10.0,", "15.0,")
        )
        .is_err()
    );
    assert!(
        Config::parse(
            r#"{
    "warmup": {
        "abilities": {
            "football": {
                "maps": {
                    "de_example": {
                        "kickoff": [
                            0.0,
                            0.0,
                            0.0
                        ],
                        "ct_goal": {
                            "min": [
                                10.0,
                                -5.0,
                                -5.0
                            ],
                            "max": [
                                20.0,
                                5.0,
                                5.0
                            ]
                        },
                        "t_goal": {
                            "min": [
                                -20.0,
                                -5.0,
                                -5.0
                            ],
                            "max": [
                                -10.0,
                                5.0,
                                5.0
                            ]
                        }
                    }
                }
            }
        }
    },
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture"
        }
    ]
}"#
        )
        .is_err()
    );
    assert!(
        Config::parse(
            r#"{
    "modes": [
        {
            "id": "synthetic",
            "enabled": true,
            "name": "Synthetic",
            "description": "Minimal parser fixture",
            "rules": {
                "win_condition": "team_deathmatch"
            },
            "abilities": {
                "football": {
                    "maps": {
                        "de_example": {
                            "kickoff": [
                                0.0,
                                0.0,
                                0.0
                            ],
                            "ct_goal": {
                                "min": [
                                    10.0,
                                    -5.0,
                                    -5.0
                                ],
                                "max": [
                                    20.0,
                                    5.0,
                                    5.0
                                ]
                            },
                            "t_goal": {
                                "min": [
                                    -20.0,
                                    -5.0,
                                    -5.0
                                ],
                                "max": [
                                    -10.0,
                                    5.0,
                                    5.0
                                ]
                            }
                        }
                    }
                }
            }
        }
    ]
}"#
        )
        .is_err()
    );
}

#[test]
fn bomb_defaults_preserve_times_and_configured_view_punch_values() {
    assert_eq!(
        BombSettings::default(),
        BombSettings {
            kind: BombKind::Native,
            plant_time: PlantTime::Seconds(3.0),
            explode_time: 45.0,
            defuse_kit_time: 5.0,
            defuse_time: 10.0,
            bounce: false,
            carrier_chicken: None,
        }
    );

    let source = r#"{
    "modes": [
        {
            "id": "camera",
            "enabled": true,
            "name": "Camera",
            "description": "Synthetic camera settings"
        }
    ]
}"#;
    let baseline = Config::parse(source).unwrap();
    let adjusted = Config::parse(
        r#"{
    "modes": [
        {
            "id": "camera",
            "enabled": true,
            "name": "Camera",
            "description": "Synthetic camera settings",
            "combat": {
                "recoil": {
                    "view_punch_decay": 999999.0
                }
            }
        }
    ]
}"#,
    )
    .unwrap();
    assert_eq!(baseline.modes[0].view_punch_decay, None);
    assert_eq!(adjusted.modes[0].view_punch_decay, Some(999999.0));
    for invalid in [
        r#"{
    "modes": [
        {
            "id": "camera",
            "enabled": true,
            "name": "Camera",
            "description": "Synthetic camera settings",
            "combat": {
                "recoil": {
                    "view_punch_decay": -1.0
                }
            }
        }
    ]
}"#
        .to_string(),
        r#"{
    "modes": [
        {
            "id": "camera",
            "enabled": true,
            "name": "Camera",
            "description": "Synthetic camera settings",
            "combat": {
                "recoil": {
                    "view_punch_decay": "nonfinite"
                }
            }
        }
    ]
}"#
        .to_string(),
    ] {
        assert!(Config::parse(&invalid).is_err());
    }
}

#[test]
fn rejects_invalid_headshot_policy_bad_bomb_times_and_missing_equipment() {
    for invalid in [
        r#"{
    "modes": [
        {
            "id": "validation",
            "enabled": true,
            "name": "Validation",
            "description": "Synthetic validation cases",
            "combat": {
                "headshots": "both"
            }
        }
    ]
}"#
        .to_string(),
        r#"{
    "modes": [
        {
            "id": "validation",
            "enabled": true,
            "name": "Validation",
            "description": "Synthetic validation cases",
            "rules": {
                "bomb": {
                    "kind": "native",
                    "explode_time": -0.1
                }
            }
        }
    ]
}"#
        .to_string(),
        r#"{
    "modes": [
        {
            "id": "validation",
            "enabled": true,
            "name": "Validation",
            "description": "Synthetic validation cases",
            "rules": {
                "bomb": {
                    "kind": "native",
                    "plant_time": -0.1
                }
            }
        }
    ]
}"#
        .to_string(),
        r#"{
    "modes": [
        {
            "id": "validation",
            "enabled": true,
            "name": "Validation",
            "description": "Synthetic validation cases",
            "rules": {
                "bomb": {
                    "kind": "native",
                    "plant_time": "nonfinite"
                }
            }
        }
    ]
}"#
        .to_string(),
        r#"{
    "modes": [
        {
            "id": "validation",
            "enabled": true,
            "name": "Validation",
            "description": "Synthetic validation cases",
            "rules": {
                "bomb": {
                    "kind": "native",
                    "plant_time": "other"
                }
            }
        }
    ]
}"#
        .to_string(),
        r#"{
    "modes": [
        {
            "id": "validation",
            "enabled": true,
            "name": "Validation",
            "description": "Synthetic validation cases",
            "loadout": {
                "weapons": [
                    "taser"
                ],
                "replenish": [
                    "he"
                ]
            }
        }
    ]
}"#
        .to_string(),
        r#"{
    "modes": [
        {
            "id": "validation",
            "enabled": true,
            "name": "Validation",
            "description": "Synthetic validation cases",
            "loadout": {
                "weapons": [
                    "awp",
                    "knife"
                ]
            }
        }
    ]
}"#
        .to_string(),
        r#"{
    "modes": [
        {
            "id": "validation",
            "enabled": true,
            "name": "Validation",
            "description": "Synthetic validation cases",
            "rules": {
                "bomb": {
                    "kind": "native",
                    "explode_time": "nonfinite"
                }
            }
        }
    ]
}"#
        .to_string(),
    ] {
        assert!(Config::parse(&invalid).is_err(), "unexpected acceptance: {invalid}");
    }
}

/// Edit a fixture by JSON Pointer. Tests describe the same paths an operator uses.
pub(crate) fn setting(source: &str, path: &str, value: serde_json::Value) -> String {
    let mut document: serde_json::Value = serde_json::from_str(source).unwrap();
    let (parent, field) = path.rsplit_once('/').unwrap();
    let mut object = &mut document;
    for key in parent.split('/').skip(1) {
        if object.is_array() {
            object = &mut object[key.parse::<usize>().unwrap()];
        } else {
            let map = object.as_object_mut().unwrap();
            object = map.entry(key).or_insert_with(|| serde_json::json!({}));
        }
    }
    object[field] = value;
    document.to_string()
}

#[test]
fn jsonc_modes_keep_physical_order_and_report_duplicate_disabled_rows() {
    let dir = std::env::temp_dir().join(format!("fr-config-fragments-{}", std::process::id()));
    let fragment_dir = dir.join("modes");
    std::fs::create_dir_all(&fragment_dir).unwrap();
    let path = dir.join("funrounds.jsonc");
    let mode = |id: &str, enabled: bool| {
        serde_json::json!({
            "id":id,"enabled":enabled,"name":"Example","description":"Synthetic mode"
        })
    };
    let write = |path, value: serde_json::Value| std::fs::write(path, value.to_string()).unwrap();
    write(path.clone(), serde_json::json!({"modes":[mode("inline",true)]}));
    write(fragment_dir.join("10-last.jsonc"), serde_json::json!({"modes":[mode("10",true)]}));
    write(fragment_dir.join("2-middle.JSONC"), serde_json::json!([mode("2", true)]));
    write(fragment_dir.join("02-first.jsonc"), serde_json::json!([mode("02", false)]));
    assert_eq!(
        Config::load(&path).unwrap().modes.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["inline", "02", "2", "10"],
    );
    write(fragment_dir.join("11-duplicate.jsonc"), serde_json::json!({"modes":[mode("02",false)]}));
    let error = Config::load(&path).unwrap_err();
    assert!(
        error.contains("11-duplicate.jsonc:") && error.contains("#/modes/0/id") && error.contains("02-first.jsonc:"),
        "{error}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn no_team_flash_inherits_with_explicit_off_and_independent_warmup() {
    let source = r#"{
        "defaults": {"combat":{"no_team_flash":true}},
        "warmup": {"combat":{"no_team_flash":true}},
        "modes": [
            {"id":"inherit","enabled":true,"name":"A","description":"A"},
            {"id":"native","enabled":true,"name":"B","description":"B","combat":{"no_team_flash":false}}
        ]
    }"#;
    let config = Config::parse(source).unwrap();
    let caps = Capabilities {
        health: true,
        armor: true,
        helmet: true,
        gravity: true,
        speed: true,
        bomb_tracking: true,
        clear_weapons: true,
        give_knife: true,
        ammo: true,
        fast_switch: true,
        self_push: true,
        respawn: true,
        ..Capabilities::default()
    };
    assert!(config.modes[0].no_team_flash);
    assert!(caps.missing_for(&config.modes[0]).contains(&"team_flash"));
    assert!(!config.modes[1].no_team_flash);
    assert!(!caps.missing_for(&config.modes[1]).contains(&"team_flash"));
    let warmup = &config.warmup.unwrap().mode;
    assert!(warmup.no_team_flash && !caps.supports_warmup(warmup));
    assert!(Capabilities { team_flash: true, ..caps }.supports_warmup(warmup));
    let independent = Config::parse(&setting(source, "/warmup", json!({}))).unwrap();
    assert!(!independent.warmup.unwrap().mode.no_team_flash);

    for invalid in [json!(null), json!("true"), json!(1)] {
        assert!(Config::parse(&setting(source, "/defaults/combat/no_team_flash", invalid)).is_err());
    }
}

#[test]
fn no_team_flash_is_boolean_in_main_and_mode_fragment_schemas() {
    for source in [
        include_str!("../../../../configs/schemas/funrounds.schema.json"),
        include_str!("../../../../configs/schemas/modes.schema.json"),
    ] {
        let schema: Value = serde_json::from_str(source).unwrap();
        let field = &schema["$defs"]["CombatInput"]["properties"]["no_team_flash"];
        assert_eq!(field["type"], "boolean");
    }
}

#[test]
fn recoil_impulse_inherits_scales_and_can_select_native_recoil() {
    let source = r#"{
        "defaults": { "combat": {"recoil": {"impulse_scale": -1, "view_scale": 2, "no_spread": true}}},
        "modes": [
            {"id":"inherit","enabled":true,"name":"A","description":"A"},
            {"id":"zero","enabled":true,"name":"B","description":"B","combat":{"recoil":{"impulse_scale":0}}},
            {"id":"clear_false","enabled":true,"name":"C","description":"C","combat":{"recoil":{"impulse_scale":false}}},
            {"id":"clear_null","enabled":true,"name":"D","description":"D","combat":{"recoil":{"impulse_scale":null}}},
            {"id":"native","enabled":true,"name":"E","description":"E","combat":{"recoil":{"impulse_scale":1}}},
            {"id":"large","enabled":true,"name":"F","description":"F","combat":{"recoil":{"impulse_scale":99999}}},
            {"id":"negative","enabled":true,"name":"G","description":"G","combat":{"recoil":{"impulse_scale":-10}}}
        ]
    }"#;
    let config = Config::parse(source).unwrap();
    assert_eq!(
        config.modes.iter().map(Mode::recoil_impulse_factor).collect::<Vec<_>>(),
        [Some(-1.0), Some(0.0), None, None, None, Some(99999.0), Some(-10.0)]
    );
    assert_eq!(config.modes[0].recoil_view, Some(2.0));
    assert_eq!(config.modes[0].no_spread, Some(true));
    let caps = Capabilities::default();
    for (mode, needs_native) in config.modes.iter().zip([true, true, false, false, false, true, true]) {
        assert_eq!(caps.missing_for(mode).contains(&"recoil_impulse"), needs_native);
    }
    assert!(
        Config::parse(&setting(MINIMAL, "/modes/0/combat/recoil", json!({"no_recoil":true}))).is_err(),
        "removed no_recoil must be rejected"
    );
}

#[test]
fn fire_rate_inherits_or_keeps_native() {
    let source = r#"{
        "defaults": {"combat":{"fire_rate":0.5}},
        "modes": [
            {"id":"inherit","enabled":true,"name":"A","description":"A"},
            {"id":"off","enabled":true,"name":"B","description":"B","combat":{"fire_rate":false}},
            {"id":"clear","enabled":true,"name":"C","description":"C","combat":{"fire_rate":null}},
            {"id":"stock","enabled":true,"name":"D","description":"D","combat":{"fire_rate":1}},
            {"id":"faster","enabled":true,"name":"E","description":"E","combat":{"fire_rate":16}},
            {"id":"slower","enabled":true,"name":"F","description":"F","combat":{"fire_rate":0.125}}
        ]
    }"#;
    let config = Config::parse(source).unwrap();
    assert_eq!(
        config.modes.iter().map(|mode| mode.fire_rate).collect::<Vec<_>>(),
        [Some(0.5), None, None, None, Some(16.0), Some(0.125)]
    );
    for mode in &config.modes {
        assert_eq!(Capabilities::default().missing_for(mode).contains(&"fire_rate"), mode.fire_rate.is_some());
    }
    assert_eq!(Config::parse(MINIMAL).unwrap().modes[0].fire_rate, None);

    for invalid in ["0", "-2", "true", "1e999"] {
        for rate in ["0.5", "0.125"] {
            assert!(
                Config::parse(&source.replace(&format!("\"fire_rate\":{rate}"), &format!("\"fire_rate\":{invalid}"))).is_err(),
                "{invalid}"
            );
        }
    }
}

#[test]
fn recoil_impulse_rejects_invalid_input_even_when_defaults_are_overridden() {
    let source = r#"{
        "defaults": {"combat": {"recoil": {"impulse_scale": VALUE}}},
        "modes": [{"id":"native","enabled":true,"name":"A","description":"A",
                   "combat":{"recoil":{"impulse_scale":false}}}]
    }"#;
    for value in ["NaN", "Infinity", "1e39", "true"] {
        let error = Config::parse(&source.replace("VALUE", value)).unwrap_err();
        assert!(error.contains("impulse_scale") || matches!(value, "NaN" | "Infinity"), "{value}: {error}");
    }

    let mut config = Config::parse(MINIMAL).unwrap();
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        config.modes[0].recoil_impulse = Some(value);
        assert!(config.validate().unwrap_err().contains("impulse_scale"));
    }
}

#[test]
fn jsonc_distinguishes_omitted_null_and_false_and_rejects_extensions() {
    let source = r#"{
        // Metadata has no runtime effect.
        "$schema": "./schemas/funrounds.schema.json",
        "hostage_rescue_compat": false,
        "defaults": {
            "combat": {"recoil":{"no_spread":true,"view_scale":2},"damage":{"weapons":{"ak47":0.8}}},
            "movement":{"speed":2}
        },
        "modes": [
            {"id":"inherit","enabled":true,"name":"A","description":"A","movement":{"gravity":0.5}},
            {"id":"false","enabled":true,"name":"B","description":"B","combat":{"recoil":{"no_spread":false}}},
            {"id":"clear","enabled":true,"name":"C","description":"C",
                "combat":{"recoil":{"no_spread":null,"view_scale":null},"damage":{"weapons":null}}},
        ],
    }"#;
    let config = Config::parse(source).unwrap();
    assert!(config.hostage_rescue_compat_configured);
    assert!(!config.hostage_rescue_compat);
    assert_eq!(config.modes[0].speed, 2.0);
    assert_eq!(config.modes[0].no_spread, Some(true));
    assert_eq!(config.modes[1].no_spread, Some(false));
    assert_eq!(config.modes[2].no_spread, None);
    assert_eq!(config.modes[2].recoil_view, None);
    assert_eq!(config.modes[2].damage.weapons, WeaponDamage::default());
    for (input, expected) in [
        (
            source.replace(r#""no_spread":false"#, r#""no_spread":true,"no_spread":false"#),
            "#/modes/1/combat/recoil/no_spread",
        ),
        (source.replace(r#""gravity":0.5"#, r#""gravity":null"#), "#/modes/0/movement/gravity"),
        (source.replace(r#""no_spread":false"#, r#""bad":false"#), "#/modes/1/combat/recoil/bad"),
        (source.replace(r#""no_spread":false"#, r#"no_spread:false"#), "#"),
        (source.replace(r#""gravity":0.5"#, r#""gravity":.5"#), "#"),
    ] {
        let error = Config::parse(&input).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn unified_loadouts_resolve_draws_upgrade_pools_and_whole_overrides() {
    let source = r#"{
        "weapon_groups":{"rifles":["ak47","m4a1"],"upgrades":["p250"]},
        "defaults":{"loadout":{"weapons":{"give":["hegrenade","flashbang"],"pick":[
            {"from":["@rifles","glock"],"count":2,"distinct_slots":true}
        ],"per_spawn":true},"kill_loadout":{}}},
        "modes":[
            {"id":"follow","enabled":true,"name":"Follow","description":"Follow"},
            {"id":"upgrade","enabled":true,"name":"Upgrade","description":"Upgrade",
                "loadout":{"weapons":["glock"],"kill_loadout":{"weapons":"@upgrades"}}},
            {"id":"blind","enabled":true,"name":"Blind","description":"Blind",
                "loadout":{"weapons":{"pick":[{"from":"@rifles","count":2}]},"kill_loadout":false}},
            {"id":"fallback","enabled":true,"name":"Fallback","description":"Fallback",
                "loadout":{"weapons":{"pick":[{"from":["ak47","hegrenade","flashbang"],"count":4,"distinct_slots":true}]},"kill_loadout":null}}
        ]
    }"#;
    let config = Config::parse(source).unwrap();
    let [follow, upgrade, blind, fallback] = config.modes.as_slice() else {
        panic!("four modes")
    };
    let mut seen_repeated = false;
    for seed in 0..32 {
        let mut rng = StdRng::seed_from_u64(seed);
        let selected = follow.select_equipment(&mut rng);
        assert_eq!(&selected[..2], ["hegrenade", "flashbang"]);
        assert_eq!(selected.len(), 4);
        assert!(selected[2..].contains(&"glock"));
        assert_eq!(follow.kill_loadout_candidates(), ["hegrenade", "flashbang", "ak47", "m4a1", "glock"]);
        assert_eq!(upgrade.select_equipment(&mut rng), ["glock"]);
        assert_eq!(upgrade.select_kill_weapon_excluding(&mut rng, &[]), Ok("p250"));
        let blind = blind.select_equipment(&mut rng);
        assert_eq!(blind.len(), 2);
        assert!(blind.iter().all(|item| ["ak47", "m4a1"].contains(item)));
        seen_repeated |= blind[0] == blind[1];
        let selected = fallback.select_equipment(&mut rng);
        assert_eq!(selected.len(), 4);
        assert!(["ak47", "hegrenade", "flashbang"].iter().all(|id| selected[..3].contains(id)));
        assert!(selected[..3].contains(&selected[3]));
    }
    assert!(seen_repeated);
    assert!(follow.weapons.per_spawn);
    assert!(!upgrade.weapons.per_spawn);
    assert!(!upgrade.contains_candidate("hegrenade"));
    assert!(blind.kill_loadout.is_none() && fallback.kill_loadout.is_none());
}

#[test]
fn unified_loadouts_reject_empty_or_invalid_pools_and_conflicting_draws() {
    for invalid in [
        json!({"weapons":{"give":["@default"]}}),
        json!({"weapons":{"give":["knife"]}}),
        json!({"weapons":{"pick":[{"from":[]}]}}),
        json!({"weapons":{"pick":[{"from":["knife"]}]}}),
        json!({"weapons":{"pick":[{"from":["ak47"],"count":0}]}}),
        json!({"weapons":{"pick":[{"from":["ak47"],"count":17}]}}),
        json!({"weapons":{"pick":[{"from":["ak47"],"per_slot":true,"count":1}]}}),
        json!({"weapons":{"pick":[{"from":["ak47"],"per_slot":true,"distinct_slots":true}]}}),
        json!({"weapons":{"pick":[{"from":["ak47"],"distinct_slots":true}]}}),
        json!({"weapons":{"unknown":true}}),
        json!({"kill_loadout":{"weapons":[]}}),
        json!({"kill_loadout":{"weapons":["knife"]}}),
        json!({"kill_loadout":{}}),
    ] {
        assert!(
            Config::parse(&setting(MINIMAL, "/modes/0/loadout", invalid.clone())).is_err(),
            "{invalid}"
        );
    }
}

#[test]
fn unified_damage_merges_weapon_overrides_and_clears_individual_leaves() {
    let source = setting(
        MINIMAL,
        "/defaults/combat/damage",
        json!({
            "multiplier": -2, "weapons": {"knife": -0.5, "hegrenade": 0},
            "random": {"tiers":[{"weight":1,"kind":"multiplier","min":-2,"max":-2}]}
        }),
    );
    let damage_path = "/modes/0/combat/damage";
    let inherited = Config::parse(&setting(&source, damage_path, json!({"weapons":{"knife": -1}}))).unwrap();
    let mode = &inherited.modes[0];
    assert_eq!(mode.damage.multiplier, -2.0);
    assert_eq!(mode.damage.weapons.configured("hegrenade"), Some(0.0));
    assert_eq!(mode.damage.weapons.configured("knife"), Some(-1.0));
    assert!(mode.damage.random.is_some());
    let cleared = Config::parse(&setting(&source, damage_path, json!({"multiplier":false,"weapons":null,"random":null}))).unwrap();
    assert_eq!(cleared.modes[0].damage, DamageSettings::default());
    for invalid in [
        json!({"weapons":{"ak47":1e100}}),
        json!({"random":{"tiers":[]}}),
        json!({"random":{"tiers":[{"weight":0,"kind":"multiplier","min":0,"max":1}]}}),
    ] {
        assert!(Config::parse(&setting(&source, damage_path, invalid.clone())).is_err(), "{invalid}");
    }
}

#[test]
fn mutators_resolve_named_pools_and_inherit_each_rule() {
    let config = Config::parse(
        r#"{
        "mutator_pools":{"heads":["big_head"],"none":[]},
        "defaults":{"mutators":{"solo":{"pool":"heads","chance":0.4,"count":2},"all":false}},
        "warmup":{"enabled":true},
        "modes":[
            {"id":"inherit","enabled":true,"name":"A","description":"C","mutators":{"solo":{"chance":0}}},
            {"id":"replace","enabled":true,"name":"B","description":"C","mutators":{"solo":{"pool":"none"}}},
            {"id":"switch","enabled":true,"name":"C","description":"C","mutators":{"solo":false,"all":{}}}
        ]
    }"#,
    )
    .unwrap();
    let solo = config.modes[0].mutators.solo.as_ref().unwrap();
    assert_eq!((solo.chance, solo.count, solo.candidates.as_slice()), (0.0, 2, &[Mutator::BigHead][..]));
    assert!(config.modes[0].mutators.all.is_none());
    let solo = config.modes[1].mutators.solo.as_ref().unwrap();
    assert_eq!((solo.chance, solo.count), (0.4, 2));
    assert!(solo.candidates.is_empty());
    assert!(config.modes[2].mutators.solo.is_none());
    let all = config.modes[2].mutators.all.as_ref().unwrap();
    assert_eq!((all.chance, all.count), (1.0, 1));
    assert_eq!(all.candidates, [Mutator::BigHead, Mutator::GroundAcceleration]);
    let warmup = &config.warmup.unwrap().mode.mutators;
    assert!(warmup.solo.is_none() && warmup.all.is_none());
}

#[test]
fn movement_mutators_select_weighted_ranges_after_resolving_each_scope() {
    use rand::{SeedableRng, rngs::StdRng};
    let config = Config::parse(
        r#"{
      "mutator_pools":{"g":["gravity"]},
      "defaults":{"mutators":{"all":{"pool":"g"},"solo":{"speed":[{"min":0,"max":0,"weight":3},{"min":1.1,"max":1.3}]}}},
      "modes":[
        {"id":"weighted","enabled":true,"name":"A","description":"A","mutators":{"all":{"gravity":0},"solo":{"gravity":1}}},
        {"id":"fixed","enabled":true,"name":"B","description":"B","mutators":{"all":{"gravity":1},"solo":{"speed":1.8}}}
      ]}"#,
    )
    .unwrap();
    let a = &config.modes[0].mutators;
    let mut rng = StdRng::seed_from_u64(93);
    let all = a.all.as_ref().unwrap();
    assert_eq!(all.candidates, [Mutator::Gravity]);
    assert_eq!(all.sample_multiplier(Mutator::Gravity, &mut rng), Some(0.0));
    let solo = a.solo.as_ref().unwrap();
    assert!(solo.candidates.contains(&Mutator::Gravity));
    let mut zero = 0;
    for _ in 0..512 {
        let v = solo.sample_multiplier(Mutator::Speed, &mut rng).unwrap();
        if v == 0.0 {
            zero += 1
        } else {
            assert!((1.1..=1.3).contains(&v));
        }
    }
    assert!((330..430).contains(&zero), "weighted fixed point versus continuous range: {zero}/512");
    let b = config.modes[1].mutators.solo.as_ref().unwrap();
    assert!(!b.candidates.contains(&Mutator::Gravity));
    assert_eq!(b.sample_multiplier(Mutator::Speed, &mut rng), Some(1.8));
}

#[test]
fn movement_mutators_reject_missing_named_values_and_invalid_distributions() {
    let src = setting(MINIMAL, "/mutator_pools/move", json!(["speed"]));
    let error = Config::parse(&setting(&src, "/modes/0/mutators/all", json!({"pool":"move"}))).unwrap_err();
    assert!(error.contains("speed") && error.contains("move"), "{error}");
    for invalid in [
        json!(-0.1),
        json!([]),
        json!([{"min":0,"max":1,"weight":0}]),
        json!([{"min":-1,"max":1}]),
        json!([{"min":2,"max":1}]),
        json!([{"min":0}]),
    ] {
        assert!(
            Config::parse(&setting(&src, "/modes/0/mutators/all", json!({"speed":invalid}))).is_err(),
            "{invalid}"
        );
    }
}

#[test]
fn friction_is_an_opt_in_absolute_coefficient_only_for_the_all_player_pool() {
    use crate::{Capabilities, Mutator, MutatorSkip};
    use rand::{SeedableRng, rngs::StdRng};
    let mut rng = StdRng::seed_from_u64(21);
    let named = setting(MINIMAL, "/mutator_pools/grip", json!(["friction", "gravity"]));
    let inherited = setting(
        &named,
        "/defaults/mutators/all",
        json!({"pool":"grip","friction":[{"min":0,"max":0,"weight":0},{"min":7,"max":7}],"gravity":0.6}),
    );
    let caps = Capabilities {
        friction: true,
        gravity: true,
        ..Default::default()
    };
    for (movement, expected) in [
        (json!({}), Ok(())),
        (json!({"friction":0}), Err(MutatorSkip::MainModeConflict)),
        (json!({"friction":false}), Err(MutatorSkip::MainModeDisabled)),
    ] {
        let config = Config::parse(&setting(&inherited, "/modes/0/movement", movement)).unwrap();
        let mode = &config.modes[0];
        let rule = mode.mutators.all.as_ref().unwrap();
        assert_eq!(rule.sample_value(Mutator::Friction, &mut rng), Some(7.));
        assert_eq!(Mutator::Friction.availability(mode, caps), expected);
        assert_eq!(Mutator::Gravity.availability(mode, caps), Ok(()));
    }
    for (src, path, rule) in [
        (&named, "/modes/0/mutators/all", json!({"pool":"grip","gravity":1})),
        (&named, "/modes/0/mutators/solo", json!({"pool":"grip","gravity":1})),
        (&named, "/defaults/mutators/solo", json!({"friction":1})),
        (&named, "/modes/0/mutators/all", json!({"friction":-0.1})),
    ] {
        let error = Config::parse(&setting(src, path, rule)).unwrap_err();
        assert!(error.contains("friction"), "{error}");
    }
}

#[test]
fn mutators_reject_bad_pool_names_members_scope_and_rule_values() {
    let pool = "/mutator_pools/group";
    for invalid in [json!(["fire_rate"]), json!(["big_head", "big_head"]), json!([["@other"]])] {
        let error = Config::parse(&setting(MINIMAL, pool, invalid)).unwrap_err();
        assert!(error.contains("/mutator_pools/group/"), "{error}");
    }
    for (scope, incompatible) in [("all", "self_push"), ("solo", "ground_acceleration")] {
        let root = setting(MINIMAL, pool, json!([incompatible]));
        let path = format!("/modes/0/mutators/{scope}");
        for invalid in [
            json!({"pool":"group"}),
            json!({"pool":"missing"}),
            json!({"chance":-0.1}),
            json!({"chance":1.1}),
            json!({"count":0}),
            json!({"count":1.5}),
            json!({"pool":null}),
            json!(true),
        ] {
            let error = Config::parse(&setting(&root, &path, invalid.clone())).unwrap_err();
            assert!(error.contains(&format!("/mutators/{scope}")), "{invalid}: {error}");
        }
    }
    assert!(Config::parse(&setting(MINIMAL, "/defaults/mutators/all", json!({"pool":"missing"}))).is_err());
    assert!(Config::parse(&setting(MINIMAL, "/warmup/mutators/solo", json!({}))).is_err());
}

#[test]
fn self_push_accepts_only_booleans_and_the_forced_string() {
    let parse = |input| Config::parse(&setting(MINIMAL, "/modes/0/movement/self_push", input));
    for (input, expected) in [
        (json!(false), SelfPush::Preference(false)),
        (json!(true), SelfPush::Preference(true)),
        (json!("forced"), SelfPush::Forced),
    ] {
        assert_eq!(parse(input).unwrap().modes[0].self_push, expected);
    }
    for input in [json!({"forced": null}), json!("on"), json!(null), json!(1)] {
        assert!(parse(input).is_err());
    }
}

#[test]
fn mutators_keep_explicit_opt_outs_and_main_mode_resource_ownership() {
    use Mutator::{BigHead, GroundAcceleration, SelfPush};
    use MutatorSkip::{DependencyUnavailable, MainModeConflict, MainModeDisabled};
    let caps = Capabilities {
        big_head: true,
        self_push: true,
        ground_acceleration: true,
        ..Default::default()
    };
    for (setting_path, input, ability, result) in [
        ("/defaults/abilities/big_head", json!(false), BigHead, MainModeDisabled),
        ("/modes/0/abilities/big_head", json!({"chance":0}), BigHead, MainModeConflict),
        ("/modes/0/abilities/chicken_pose", json!(true), BigHead, MainModeConflict),
        (
            "/modes/0/rules/bomb/carrier_chicken",
            json!({"on_carrier_death":"blast"}),
            BigHead,
            MainModeConflict,
        ),
        ("/defaults/movement/self_push", json!(true), SelfPush, MainModeConflict),
        ("/modes/0/movement/self_push", json!("forced"), SelfPush, MainModeConflict),
        ("/modes/0/movement/wall_hang", json!(true), SelfPush, MainModeConflict),
        ("/modes/0/movement/self_push", json!(false), SelfPush, MainModeDisabled),
        ("/defaults/movement/ground_acceleration", json!(0), GroundAcceleration, MainModeConflict),
        (
            "/defaults/movement/ground_acceleration",
            json!(false),
            GroundAcceleration,
            MainModeDisabled,
        ),
        ("/modes/0/movement/ground_reverse", json!(5.5), GroundAcceleration, MainModeConflict),
    ] {
        let config = Config::parse(&setting(MINIMAL, setting_path, input)).unwrap();
        assert_eq!(ability.availability(&config.modes[0], caps), Err(result), "{setting_path}");
    }
    let config = Config::parse(&setting(MINIMAL, "/modes/0/mutators", json!({"all":{},"solo":{}}))).unwrap();
    let mode = &config.modes[0];
    for ability in [BigHead, SelfPush, GroundAcceleration] {
        assert_eq!(ability.availability(mode, caps), Ok(()));
        assert_eq!(ability.availability(mode, Capabilities::default()), Err(DependencyUnavailable));
    }
    assert_eq!(
        caps.missing_for(mode),
        Capabilities::default().missing_for(mode),
        "missing overlay dependencies must not affect the main mode"
    );
}
