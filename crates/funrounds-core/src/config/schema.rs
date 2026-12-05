// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use crate::text::CatalogInput;
use schemars::{JsonSchema, Schema, SchemaGenerator, generate::SchemaSettings, json_schema};
use std::borrow::Cow;

impl<T: JsonSchema> JsonSchema for OptionalOverride<T> {
    fn schema_name() -> Cow<'static, str> {
        format!("{}OrClear", T::schema_name()).into()
    }
    fn schema_id() -> Cow<'static, str> {
        format!("{}OrClear", T::schema_id()).into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        json_schema!({"anyOf": [generator.subschema_for::<T>(), {"const": false}, {"type": "null"}]})
    }
}

pub fn config_schemas() -> [(&'static str, String); 3] {
    fn generate<T: JsonSchema>() -> String {
        let schema = SchemaSettings::draft2020_12()
            .for_deserialize()
            .into_generator()
            .into_root_schema_for::<T>();
        // serde_json's ordered maps keep output stable with or without platform-specific paths.
        let schema = serde_json::to_value(schema).expect("schema is serializable");
        format!("{}\n", serde_json::to_string_pretty(&schema).expect("schema is serializable"))
    }
    [
        ("funrounds.schema.json", generate::<MainInput>()),
        ("modes.schema.json", generate::<ModeFragmentInput>()),
        ("i18n.schema.json", generate::<CatalogInput>()),
    ]
}

pub(crate) fn non_null(schema: &mut Schema) {
    if let Some(types) = schema.get_mut("type").and_then(serde_json::Value::as_array_mut) {
        types.retain(|kind| kind != "null");
        if types.len() == 1 {
            let kind = types.pop().unwrap();
            schema.insert("type".into(), kind);
        }
    } else if let Some(branches) = schema.get_mut("anyOf").and_then(serde_json::Value::as_array_mut) {
        branches.retain(|branch| branch.get("type").is_none_or(|kind| kind != "null"));
    }
}

pub(crate) fn catalog_messages(schema: &mut Schema) {
    schema.insert("minProperties".into(), 1.into());
    schema.insert(
        "propertyNames".into(),
        serde_json::json!({"pattern": "^[A-Za-z0-9_-]+(\\.[A-Za-z0-9_-]+)*$"}),
    );
}

pub(super) fn mode_labels(schema: &mut Schema) {
    schema.insert(
        "allOf".into(),
        serde_json::json!([
            {"anyOf":[{"required":["name"]}, {"required":["name_key"]}]},
            {"anyOf":[{"required":["description"]}, {"required":["description_key"]}]},
        ]),
    );
}

pub(super) fn warmup_constraints(schema: &mut Schema) {
    let off = serde_json::json!({"enum":[false,null]});
    schema.insert(
        "allOf".into(),
        serde_json::json!([{
            "properties": {
                "rules": {"properties":{"round_respawn":{"const":"disabled"},"win_condition":{"const":"native"}}},
                "recipes":off, "triggers":off,
                "abilities": {"properties":{
                    "boss_evolution":false, "boss_battle":false,
                    "chrono":{"const":false}, "weapon_mode_switch":{"const":false},
                    "temporal_stasis":off, "temporal_rewind":off, "spatial_transfer":off,
                    "target_control":off, "temporary_chicken":off, "temporary_team_conversion":off,
                    "visual_invisibility":off, "knife_bullet_parry":off, "weapon_charge":off,
                    "grenade_rain":off, "football":off,
                    "death_explosion":{"properties":{"t":{"const":0},"ct":{"const":0}}}
                }}
            }
        }]),
    );
}

pub(super) fn recipe_map(schema: &mut Schema) {
    if let Some(map) = schema
        .get_mut("anyOf")
        .and_then(|branches| branches.get_mut(0))
        .and_then(serde_json::Value::as_object_mut)
    {
        map.insert("propertyNames".into(), serde_json::json!({"pattern":"^[A-Za-z0-9_-]+$"}));
        if let Some(items) = map.get_mut("additionalProperties").and_then(serde_json::Value::as_object_mut) {
            items.insert("minItems".into(), 1.into());
        }
    }
}

pub(crate) fn target_control_requires_effect(schema: &mut Schema) {
    schema.insert(
        "anyOf".into(),
        serde_json::json!([{"required":["hold"]},{"required":["strike_window_seconds"]}]),
    );
}

pub(crate) fn hold_requires_restriction(schema: &mut Schema) {
    schema.insert(
        "anyOf".into(),
        serde_json::json!([{"properties":{"movement":{"const":true}}},{"properties":{"fire":{"const":true}}}]),
    );
}

pub(crate) fn positive(schema: &mut Schema) {
    schema.insert("exclusiveMinimum".into(), 0.into());
}

pub(crate) fn nonnegative_override(schema: &mut Schema) {
    schema.insert("minimum".into(), 0.into());
}

pub(super) fn fov(schema: &mut Schema) {
    schema.insert("minimum".into(), 1.into());
    schema.insert("maximum".into(), 179.into());
}

pub(super) fn movement_multiplier(schema: &mut Schema) {
    schema.insert("exclusiveMinimum".into(), 0.into());
    schema.insert("maximum".into(), 10.into());
}

fn attribute_range(schema: &mut Schema, min: i32, max: i32) {
    let bounds = serde_json::json!({"minimum": min, "maximum": max});
    schema.insert(
        "allOf".into(),
        serde_json::json!([{
            "minimum":min,"maximum":max,"properties":{"min":bounds,"max":bounds}
        }]),
    );
}

pub(super) fn health(schema: &mut Schema) {
    attribute_range(schema, 1, crate::MAX_SETTLED_HEALTH);
}
pub(super) fn armor(schema: &mut Schema) {
    attribute_range(schema, 0, crate::MAX_NATIVE_ARMOR);
}

pub(super) fn periodic_setting(schema: &mut Schema) {
    schema.insert("required".into(), serde_json::json!(["interval_seconds"]));
    schema.insert(
        "oneOf".into(),
        serde_json::json!([
            {"required":["values"],"properties":{"min":false,"max":false}},
            {"required":["min","max"],"properties":{"values":false}},
        ]),
    );
}

pub(super) fn respawn_timing(schema: &mut Schema) {
    schema.insert("not".into(), serde_json::json!({"required":["delay_seconds","wave_seconds"]}));
}
