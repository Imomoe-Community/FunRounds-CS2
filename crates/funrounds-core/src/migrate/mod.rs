// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

//! In-memory migration of a v1 JSONC configuration set. Output is formatted JSON,
//! which can be saved as JSONC.

mod mode;
mod presets;
mod rules;
#[cfg(test)]
mod tests;

use crate::{
    Config, TextBundle,
    config::load::{Document, compare_filenames},
    v2,
};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::{Path, PathBuf},
};

type Object = Map<String, Value>;

pub const MAIN_PATH: &str = "funrounds.jsonc";
pub const PRESETS_PATH: &str = "presets/01-extracted.jsonc";
pub const WORLD_PRESETS_PATH: &str = "world_presets/01-mutators.jsonc";

/// Fragment names may be bare filenames or use their respective directory prefix.
pub struct MigrateInput<'a> {
    pub main_path: &'a str,
    pub main_source: &'a str,
    pub modes: Vec<(String, String)>,
    pub i18n: Option<Vec<(String, String)>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MigrateOptions {
    pub allow_v2_numeric_stacking: bool,
    pub allow_i18n_fallback: bool,
    pub emit_schema_pointers: bool,
}

impl Default for MigrateOptions {
    fn default() -> Self {
        Self {
            allow_v2_numeric_stacking: false,
            allow_i18n_fallback: false,
            emit_schema_pointers: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigrateWarning {
    pub mode: String,
    pub stat: &'static str,
    pub reason: &'static str,
}

impl fmt::Display for MigrateWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "mode {:?}: {}: {}; v2 will multiply these values", self.mode, self.stat, self.reason)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MigrateError {
    InvalidV1(String),
    NumericStacking(MigrateWarning),
    InvalidV2(String),
}

impl fmt::Display for MigrateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidV1(reason) => write!(f, "invalid v1 configuration: {reason}"),
            Self::InvalidV2(reason) => write!(f, "migrated configuration failed v2 validation: {reason}"),
            Self::NumericStacking(warning) => write!(f, "{warning}; pass --allow-v2-numeric-stacking to accept the behavior change"),
        }
    }
}

impl std::error::Error for MigrateError {}

impl From<MigrateError> for String {
    fn from(error: MigrateError) -> Self {
        error.to_string()
    }
}

#[derive(Debug)]
pub struct MigratedConfigSet {
    pub main: String,
    pub presets: String,
    pub world_presets: String,
    pub modes: Vec<(String, String)>,
    pub i18n: Vec<(String, String)>,
    pub warnings: Vec<MigrateWarning>,
}

