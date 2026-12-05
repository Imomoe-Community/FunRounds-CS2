// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{resolve::*, *};
use jsonc_parser::{CollectOptions, ParseOptions, ast, common::Ranged};
use serde::de::{self, DeserializeOwned, value};
use serde_json::Value;
use std::{
    cmp::Ordering,
    fs, io,
    path::{Path, PathBuf},
};

pub(crate) fn pointer(parent: &str, key: &str) -> String {
    format!("{parent}/{}", key.replace('~', "~0").replace('/', "~1"))
}

pub(crate) struct Document<'a> {
    file: &'a Path,
    source: &'a str,
    spans: BTreeMap<String, usize>,
}

impl<'a> Document<'a> {
    pub(crate) fn read(file: &'a Path, source: &'a str) -> Result<(Self, Value), String> {
        let source = source.strip_prefix('\u{feff}').unwrap_or(source);
        let mut document = Self {
            file,
            source,
            spans: BTreeMap::new(),
        };
        let options = ParseOptions {
            allow_comments: true,
            allow_trailing_commas: true,
            allow_loose_object_property_names: false,
            allow_missing_commas: false,
            allow_single_quoted_strings: false,
            allow_hexadecimal_numbers: false,
            allow_unary_plus_numbers: false,
            allow_bare_decimal_point_numbers: false,
            allow_non_finite_numbers: false,
            allow_extended_string_escapes: false,
        };
        let value = jsonc_parser::parse_to_ast(source, &CollectOptions::default(), &options)
            .map_err(|e| format!("{}:{}:{}#: {}", file.display(), e.line_display(), e.column_display(), e.kind()))?
            .value
            .ok_or_else(|| document.error("", "expected a JSONC document"))?;
        let value = document.convert(value, "")?;
        Ok((document, value))
    }

    fn convert(&mut self, node: ast::Value<'_>, at: &str) -> Result<Value, String> {
        self.spans.insert(at.to_owned(), node.start());
        match node {
            ast::Value::Object(object) => {
                let mut map = serde_json::Map::new();
                for property in object.properties {
                    let key = property.name.as_str();
                    let path = pointer(at, key);
                    if map.contains_key(key) {
                        self.spans.insert(path.clone(), property.name.start());
                        return Err(self.error(&path, "duplicate property"));
                    }
                    let val = self.convert(property.value, &path)?;
                    map.insert(key.to_owned(), val);
                }
                Ok(Value::Object(map))
            }
            ast::Value::Array(array) => array
                .elements
                .into_iter()
                .enumerate()
                .map(|(index, value)| self.convert(value, &pointer(at, &index.to_string())))
                .collect::<Result<Vec<_>, _>>()
                .map(Value::Array),
            ast::Value::NumberLit(n) => serde_json::from_str(n.value).map_err(|_| self.error(at, "invalid or out-of-range JSON number")),
            ast::Value::StringLit(s) => {
                // Recheck string tokens against JSON itself, including control characters.
                serde_json::from_str(&self.source[s.range.start..s.range.end]).map_err(|_| self.error(at, "invalid JSON string"))
            }
            ast::Value::NullKeyword(_) => Ok(Value::Null),
            ast::Value::BooleanLit(b) => Ok(Value::Bool(b.value)),
        }
    }

    pub(crate) fn location(&self, at: &str) -> String {
        let mut token = at;
        loop {
            if let Some(&offset) = self.spans.get(token) {
                let before = &self.source[..offset];
                let line = before.bytes().filter(|&c| c == b'\n').count() + 1;
                let column = before.rsplit('\n').next().unwrap_or_default().chars().count() + 1;
                return format!("{}:{line}:{column}#{at}", self.file.display());
            }
            let Some((parent, _)) = token.rsplit_once('/') else {
                return format!("{}#{at}", self.file.display());
            };
            token = parent;
        }
    }

    pub(crate) fn error(&self, at: &str, reason: impl std::fmt::Display) -> String {
        format!("{}: {reason}", self.location(at))
    }

