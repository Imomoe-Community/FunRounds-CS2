// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use funrounds_core::v2::{self, SampledWorldMutator, WorldMutatorAdmission, WorldMutatorOccupancy};
use rand::{SeedableRng, rngs::StdRng};

fn world_mutator_config() -> v2::Config {
    v2::Config::parse(
        r#"{
            "schema_version": 2,
            "presets": {
                "swift": {
                    "mutator_key": "speed",
                    "modifiers": { "speed": { "mul": 0.8 } }
                }
            },
            "world_presets": {
                "ice": { "mutator_key": "friction", "friction": 1.0 }
            },
            "modes": [{
                "id": "mutator_test",
                "enabled": true,
                "name": "Mutator Test",
                "description": "World mutator test",
                "world": {
                    "mutators": {
                        "chance": 1.0,
                        "count": 2,
                        "entries": [{ "world_preset": "ice" }, "swift"]
                    }
                }
            }]
        }"#,
    )
    .expect("valid v2 world mutator config")
}

#[test]
fn world_draw_admits_joint_world_and_player_entries_and_tracks_occupied_keys() {
    let config = world_mutator_config();
    let mode = &config.modes[0];
    let settings = mode.world.mutators.as_ref().unwrap();
    let mut rng = StdRng::seed_from_u64(23);
    let outcome = v2::draw_world_mutators(settings, &config, |entry| WorldMutatorAdmission::admit_for_mode(mode, entry), &mut rng);

    assert_eq!(outcome.selected.len(), 2);
    assert!(
        outcome
            .selected
            .iter()
            .any(|entry| matches!(entry, SampledWorldMutator::World(preset) if preset.id == "ice"))
    );
    assert!(
        outcome
            .selected
            .iter()
            .any(|entry| matches!(entry, SampledWorldMutator::Player(preset) if preset.id == "swift"))
    );
    assert!(outcome.occupied_keys.contains(&v2::MutatorKey::Friction));
    assert!(outcome.occupied_keys.contains(&v2::MutatorKey::Speed));
}

#[test]
fn world_admission_distinguishes_occupied_from_indeterminate_key_results() {
    let config = world_mutator_config();
    let mode = &config.modes[0];
    let mut rng = StdRng::seed_from_u64(24);
    let draw = v2::draw_world_mutators(
        mode.world.mutators.as_ref().unwrap(),
        &config,
        |entry| WorldMutatorAdmission::admit_for_mode(mode, entry),
        &mut rng,
    );
    for entry in &draw.selected {
        match WorldMutatorAdmission::admit_for_mode(mode, entry) {
            WorldMutatorAdmission::Reject => panic!("eligible configured entries should be admitted"),
            WorldMutatorAdmission::Admit {
                occupancy: WorldMutatorOccupancy::Occupied,
            } => {
                let key = entry.key_occupancy_for_mode(mode);
                assert!(matches!(key, v2::KeyOccupancy::Occupied(_)));
            }
            WorldMutatorAdmission::Admit {
                occupancy: WorldMutatorOccupancy::Indeterminate,
            } => {
                let key = entry.key_occupancy_for_mode(mode);
                assert!(matches!(key, v2::KeyOccupancy::Indeterminate(_)));
            }
            WorldMutatorAdmission::Admit {
                occupancy: WorldMutatorOccupancy::Unchanged,
            } => {
                assert_eq!(entry.key_occupancy_for_mode(mode), v2::KeyOccupancy::Unchanged);
            }
        }
    }
}

#[test]
fn indeterminate_big_head_key_is_retained_without_blocking_solo_pool_selection() {
    let mut presets = serde_json::Map::new();
    let include = (1..=36)
        .map(|index| {
            let id = format!("mul_{index}");
            let high = 1.0 + f64::from(index) / 2048.0;
            presets.insert(
                id.clone(),
                serde_json::json!({
                    "modifiers": { "head_scale": { "mul": [
                        { "value": 0.001, "weight": 1 }, { "value": high, "weight": 1 }
                    ] } }
                }),
            );
            id
        })
        .collect::<Vec<_>>();
    presets.insert(
        "double".into(),
        serde_json::json!({ "mutator_key": "big_head", "modifiers": { "head_scale": { "mul": 2.0 } } }),
    );
    presets.insert(
        "solo_head".into(),
        serde_json::json!({ "mutator_key": "big_head", "modifiers": { "head_scale": { "set": 1.5 } } }),
    );
    let config = v2::Config::parse(
        &serde_json::json!({
            "schema_version": 2,
            "presets": presets,
            "modes": [{
                "id": "indeterminate",
                "enabled": true,
                "name": "Indeterminate",
                "description": "Indeterminate world occupancy",
                "base": { "include": include, "modifiers": { "head_scale": { "add_pct": 9999999.0 } } },
                "world": { "mutators": { "entries": ["double"] } },
                "grants": [{
                    "id": "solo", "layer": "solo_mutator",
                    "select": { "kind": "per_drawn_entry", "count": 1 },
                    "payload": { "self_pool": ["solo_head"] }
                }]
            }]
        })
        .to_string(),
    )
    .expect("valid indeterminate world-mutator config");
    let mode = &config.modes[0];
    let mut rng = StdRng::seed_from_u64(0);
    let outcome = v2::draw_world_mutators(
        mode.world.mutators.as_ref().unwrap(),
        &config,
        |entry| WorldMutatorAdmission::admit_for_mode(mode, entry),
        &mut rng,
    );
    assert!(outcome.occupied_keys.is_empty());
    assert_eq!(outcome.indeterminate_keys, std::collections::BTreeSet::from([v2::MutatorKey::BigHead]));
    let plans = v2::plan_grant_channel(
        &mode.grants[0],
        &config,
        v2::GrantContext {
            recipients: &[v2::GrantRecipient {
                player: 7,
                team: v2::RuleTeam::Terrorists,
            }],
            leader: None,
            occupied_world_keys: &outcome.occupied_keys,
        },
        |_, _| true,
        &mut rng,
    );
    assert!(matches!(plans.as_slice(), [plan] if plan.recipient.player == 7));
}