pub fn migrate_v1_set(input: &MigrateInput<'_>, options: &MigrateOptions) -> Result<MigratedConfigSet, MigrateError> {
    let mode_files = fragment_paths("modes", &input.modes)?;
    let main_path = Path::new(input.main_path);
    let (doc, raw) = Document::read(main_path, input.main_source).map_err(MigrateError::InvalidV1)?;
    let validation_main = validation_source(&doc, &raw, input.main_source, true)?;
    let defaults = &raw["defaults"];
    let mut fragments = Vec::with_capacity(mode_files.len() + 1);
    let mut validation_files = Vec::with_capacity(mode_files.len());
    fragments.push((None, rows(&raw["modes"]).to_vec()));
    for (path, source) in mode_files {
        let (doc, value) = Document::read(Path::new(&path), &source).map_err(MigrateError::InvalidV1)?;
        let validation = validation_source(&doc, &value, &source, false)?;
        validation_files.push((PathBuf::from(&path), validation.into_owned()));
        let modes = if value.is_array() { &value } else { &value["modes"] };
        fragments.push((Some(path), rows(modes).to_vec()));
    }

    let config = Config::parse_set(main_path, &validation_main, validation_files).map_err(MigrateError::InvalidV1)?;
    let resolved: BTreeMap<_, _> = config.modes.iter().map(|mode| (mode.id.as_str(), mode)).collect();
    let mut extracted = presets::Extracted::new(&raw, &config);
    let mut warnings = Vec::new();
    for (_, modes) in &mut fragments {
        for value in modes {
            let v1 = resolved[value["id"].as_str().expect("validated mode identity")];
            let mut migrated = mode::convert(v1, value, defaults, false, config.chicken.is_some());
            extracted.distribute(v1, value, defaults, &mut migrated, options, &mut warnings)?;
            *value = migrated;
        }
    }

    let mut main = json!({"schema_version": 2});
    for key in [
        "logging",
        "i18n",
        "hostage_rescue_compat",
        "prices",
        "chicken",
        "weapon_groups",
        "quick_defuse",
        "choice_card",
    ] {
        if let Some(value) = raw.get(key) {
            main[key] = value.clone();
        }
    }
    main["night_vision"] = raw.get("night_vision").cloned().unwrap_or_else(|| json!({}));
    // A v2 mode can only inherit fields that all projected modes agree on.
    // Hoist indivisible policies such as draws and timers as units.
    let defaults_source = if defaults.is_null() { json!({}) } else { defaults.clone() };
    let groups = raw.get("weapon_groups").map_or_else(BTreeMap::new, |groups| {
        serde_json::from_value(groups.clone()).expect("validated weapon groups")
    });
    let common = crate::config::load::migration_defaults(defaults_source, groups)
        .map(|baseline| mode::project(&baseline, &Value::Null, defaults, false, config.chicken.is_some()));
    main["defaults"] = factor_defaults(&mut fragments, common.as_ref());
    let healthshot = config.healthshot.map(|value| {
        json!({
            "heal_base_fraction": value.heal_base_fraction, "cap_base_multiple": value.cap_base_multiple,
        })
    });
    if let Some(value) = &healthshot {
        main["defaults"]["base"]["mechanisms"]["healthshot"] = value.clone();
    }
    if let Some(warmup) = &config.warmup {
        let mut migrated = mode::convert(&warmup.mode, &raw["warmup"], &Value::Null, true, config.chicken.is_some());
        migrated["enabled"] = json!(warmup.enabled);
        if let Some(value) = healthshot {
            migrated["base"]["mechanisms"]["healthshot"] = value;
        }
        main["warmup"] = migrated;
    }
    let mut parts = fragments.into_iter();
    let (_, inline) = parts.next().expect("main mode list is always present");
    if raw.get("modes").is_some() {
        main["modes"] = json!(inline);
    }
    let modes = parts
        .map(|(path, modes)| (path.expect("mode fragment path"), fragment("modes", json!(modes), options)))
        .collect();
    let i18n = input
        .i18n
        .as_ref()
        .map(|files| {
            fragment_paths("i18n", files)?
                .into_iter()
                .map(|(path, source)| {
                    let (_, mut catalog) = Document::read(Path::new(&path), &source).map_err(MigrateError::InvalidV1)?;
                    if let Some(object) = catalog.as_object_mut() {
                        object.remove("$schema");
                        if options.emit_schema_pointers {
                            catalog["$schema"] = json!("../schemas/i18n.schema.json");
                        }
                    }
                    Ok((path, encode(&catalog)))
                })
                .collect::<Result<Vec<_>, _>>()
        })
        .transpose()?
        .unwrap_or_default();

    if options.emit_schema_pointers {
        main["$schema"] = json!("schemas/funrounds.schema.json");
    }
    let output = MigratedConfigSet {
        main: encode(&main),
        presets: fragment("presets", Value::Object(extracted.personal), options),
        world_presets: fragment("world_presets", Value::Object(extracted.world), options),
        modes,
        i18n,
        warnings,
    };
    let v2 = output.parse().map_err(MigrateError::InvalidV2)?;
    let catalogs = output
        .i18n
        .iter()
        .map(|(path, source)| {
            let language = Path::new(path)
                .file_stem()
                .and_then(|name| name.to_str())
                .expect("validated catalog filename");
            (language.to_owned(), PathBuf::from(path), source.clone())
        })
        .collect();
    let bundle = TextBundle::parse_catalogs(&v2.default_language, catalogs).map_err(MigrateError::InvalidV2)?;
    bundle.validate_v2_config(&v2).map_err(MigrateError::InvalidV2)?;
    if input.i18n.is_some() && !options.allow_i18n_fallback {
        bundle.validate_v2_complete_catalogs(&v2).map_err(MigrateError::InvalidV2)?;
    }
    Ok(output)
}

impl MigratedConfigSet {
    pub fn parse(&self) -> Result<v2::Config, String> {
        v2::Config::parse_set(
            MAIN_PATH,
            &self.main,
            vec![(PRESETS_PATH.into(), self.presets.clone())],
            vec![(WORLD_PRESETS_PATH.into(), self.world_presets.clone())],
            paths(&self.modes),
        )
    }
}