    fn decode_at<T: DeserializeOwned>(&self, at: &str, value: Value) -> Result<T, String> {
        serde_path_to_error::deserialize(value).map_err(|error| {
            let mut at = at.to_owned();
            for segment in error.path() {
                use serde_path_to_error::Segment;
                at = match segment {
                    Segment::Map { key } => pointer(&at, key),
                    Segment::Seq { index } => pointer(&at, &index.to_string()),
                    Segment::Enum { .. } | Segment::Unknown => at,
                };
            }
            let message = error.inner().to_string();
            for prefix in ["unknown field ", "missing field "] {
                if let Some(key) = message
                    .strip_prefix(prefix)
                    .and_then(|s| s.strip_prefix('\u{60}'))
                    .and_then(|s| s.split('\u{60}').next())
                {
                    at = pointer(&at, key);
                    break;
                }
            }
            self.error(&at, message)
        })
    }

    pub(crate) fn decode<T: DeserializeOwned>(&self, value: Value) -> Result<T, String> {
        self.decode_at("", value)
    }
}

/// Decode a standalone JSONC document under the same syntax rules as the configuration files.
pub fn decode_jsonc<T: DeserializeOwned>(source: &str) -> Result<T, String> {
    let (document, value) = Document::read(Path::new("<jsonc>"), source)?;
    document.decode(value)
}

pub(crate) fn deserialize_override<'de, D, T>(deserializer: D) -> Result<OptionalOverride<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct Override<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> de::Visitor<'de> for Override<T> {
        type Value = OptionalOverride<T>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a setting value, false, or null")
        }
        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(OptionalOverride::Clear(false))
        }
        fn visit_bool<E: de::Error>(self, v: bool) -> Result<Self::Value, E> {
            if v {
                Err(E::custom("only false or null clears this setting"))
            } else {
                self.visit_unit()
            }
        }
        fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
            T::deserialize(value::I64Deserializer::new(v)).map(OptionalOverride::Value)
        }
        fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
            T::deserialize(value::U64Deserializer::new(v)).map(OptionalOverride::Value)
        }
        fn visit_f64<E: de::Error>(self, v: f64) -> Result<Self::Value, E> {
            T::deserialize(value::F64Deserializer::new(v)).map(OptionalOverride::Value)
        }
        fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
            T::deserialize(value::StrDeserializer::new(v)).map(OptionalOverride::Value)
        }
        fn visit_map<A: de::MapAccess<'de>>(self, v: A) -> Result<Self::Value, A::Error> {
            T::deserialize(value::MapAccessDeserializer::new(v)).map(OptionalOverride::Value)
        }
        fn visit_seq<A: de::SeqAccess<'de>>(self, v: A) -> Result<Self::Value, A::Error> {
            T::deserialize(value::SeqAccessDeserializer::new(v)).map(OptionalOverride::Value)
        }
    }
    deserializer.deserialize_any(Override(std::marker::PhantomData))
}

pub(super) fn parse(source: &str) -> Result<Config, String> {
    load_set(Path::new("<config>"), source, Vec::new())
}

pub(super) fn load(path: &Path) -> Result<Config, String> {
    let source = read_file(path)?;
    let paths = jsonc_files(&path.with_file_name("modes"))?;
    let fragments = paths.into_iter().map(|p| read_file(&p).map(|s| (p, s))).collect::<Result<Vec<_>, _>>()?;
    load_set(path, &source, fragments)
}

fn read_file(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| format!("{}#: {error}", path.display()))
}

pub(crate) fn jsonc_files(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{}#: {error}", dir.display())),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let path = entry.map_err(|e| format!("{}#: {e}", dir.display()))?.path();
        if path.file_name().and_then(|name| name.to_str()).is_some()
            && path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("jsonc"))
            && fs::metadata(&path).map_or(true, |meta| meta.is_file())
        {
            paths.push(path);
        }
    }
    paths.sort_by(|a, b| natural(a.file_name().unwrap().to_str().unwrap(), b.file_name().unwrap().to_str().unwrap()));
    Ok(paths)
}

fn natural(a: &str, b: &str) -> Ordering {
    let mut left = a.as_bytes().chunk_by(|x, y| x.is_ascii_digit() == y.is_ascii_digit());
    let mut right = b.as_bytes().chunk_by(|x, y| x.is_ascii_digit() == y.is_ascii_digit());
    loop {
        match (left.next(), right.next()) {
            (Some(l), Some(r)) => {
                let order = if l[0].is_ascii_digit() && r[0].is_ascii_digit() {
                    let trim = |run: &[u8]| run.iter().take_while(|&&c| c == b'0').count();
                    let l = &l[trim(l)..];
                    let r = &r[trim(r)..];
                    l.len().cmp(&r.len()).then_with(|| l.cmp(r))
                } else {
                    l.iter().map(u8::to_ascii_lowercase).cmp(r.iter().map(u8::to_ascii_lowercase))
                };
                if order != Ordering::Equal {
                    return order;
                }
            }
            (None, None) => return a.cmp(b),
            (Some(_), None) => return Ordering::Greater,
            (None, Some(_)) => return Ordering::Less,
        }
    }
}

