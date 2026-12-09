// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::load::{MainConfigInput, ModesFragmentInput, PresetsFragmentInput, WorldPresetsFragmentInput};
use crate::text::CatalogInput;
use schemars::{JsonSchema, Schema, generate::SchemaSettings};

pub fn config_schemas() -> [(&'static str, String); 5] {
    fn generate<T: JsonSchema>() -> String {
        let schema = SchemaSettings::draft2020_12()
            .for_deserialize()
            .into_generator()
            .into_root_schema_for::<T>();
        let schema = serde_json::to_value(schema).expect("v2 schema is serializable");
        format!("{}\n", serde_json::to_string_pretty(&schema).expect("v2 schema is serializable"))
    }
    [
        ("funrounds.schema.json", generate::<MainConfigInput>()),
        ("presets.schema.json", generate::<PresetsFragmentInput>()),
        ("world_presets.schema.json", generate::<WorldPresetsFragmentInput>()),
        ("modes.schema.json", generate::<ModesFragmentInput>()),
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

pub(crate) fn positive(schema: &mut Schema) {
    schema.insert("exclusiveMinimum".into(), 0.into());
}
