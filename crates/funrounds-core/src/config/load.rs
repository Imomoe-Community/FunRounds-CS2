// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
#[cfg(test)]
use crate::jsonc::jsonc_files;
pub(crate) use crate::jsonc::{Document, compare_filenames, pointer};
pub(crate) use crate::shared_config::{equipment_input_error, supported_equipment_id};
use serde::de::{self, value};
use serde_json::Value;
#[cfg(test)]
use std::fs;
use std::path::{Path, PathBuf};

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

impl Config {
    /// Parse a main JSONC document and its mode fragments without reading the filesystem.
    /// Inline modes come first, followed by fragments in natural filename order.
    pub fn parse_set(main_path: impl AsRef<Path>, source: &str, mut fragments: Vec<(PathBuf, String)>) -> Result<Self, String> {
        fragments.sort_by(|(a, _), (b, _)| compare_filenames(a, b));
        load_set(main_path.as_ref(), source, fragments)
    }
}

#[cfg(test)]
pub(super) fn load(path: &Path) -> Result<Config, String> {
    let source = read_file(path)?;
    let paths = jsonc_files(&path.with_file_name("modes"))?;
    let fragments = paths.into_iter().map(|p| read_file(&p).map(|s| (p, s))).collect::<Result<Vec<_>, _>>()?;
    load_set(path, &source, fragments)
}

#[cfg(test)]
fn read_file(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| format!("{}#: {error}", path.display()))
}

/// Project inheritable defaults without the context-dependent grant and pool checks.
/// A standalone projection can be incomplete, for example an upgrade pool supplied by each mode.
pub(crate) fn migration_defaults(value: Value, groups: BTreeMap<String, Vec<String>>) -> Option<Mode> {
    let defaults: DefaultsInput = serde_json::from_value(value).ok()?;
    ModeSettings {
        id: Some("defaults".into()),
        enabled: Some(true),
        name: Some("Defaults".into()),
        description: Some("Defaults".into()),
        ..ModeSettings::default()
    }
    .into_mode(&ModeSettings::from(defaults), &groups)
    .ok()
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
        quick_defuse,
        boss_abilities,
        ability_presets,
        choice_card,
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
    let preset_definitions = PresetDefinitions::new(&ability_presets).map_err(|e| main.error("/ability_presets", e))?;
    let ability_presets = preset_definitions.resolve().map_err(|e| main.error("/ability_presets", e))?;
    let choice_card = choice_card.0;
    if let Some(settings) = &choice_card {
        settings.validate().map_err(|e| main.error("/choice_card", e))?;
    }
    let mutator_defaults = std::mem::take(&mut defaults.mutators)
        .resolve(None, &mutator_pools, &ability_presets)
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
    let quick_defuse = quick_defuse
        .0
        .map_or(Ok(None), QuickDefuseInput::resolve)
        .map_err(|e| main.error("/quick_defuse", e))?;
    let boss_abilities = boss_abilities
        .map(|input| BossAbilities::resolve(input, &preset_definitions))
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
            if !valid_ascii_id(&input.id) {
                return Err(doc.error(&id_path, "mode id must contain ASCII letters, digits, '_' or '-'"));
            }
            if let Some(first) = ids.insert(input.id.clone(), doc.location(&id_path)) {
                return Err(doc.error(&id_path, format!("duplicate mode ID {:?}; first declared at {first}", input.id)));
            }
            let mutators = std::mem::take(&mut input.mutators)
                .resolve(Some(group.mutator_defaults), group.mutator_pools, group.presets)
                .and_then(super::mutators::Rules::finish)
                .map_err(|e| semantic_error(doc, &at, Some(group.main), &e))?;
            let vip = input
                .vip
                .0
                .take()
                .map(|vip| vip.resolve(group.presets))
                .transpose()
                .map_err(|e| semantic_error(doc, &at, Some(group.main), &e))?;
            let skill_pick = input
                .skill_pick
                .0
                .take()
                .map(|pick| pick.resolve(group.presets))
                .transpose()
                .map_err(|e| semantic_error(doc, &at, Some(group.main), &e))?;
            let input = ModeSettings::from(input);
            let owner = input.id.clone().expect("mode identity is required by the wire type");
            let mut mode = input
                .into_mode(group.defaults, group.weapons)
                .map_err(|e| semantic_error(doc, &at, Some(group.main), &e))?;
            (mode.mutators.all, mode.mutators.solo) = mutators;
            mode.vip = vip;
            mode.skill_pick = skill_pick;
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
        presets: &'a BTreeMap<String, AbilityGroup>,
    }
    let group = ResolveModes {
        main: &main,
        weapons: &weapon_groups,
        mutator_pools: &mutator_pools,
        mutator_defaults: &mutator_defaults,
        defaults: &defaults,
        boss: &boss_abilities,
        presets: &ability_presets,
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
        prices,
        warmup,
        chicken,
        healthshot,
        night_vision,
        quick_defuse,
        choice_card,
        ability_presets,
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