fn load_set(path: &Path, source: &str, fragments: Vec<(PathBuf, String)>) -> Result<Config, String> {
    let (main, value) = Document::read(path, source)?;
    let MainInput {
        logging,
        hostage_rescue_compat,
        prices,
        chicken,
        healthshot,
        night_vision,
        boss_abilities,
        mut defaults,
        weapon_groups,
        mutator_pools,
        warmup,
        modes,
        i18n,
        ..
    } = main.decode(value)?;
    if logging.retention_days == 0 {
        return Err(main.error("/logging/retention_days", "must be at least one calendar day"));
    }
    for (name, items) in &weapon_groups {
        if let Some((index, item)) = items.iter().enumerate().find(|(_, item)| !supported_equipment_id(item)) {
            return Err(main.error(&format!("{}/{index}", pointer("/weapon_groups", name)), equipment_input_error(name, item)));
        }
    }
    for (name, items) in &mutator_pools {
        if let Some(index) = (0..items.len()).find(|&index| items[..index].contains(&items[index])) {
            return Err(main.error(
                &format!("{}/{index}", pointer("/mutator_pools", name)),
                format!("duplicate mutator {}", items[index]),
            ));
        }
    }
    let mutator_defaults = std::mem::take(&mut defaults.mutators)
        .resolve(None, &mutator_pools)
        .map_err(|e| semantic_error(&main, "/defaults", None, &e))?;
    let defaults = ModeSettings::from(defaults);
    defaults
        .validate_native_effect_inputs()
        .and_then(|()| defaults.validate_loadout(&weapon_groups))
        .map_err(|e| semantic_error(&main, "/defaults", None, &e))?;
    let warmup = warmup
        .map(|warmup| warmup.into_config(&weapon_groups))
        .transpose()
        .map_err(|e| semantic_error(&main, "/warmup", None, &e))?;
    let chicken = chicken.map(ChickenInput::resolve).transpose().map_err(|e| main.error("/chicken", e))?;
    let healthshot = healthshot
        .map(HealthshotInput::resolve)
        .transpose()
        .map_err(|e| main.error("/healthshot", e))?;
    let night_vision = night_vision
        .0
        .map_or_else(|| Ok(Some(NightVisionSettings::default())), NightVisionInput::resolve)
        .map_err(|e| main.error("/night_vision", e))?;
    let boss_abilities = boss_abilities
        .map(BossAbilities::resolve)
        .transpose()
        .map_err(|e| main.error("/boss_abilities", e))?;
    let default_language = i18n.default_language;
    text::validate_language(&default_language).map_err(|e| main.error("/i18n/default_language", e))?;

    let mut rows = Vec::new();
    let mut ids = BTreeMap::new();
    let mut origins = Vec::new();
    let mut documents = Vec::new();
    let inline_count = modes.len();
    fn append(
        rows: &mut Vec<Mode>,
        origins: &mut Vec<(String, String)>,
        ids: &mut BTreeMap<String, String>,
        doc: &Document<'_>,
        at: &str,
        modes: Vec<ModeInput>,
        group: &ResolveModes<'_>,
    ) -> Result<(), String> {
        for (index, mut input) in modes.into_iter().enumerate() {
            let at = format!("{at}/{index}");
            let id_path = format!("{at}/id");
            if input.id.is_empty() || !input.id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-') {
                return Err(doc.error(&id_path, "mode id must contain ASCII letters, digits, '_' or '-'"));
            }
            if let Some(first) = ids.insert(input.id.clone(), doc.location(&id_path)) {
                return Err(doc.error(&id_path, format!("duplicate mode ID {:?}; first declared at {first}", input.id)));
            }
            let mutators = std::mem::take(&mut input.mutators)
                .resolve(Some(group.mutator_defaults), group.mutator_pools)
                .and_then(super::mutators::Rules::finish)
                .map_err(|e| semantic_error(doc, &at, Some(group.main), &e))?;
            let input = ModeSettings::from(input);
            let owner = input.id.clone().expect("mode identity is required by the wire type");
            let mut mode = input
                .into_mode(group.defaults, group.weapons)
                .map_err(|e| semantic_error(doc, &at, Some(group.main), &e))?;
            (mode.mutators.all, mode.mutators.solo) = mutators;
            if mode.boss_evolution.is_some() || mode.boss_battle.is_some() {
                mode.boss_abilities = Some(group.boss.clone().ok_or_else(|| {
                    group.main.error(
                        "/boss_abilities",
                        "boss_evolution and boss_battle require boss_abilities with positive weight",
                    )
                })?);
            }
            origins.push((owner, at));
            rows.push(mode);
        }
        Ok(())
    }
    struct ResolveModes<'a> {
        main: &'a Document<'a>,
        weapons: &'a BTreeMap<String, Vec<String>>,
        mutator_pools: &'a super::mutators::MutatorPools,
        mutator_defaults: &'a super::mutators::Rules,
        defaults: &'a ModeSettings,
        boss: &'a Option<BossAbilities>,
    }
    let group = ResolveModes {
        main: &main,
        weapons: &weapon_groups,
        mutator_pools: &mutator_pools,
        mutator_defaults: &mutator_defaults,
        defaults: &defaults,
        boss: &boss_abilities,
    };
    append(&mut rows, &mut origins, &mut ids, &main, "/modes", modes, &group)?;
    documents.extend(std::iter::repeat_n(0, inline_count));
    let mut fragment_docs = Vec::new();
    for (path, source) in &fragments {
        let (doc, value) = Document::read(path, source)?;
        let (modes, at) = match doc.decode(value)? {
            ModeFragmentInput::Array(modes) => (modes, ""),
            ModeFragmentInput::Object(fragment) => (fragment.modes, "/modes"),
        };
        documents.extend(std::iter::repeat_n(fragment_docs.len() + 1, modes.len()));
        append(&mut rows, &mut origins, &mut ids, &doc, at, modes, &group)?;
        fragment_docs.push(doc);
    }
    let config = Config {
        default_language,
        logging,
        hostage_rescue_compat: hostage_rescue_compat.0.unwrap_or(false),
        hostage_rescue_compat_configured: hostage_rescue_compat.0.is_some(),
        prices,
        warmup,
        chicken,
        healthshot,
        night_vision,
        modes: rows,
    };
    config.validate().map_err(|e| {
        if let Some((index, (_, at))) = origins
            .iter()
            .enumerate()
            .find(|(_, (id, _))| e.strip_prefix(id).is_some_and(|e| e.starts_with(':')))
        {
            let doc = documents[index].checked_sub(1).map_or(&main, |i| &fragment_docs[i]);
            semantic_error(doc, at, Some(&main), &e)
        } else if e.starts_with("warmup:") {
            semantic_error(&main, "/warmup", None, &e)
        } else {
            main.error("/modes", e)
        }
    })?;
    Ok(config)
}