fn fragment_paths(directory: &str, files: &[(String, String)]) -> Result<Vec<(String, String)>, MigrateError> {
    let prefix = format!("{directory}/");
    let mut names = BTreeSet::new();
    let mut files = files
        .iter()
        .map(|(path, source)| {
            let normalized = path.replace('\\', "/");
            let name = normalized.strip_prefix(&prefix).unwrap_or(&normalized);
            let valid_extension = name
                .rsplit_once('.')
                .is_some_and(|(stem, ext)| !stem.is_empty() && ext.eq_ignore_ascii_case("jsonc"));
            if name.contains(['/', ':']) || !valid_extension || !names.insert(name.to_ascii_lowercase()) {
                return Err(MigrateError::InvalidV1(format!(
                    "{path:?}: expected a unique {directory}/*.jsonc filename"
                )));
            }
            Ok((format!("{directory}/{name}"), source.clone()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    files.sort_by(|(a, _), (b, _)| compare_filenames(Path::new(a), Path::new(b)));
    Ok(files)
}

// The migration spec accepts these two spellings beyond the v1 runtime's wire
// types. Normalize them only for v1 validation, keeping the original AST for projection.
fn validation_source<'a>(doc: &Document<'_>, raw: &Value, original: &'a str, main: bool) -> Result<std::borrow::Cow<'a, str>, MigrateError> {
    use std::borrow::Cow;
    let mut cleaned = Cow::Borrowed(raw);
    let mut check = |prefix: &str| {
        let weapons = format!("{prefix}/loadout/weapons");
        let field = format!("{weapons}/per_player");
        if let Some(value) = raw.pointer(&field) {
            let Some(per_player) = value.as_bool() else {
                return Err(MigrateError::InvalidV1(doc.error(&field, "expected a boolean")));
            };
            if per_player && raw.pointer(&format!("{weapons}/per_spawn")) == Some(&Value::Bool(true)) {
                return Err(MigrateError::InvalidV1(doc.error(&field, "choose per_player or per_spawn, not both")));
            }
            cleaned
                .to_mut()
                .pointer_mut(&weapons)
                .and_then(Value::as_object_mut)
                .expect("weapons object")
                .remove("per_player");
        }
        for key in ["periodic_speed", "periodic_gravity"] {
            let field = format!("{prefix}/movement/{key}");
            if raw.pointer(&field).and_then(Value::as_str) == Some("legacy") {
                *cleaned.to_mut().pointer_mut(&field).expect("configured periodic setting") = json!(true);
            }
        }
        Ok(())
    };
    if main {
        check("/defaults")?;
        check("/warmup")?;
    }
    let (modes, prefix) = if raw.is_array() { (raw, "") } else { (&raw["modes"], "/modes") };
    for index in 0..rows(modes).len() {
        check(&format!("{prefix}/{index}"))?;
    }
    Ok(match cleaned {
        Cow::Borrowed(_) => Cow::Borrowed(original),
        Cow::Owned(value) => Cow::Owned(encode(&value)),
    })
}

fn paths(files: &[(String, String)]) -> Vec<(PathBuf, String)> {
    files.iter().map(|(path, source)| (path.into(), source.clone())).collect()
}

fn fragment(key: &str, content: Value, options: &MigrateOptions) -> String {
    if options.emit_schema_pointers {
        encode(&json!({"$schema": format!("../schemas/{key}.schema.json"), key: content}))
    } else {
        encode(&content)
    }
}

fn encode(value: &Value) -> String {
    // JSON values cannot fail to serialize to a String.
    serde_json::to_string_pretty(value).expect("serializable JSON value") + "\n"
}

fn rows(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn factor_defaults(fragments: &mut [(Option<String>, Vec<Value>)], common: Option<&Value>) -> Value {
    let mut modes: Vec<_> = fragments.iter_mut().flat_map(|(_, modes)| modes.iter_mut()).collect();
    let mut defaults = json!({"world": {}, "base": {"mechanisms": {}}});
    let Some(common) = common else { return defaults };
    for (key, value) in common["world"].as_object().expect("projected world") {
        hoist(&mut modes, &mut defaults, &["world"], key, value);
    }
    for (section, value) in common["base"].as_object().expect("projected base") {
        if let Value::Object(fields) = value {
            for (key, value) in fields {
                // A loadout's weapon plan and its replace marker are inseparable.
                if section != "loadout" || !matches!(key.as_str(), "weapons" | "weapons_policy") {
                    hoist(&mut modes, &mut defaults, &["base", section], key, value);
                }
            }
        }
    }
    // Hoist a weapons plan and its replace policy together, without moving team overrides.
    let loadout = &common["base"]["loadout"];
    if loadout["weapons"].is_object() {
        hoist(&mut modes, &mut defaults, &["base", "loadout"], "weapons", &loadout["weapons"]);
        if defaults["base"]["loadout"].get("weapons").is_some() {
            hoist(
                &mut modes,
                &mut defaults,
                &["base", "loadout"],
                "weapons_policy",
                &loadout["weapons_policy"],
            );
        }
    }
    defaults
}

fn hoist(modes: &mut [&mut Value], defaults: &mut Value, path: &[&str], key: &str, value: &Value) {
    if modes
        .iter()
        .all(|mode| path.iter().fold(&**mode, |node, part| &node[*part]).get(key) == Some(value))
    {
        let target = path.iter().fold(defaults, |node, part| &mut node[*part]);
        target[key] = value.clone();
        for mode in modes {
            path.iter()
                .fold(&mut **mode, |node, part| &mut node[*part])
                .as_object_mut()
                .expect("projected section")
                .remove(key);
        }
    }
}

/// Look up a v1 leaf that replaces (rather than patches) the corresponding default.
fn leaf<'a>(raw: &'a Value, defaults: &'a Value, path: &str) -> Option<&'a Value> {
    raw.pointer(path).or_else(|| defaults.pointer(path))
}

fn put(target: &mut Value, key: &str, value: Option<Value>) {
    if let Some(value) = value {
        target[key] = value;
    }
}

fn range(min: f32, max: f32, weight: u32) -> Value {
    json!({"min": min, "max": max, "weight": weight})
}