fn semantic_error(doc: &Document<'_>, base: &str, main: Option<&Document<'_>>, reason: &str) -> String {
    // Keep source locations for both sides of a conflict. Validator messages
    // use the resolved field names; translate the few renamed wire leaves here.
    let (_, message) = reason.split_once(": ").unwrap_or(("", reason));
    let message = message
        .replace("view recoil", "view_scale")
        .replace("recoil_view", "view_scale")
        .replace("ground reverse acceleration", "ground_reverse")
        .replace("ground acceleration", "ground_acceleration")
        .replace("friendly fire scale", "friendly_fire_scale")
        .replace("fall damage scale", "fall_damage_scale")
        .replace("time scale", "time_scale")
        .replace("buy time", "buy_time")
        .replace("taser charge", "taser_charge")
        .replace("FOV", "fov");
    let paths = |document: &Document<'_>, base: &str| {
        let prefix = format!("{base}/");
        document
            .spans
            .keys()
            .filter(|path| path.starts_with(&prefix))
            .filter_map(|path| {
                let key = path.rsplit('/').next().unwrap_or_default();
                message
                    .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .any(|word| word == key)
                    .then(|| (key.to_owned(), document.location(path)))
            })
            .collect::<BTreeMap<_, _>>()
    };
    let mut locations = main.map_or_else(BTreeMap::new, |main| paths(main, "/defaults"));
    locations.extend(paths(doc, base));
    if locations.is_empty() {
        doc.error(base, reason)
    } else {
        format!("{}: {reason}", locations.into_values().collect::<Vec<_>>().join(", "))
    }
}
