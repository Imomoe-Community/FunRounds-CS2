// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::grants::{GrantChannel, GrantChannelInput, GrantPayload};
use super::pack::{
    CapabilityPack, CapabilityPackInput, PackNode, Preset, PresetInput, PresetNode, expand_all_presets, expand_dag, resolve_inline_pack,
};
use super::primitives::{validate_ascii_id, validate_one_line};
use super::rules::{RulesPolicy, compose_rules};
use super::validate::validate_config_with_origins;
use super::world::{WorldPreset, WorldPresetInput, WorldRules, WorldRulesPatch, resolve_pool_entries, resolve_world_rules};
use crate::jsonc::{Document, ErrorBag, compare_filenames, jsonc_files, pointer};
use crate::shared_config::{equipment_input_error, supported_equipment_id};
use crate::{CashPrices, ChickenConfig, ChoiceCardSettings, LoggingConfig, NightVisionSettings, QuickDefuseSettings, TextBundle};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default)]
pub(crate) struct OriginMap {
    pub(crate) presets: BTreeMap<String, String>,
    pub(crate) world_presets: BTreeMap<String, String>,
    pub(crate) defaults: Option<String>,
    pub(crate) warmup: Option<String>,
    pub(crate) modes: BTreeMap<String, String>,
}

pub const RESERVED_PRESET_IDS: [&str; 3] = ["$schema", "presets", "world_presets"];

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct DefaultsInputV2 {
    pub world: WorldRulesPatch,
    pub base: CapabilityPackInput,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct TeamsPatchInput {
    pub t: Option<CapabilityPackInput>,
    pub ct: Option<CapabilityPackInput>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct WarmupInputV2 {
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub world: WorldRulesPatch,
    pub base: CapabilityPackInput,
    #[serde(default)]
    pub teams: TeamsPatchInput,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ModeInputV2 {
    pub id: String,
    pub enabled: bool,
    pub name: Option<String>,
    pub name_key: Option<String>,
    pub description: Option<String>,
    pub description_key: Option<String>,
    #[serde(default)]
    pub world: WorldRulesPatch,
    #[serde(default)]
    pub base: CapabilityPackInput,
    #[serde(default)]
    pub teams: TeamsPatchInput,
    #[serde(default)]
    pub grants: Vec<GrantChannelInput>,
}

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct I18nSettingsV2 {
    pub default_language: String,
}

impl Default for I18nSettingsV2 {
    fn default() -> Self {
        Self {
            default_language: default_language(),
        }
    }
}

fn default_language() -> String {
    "zh-CN".into()
}
const fn default_true() -> bool {
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FalseLiteral;

impl<'de> Deserialize<'de> for FalseLiteral {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        if bool::deserialize(deserializer)? {
            Err(serde::de::Error::custom("expected false or a settings object"))
        } else {
            Ok(Self)
        }
    }
}

#[cfg(feature = "schema")]
impl schemars::JsonSchema for FalseLiteral {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "FalseLiteral".into()
    }
    fn schema_id() -> std::borrow::Cow<'static, str> {
        "v2::FalseLiteral".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(_generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({ "const": false })
    }
}

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum NightVisionInputV2 {
    Disabled(FalseLiteral),
    Settings(NightVisionSettings),
}

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum QuickDefuseInputV2 {
    Disabled(FalseLiteral),
    Settings(QuickDefuseSettings),
}

#[cfg(feature = "schema")]
fn schema_version_two(schema: &mut schemars::Schema) {
    schema.remove("minimum");
    schema.remove("format");
    schema.insert("const".into(), serde_json::json!(2));
}

#[cfg(feature = "schema")]
fn forbid_reserved_fragment_keys(schema: &mut schemars::Schema) {
    schema.insert(
        "propertyNames".into(),
        serde_json::json!({ "not": { "enum": ["$schema", "presets", "world_presets"] } }),
    );
}

#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct MainConfigInput {
    #[serde(rename = "$schema", default)]
    pub schema: Option<String>,
    #[cfg_attr(feature = "schema", schemars(transform = schema_version_two))]
    pub schema_version: u32,
    #[serde(default)]
    pub logging: LoggingConfig,
    #[serde(default)]
    pub i18n: I18nSettingsV2,
    #[serde(default)]
    pub hostage_rescue_compat: bool,
    #[serde(default)]
    pub prices: CashPrices,
    #[serde(default)]
    pub chicken: Option<ChickenInputV2>,
    #[serde(default)]
    pub night_vision: Option<NightVisionInputV2>,
    #[serde(default)]
    pub quick_defuse: Option<QuickDefuseInputV2>,
    #[serde(default)]
    pub choice_card: Option<ChoiceCardSettings>,
    #[serde(default)]
    pub weapon_groups: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(transform = forbid_reserved_fragment_keys))]
    pub presets: BTreeMap<String, PresetInput>,
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(transform = forbid_reserved_fragment_keys))]
    pub world_presets: BTreeMap<String, WorldPresetInput>,
    #[serde(default)]
    pub defaults: DefaultsInputV2,
    #[serde(default)]
    pub warmup: Option<WarmupInputV2>,
    #[serde(default)]
    pub modes: Vec<ModeInputV2>,
}

// Re-export / thin wrapper for ChickenInput deserialization into crate::ChickenConfig
#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(transparent)]
pub struct ChickenInputV2(pub(crate) crate::chicken::ChickenInput);

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PresetsWrapped {
    #[serde(rename = "$schema", default)]
    pub schema: Option<String>,
    #[cfg_attr(feature = "schema", schemars(transform = forbid_reserved_fragment_keys))]
    pub presets: BTreeMap<String, PresetInput>,
}

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum PresetsFragmentInput {
    Wrapped(PresetsWrapped),
    Bare(#[cfg_attr(feature = "schema", schemars(transform = forbid_reserved_fragment_keys))] BTreeMap<String, PresetInput>),
}

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct WorldPresetsWrapped {
    #[serde(rename = "$schema", default)]
    pub schema: Option<String>,
    #[cfg_attr(feature = "schema", schemars(transform = forbid_reserved_fragment_keys))]
    pub world_presets: BTreeMap<String, WorldPresetInput>,
}

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum WorldPresetsFragmentInput {
    Wrapped(WorldPresetsWrapped),
    Bare(#[cfg_attr(feature = "schema", schemars(transform = forbid_reserved_fragment_keys))] BTreeMap<String, WorldPresetInput>),
}

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ModesWrapped {
    #[serde(rename = "$schema", default)]
    pub schema: Option<String>,
    pub modes: Vec<ModeInputV2>,
}

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum ModesFragmentInput {
    Bare(Vec<ModeInputV2>),
    Wrapped(ModesWrapped),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TeamsPack {
    pub t: Option<CapabilityPack>,
    pub ct: Option<CapabilityPack>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mode {
    pub id: String,
    pub enabled: bool,
    pub name: String,
    pub description: String,
    pub name_key: Option<String>,
    pub description_key: Option<String>,
    pub world: WorldRules,
    pub defaults_base: CapabilityPack,
    pub base: CapabilityPack,
    pub teams: TeamsPack,
    pub grants: Vec<GrantChannel>,
}

impl Mode {
    /// The NativeBase reload policy is a single server-wide switch.
    pub fn allow_full_magazine_reload(&self) -> bool {
        self.base
            .loadout
            .allow_full_magazine_reload
            .or(self.defaults_base.loadout.allow_full_magazine_reload)
            .unwrap_or(false)
    }

    /// Team flash protection is a single server-wide switch.
    pub fn no_team_flash(&self) -> bool {
        self.base
            .mechanisms
            .no_team_flash
            .or(self.defaults_base.mechanisms.no_team_flash)
            .unwrap_or(false)
    }

    /// Resolve the display name for a client language, including server-default fallback.
    pub fn localized_name(&self, texts: &TextBundle, language: &str) -> Result<String, String> {
        texts.render_label(language, &self.name, self.name_key.as_deref())
    }

    /// Resolve the display description for a client language.
    pub fn localized_description(&self, texts: &TextBundle, language: &str) -> Result<String, String> {
        texts.render_label(language, &self.description, self.description_key.as_deref())
    }

    pub fn localized_chat(&self, texts: &TextBundle, language: &str) -> Result<[String; 5], String> {
        let id = texts.render(language, "mode.chat.id", &[("id", &self.id)])?;
        Ok([
            " \u{4}----------------------------------------".into(),
            format!(" \u{4}{}", self.localized_name(texts, language)?),
            format!(" \u{4}{id}"),
            format!(" \u{4}{}", self.localized_description(texts, language)?),
            " \u{4}----------------------------------------".into(),
        ])
    }

    pub fn localized_console(&self, texts: &TextBundle, language: &str) -> Result<String, String> {
        texts.render(
            language,
            "mode.console",
            &[("name", &self.localized_name(texts, language)?), ("id", &self.id)],
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WarmupConfig {
    pub enabled: bool,
    pub mode: Mode,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub schema_version: u32,
    pub default_language: String,
    pub logging: LoggingConfig,
    pub hostage_rescue_compat: bool,
    pub prices: CashPrices,
    pub chicken: Option<ChickenConfig>,
    pub night_vision: Option<NightVisionSettings>,
    pub quick_defuse: Option<QuickDefuseSettings>,
    pub choice_card: Option<ChoiceCardSettings>,
    pub weapon_groups: BTreeMap<String, Vec<String>>,
    pub presets: BTreeMap<String, Preset>,
    pub world_presets: BTreeMap<String, WorldPreset>,
    pub defaults_base: CapabilityPack,
    pub warmup: Option<WarmupConfig>,
    pub modes: Vec<Mode>,
}

impl Config {
    /// All selectable formal modes and the independent warmup configuration.
    pub fn active_modes(&self) -> impl Iterator<Item = &Mode> {
        self.modes
            .iter()
            .filter(|mode| mode.enabled)
            .chain(self.warmup.iter().filter(|warmup| warmup.enabled).map(|warmup| &warmup.mode))
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref();
        let main_source = fs::read_to_string(path).map_err(|e| format!("{}#: {e}", path.display()))?;
        let read_dir_files = |dir_name: &str| -> Result<Vec<(PathBuf, String)>, String> {
            let paths = jsonc_files(&path.with_file_name(dir_name))?;
            paths
                .into_iter()
                .map(|p| {
                    let s = fs::read_to_string(&p).map_err(|e| format!("{}#: {e}", p.display()))?;
                    Ok((p, s))
                })
                .collect()
        };
        let preset_files = read_dir_files("presets")?;
        let world_preset_files = read_dir_files("world_presets")?;
        let mode_files = read_dir_files("modes")?;
        Self::parse_set(path, &main_source, preset_files, world_preset_files, mode_files)
    }

    pub fn parse(source: &str) -> Result<Self, String> {
        Self::parse_set("<config>", source, Vec::new(), Vec::new(), Vec::new())
    }

    pub fn parse_set(
        main_path: impl AsRef<Path>,
        main_source: &str,
        mut preset_files: Vec<(PathBuf, String)>,
        mut world_preset_files: Vec<(PathBuf, String)>,
        mut mode_files: Vec<(PathBuf, String)>,
    ) -> Result<Self, String> {
        preset_files.sort_by(|(a, _), (b, _)| compare_filenames(a, b));
        world_preset_files.sort_by(|(a, _), (b, _)| compare_filenames(a, b));
        mode_files.sort_by(|(a, _), (b, _)| compare_filenames(a, b));

        let (main_doc, main_val) = Document::read(main_path.as_ref(), main_source)?;
        let main: MainConfigInput = main_doc.decode(main_val)?;
        if main.schema_version != 2 {
            return Err(main_doc.error(
                "/schema_version",
                format!(
                    "expected schema_version = 2, got {}; run funrounds-migrate on legacy v1 configurations",
                    main.schema_version
                ),
            ));
        }

        let mut errors = ErrorBag::default();
        let mut origins = OriginMap::default();

        if main.logging.retention_days == 0 {
            errors.push(main_doc.error("/logging/retention_days", "must be at least 1"));
        }
        if let Err(e) = crate::text::validate_language(&main.i18n.default_language) {
            errors.push(main_doc.error("/i18n/default_language", e));
        }

        for (name, items) in &main.weapon_groups {
            if let Some((index, item)) = items.iter().enumerate().find(|(_, item)| !supported_equipment_id(item)) {
                errors.push(main_doc.error(&format!("{}/{index}", pointer("/weapon_groups", name)), equipment_input_error(name, item)));
            }
        }
        if let Some(ref cc) = main.choice_card
            && let Err(e) = cc.validate()
        {
            errors.push(main_doc.error("/choice_card", e));
        }
        let chicken = match main.chicken.map(|c| c.0.resolve()).transpose() {
            Ok(v) => v,
            Err(e) => {
                errors.push(main_doc.error("/chicken", e));
                None
            }
        };
        let night_vision = match resolve_night_vision(main.night_vision) {
            Ok(v) => v,
            Err(e) => {
                errors.push(main_doc.error("/night_vision", e));
                None
            }
        };
        let quick_defuse = match resolve_quick_defuse(main.quick_defuse) {
            Ok(v) => v,
            Err(e) => {
                errors.push(main_doc.error("/quick_defuse", e));
                None
            }
        };

        // Merge & parse all presets across main + presets/*.jsonc
        let mut preset_failed = false;
        let mut raw_preset_inputs: BTreeMap<String, (PresetInput, String)> = BTreeMap::new();
        for (id, input) in main.presets {
            let loc = main_doc.location(&pointer("/presets", &id));
            if let Err(e) = validate_preset_id(&id, &loc) {
                errors.push(e);
                preset_failed = true;
                continue;
            }
            if let Some((_, first)) = raw_preset_inputs.get(&id) {
                errors.push(format!("{loc}: duplicate preset id '{id}' (first declared at {first})"));
                preset_failed = true;
                continue;
            }
            origins.presets.insert(id.clone(), loc.clone());
            raw_preset_inputs.insert(id, (input, loc));
        }
        for (frag_path, frag_src) in &preset_files {
            let (doc, val) = match Document::read(frag_path, frag_src) {
                Ok(parsed) => parsed,
                Err(e) => {
                    errors.push(e);
                    preset_failed = true;
                    continue;
                }
            };
            let (map, at_prefix) = match decode_presets_fragment(&doc, val) {
                Ok(decoded) => decoded,
                Err(e) => {
                    errors.push(e);
                    preset_failed = true;
                    continue;
                }
            };
            for (id, input) in map {
                let loc = doc.location(&pointer(at_prefix, &id));
                if let Err(e) = validate_preset_id(&id, &loc) {
                    errors.push(e);
                    preset_failed = true;
                    continue;
                }
                if let Some((_, first)) = raw_preset_inputs.get(&id) {
                    errors.push(format!("{loc}: duplicate preset id '{id}' (first declared at {first})"));
                    preset_failed = true;
                    continue;
                }
                origins.presets.insert(id.clone(), loc.clone());
                raw_preset_inputs.insert(id, (input, loc));
            }
        }

        let mut raw_preset_nodes: BTreeMap<String, PresetNode> = BTreeMap::new();
        for (id, (input, loc)) in raw_preset_inputs {
            match input.resolve_node(id.clone(), &main.weapon_groups, &format!("presets.{id}")) {
                Ok(node) => {
                    raw_preset_nodes.insert(id, node);
                }
                Err(e) => {
                    errors.extend_prefixed(Some(&loc), e);
                    preset_failed = true;
                }
            }
        }
        let presets = if !preset_failed {
            match expand_all_presets(&raw_preset_nodes) {
                Ok(p) => p,
                Err(e) => {
                    errors.push(e);
                    preset_failed = true;
                    BTreeMap::new()
                }
            }
        } else {
            BTreeMap::new()
        };

        // Merge & parse all world_presets across main + world_presets/*.jsonc
        let mut world_preset_failed = false;
        let mut world_presets: BTreeMap<String, WorldPreset> = BTreeMap::new();
        let mut wp_locs: BTreeMap<String, String> = BTreeMap::new();
        for (id, input) in main.world_presets {
            let loc = main_doc.location(&pointer("/world_presets", &id));
            if let Err(e) = validate_preset_id(&id, &loc) {
                errors.push(e);
                world_preset_failed = true;
                continue;
            }
            if let Some(first) = wp_locs.get(&id) {
                errors.push(format!("{loc}: duplicate world_preset id '{id}' (first declared at {first})"));
                world_preset_failed = true;
                continue;
            }
            wp_locs.insert(id.clone(), loc.clone());
            origins.world_presets.insert(id.clone(), loc.clone());
            match input.resolve(id.clone(), &format!("world_presets.{id}")) {
                Ok(wp) => {
                    world_presets.insert(id, wp);
                }
                Err(e) => {
                    errors.extend_prefixed(Some(&loc), e);
                    world_preset_failed = true;
                }
            }
        }
        for (frag_path, frag_src) in &world_preset_files {
            let (doc, val) = match Document::read(frag_path, frag_src) {
                Ok(parsed) => parsed,
                Err(e) => {
                    errors.push(e);
                    world_preset_failed = true;
                    continue;
                }
            };
            let (map, at_prefix) = match decode_world_presets_fragment(&doc, val) {
                Ok(decoded) => decoded,
                Err(e) => {
                    errors.push(e);
                    world_preset_failed = true;
                    continue;
                }
            };
            for (id, input) in map {
                let loc = doc.location(&pointer(at_prefix, &id));
                if let Err(e) = validate_preset_id(&id, &loc) {
                    errors.push(e);
                    world_preset_failed = true;
                    continue;
                }
                if let Some(first) = wp_locs.get(&id) {
                    errors.push(format!("{loc}: duplicate world_preset id '{id}' (first declared at {first})"));
                    world_preset_failed = true;
                    continue;
                }
                wp_locs.insert(id.clone(), loc.clone());
                origins.world_presets.insert(id.clone(), loc.clone());
                match input.resolve(id.clone(), &format!("world_presets.{id}")) {
                    Ok(wp) => {
                        world_presets.insert(id, wp);
                    }
                    Err(e) => {
                        errors.extend_prefixed(Some(&loc), e);
                        world_preset_failed = true;
                    }
                }
            }
        }

        // Resolve defaults
        let defaults_loc = main_doc.spans.contains_key("/defaults").then(|| main_doc.location("/defaults"));
        origins.defaults = defaults_loc.clone();
        let defaults_world = &main.defaults.world;
        let defaults_base_node = if !preset_failed {
            match main.defaults.base.resolve_node(&main.weapon_groups, "defaults.base") {
                Ok(node) => Some(node),
                Err(e) => {
                    errors.extend_prefixed(defaults_loc.as_deref(), e);
                    None
                }
            }
        } else {
            None
        };
        let defaults_base = match defaults_base_node.as_ref() {
            Some(node) => match expand_dag(node, None, &raw_preset_nodes, &[], "defaults.base") {
                Ok(base) => base,
                Err(e) => {
                    errors.extend_prefixed(defaults_loc.as_deref(), e);
                    CapabilityPack::default()
                }
            },
            None => CapabilityPack::default(),
        };

        // Resolve warmup & modes only when shared preset/defaults graphs compiled cleanly, avoiding cascading errors.
        let warmup_loc = main_doc.spans.contains_key("/warmup").then(|| main_doc.location("/warmup"));
        origins.warmup = warmup_loc.clone();
        let mut warmup = None;
        let mut modes = Vec::new();
        if !preset_failed
            && !world_preset_failed
            && let Some(ref defaults_base_node) = defaults_base_node
        {
            if let Some(w) = main.warmup {
                match resolve_warmup(w, &main.weapon_groups, &presets, &raw_preset_nodes, &world_presets) {
                    Ok(resolved) => warmup = Some(resolved),
                    Err(e) => errors.extend_prefixed(warmup_loc.as_deref(), e),
                }
            }

            let mut pending_modes: Vec<(String, ModeInputV2)> = main
                .modes
                .into_iter()
                .enumerate()
                .map(|(idx, m)| (main_doc.location(&format!("/modes/{idx}/id")), m))
                .collect();
            for (frag_path, frag_src) in &mode_files {
                let (doc, val) = match Document::read(frag_path, frag_src) {
                    Ok(parsed) => parsed,
                    Err(e) => {
                        errors.push(e);
                        continue;
                    }
                };
                let (is_wrapped, frag_modes) = match doc.decode::<ModesFragmentInput>(val) {
                    Ok(ModesFragmentInput::Bare(m)) => (false, m),
                    Ok(ModesFragmentInput::Wrapped(w)) => (true, w.modes),
                    Err(e) => {
                        errors.push(e);
                        continue;
                    }
                };
                for (idx, m) in frag_modes.into_iter().enumerate() {
                    let loc = doc.location(&format!("{}/{idx}/id", if is_wrapped { "/modes" } else { "" }));
                    pending_modes.push((loc, m));
                }
            }

            let mut mode_locs: BTreeMap<String, String> = BTreeMap::new();
            for (loc, m) in pending_modes {
                if let Some(first) = mode_locs.get(&m.id) {
                    errors.push(format!("{loc}: duplicate mode id '{}' (first declared at {first})", m.id));
                    continue;
                }
                mode_locs.insert(m.id.clone(), loc.clone());
                origins.modes.insert(m.id.clone(), loc.clone());
                match resolve_mode(
                    m,
                    Some(defaults_world),
                    defaults_base_node,
                    &main.weapon_groups,
                    &presets,
                    &raw_preset_nodes,
                    &world_presets,
                ) {
                    Ok(resolved) => modes.push(resolved),
                    Err(e) => errors.extend_prefixed(Some(&loc), e),
                }
            }
        }

        errors.finish()?;

        let config = Self {
            schema_version: 2,
            default_language: main.i18n.default_language,
            logging: main.logging,
            hostage_rescue_compat: main.hostage_rescue_compat,
            prices: main.prices,
            chicken,
            night_vision,
            quick_defuse,
            choice_card: main.choice_card,
            weapon_groups: main.weapon_groups,
            presets,
            world_presets,
            defaults_base,
            warmup,
            modes,
        };
        validate_config_with_origins(&config, &origins)?;
        Ok(config)
    }
}

fn validate_preset_id(id: &str, location: &str) -> Result<(), String> {
    if RESERVED_PRESET_IDS.contains(&id) {
        return Err(format!("{location}: '{id}' is a reserved key and cannot be used as a preset ID"));
    }
    validate_ascii_id(id, location)
}

fn decode_presets_fragment(doc: &Document<'_>, val: Value) -> Result<(BTreeMap<String, PresetInput>, &'static str), String> {
    if let Value::Object(ref obj) = val
        && obj.keys().all(|k| k == "$schema" || k == "presets")
        && obj.get("presets").is_some_and(Value::is_object)
    {
        let wrapped = doc.decode::<PresetsWrapped>(val)?;
        return Ok((wrapped.presets, "/presets"));
    }
    Ok((doc.decode::<BTreeMap<String, PresetInput>>(val)?, ""))
}

fn decode_world_presets_fragment(doc: &Document<'_>, val: Value) -> Result<(BTreeMap<String, WorldPresetInput>, &'static str), String> {
    if let Value::Object(ref obj) = val
        && obj.keys().all(|k| k == "$schema" || k == "world_presets")
        && obj.get("world_presets").is_some_and(Value::is_object)
    {
        let wrapped = doc.decode::<WorldPresetsWrapped>(val)?;
        return Ok((wrapped.world_presets, "/world_presets"));
    }
    Ok((doc.decode::<BTreeMap<String, WorldPresetInput>>(val)?, ""))
}

fn resolve_night_vision(input: Option<NightVisionInputV2>) -> Result<Option<NightVisionSettings>, String> {
    let settings = match input {
        None | Some(NightVisionInputV2::Disabled(FalseLiteral)) => return Ok(None),
        Some(NightVisionInputV2::Settings(s)) => s,
    };
    settings.validate()?;
    Ok(Some(settings))
}

fn resolve_quick_defuse(input: Option<QuickDefuseInputV2>) -> Result<Option<QuickDefuseSettings>, String> {
    match input {
        None | Some(QuickDefuseInputV2::Disabled(FalseLiteral)) => Ok(None),
        Some(QuickDefuseInputV2::Settings(s)) => {
            s.validate()?;
            Ok(Some(s))
        }
    }
}

fn resolve_label(literal: Option<String>, key: Option<&str>, owner: &str, field: &str) -> Result<String, String> {
    if let Some(k) = key {
        validate_one_line(k, owner, &format!("{field}_key"))?;
    }
    if let Some(lit) = literal {
        validate_one_line(&lit, owner, field)?;
        Ok(lit)
    } else if key.is_some() {
        Ok(String::new())
    } else {
        Err(format!("{owner}: {field} or {field}_key must not be empty"))
    }
}

fn resolve_mode(
    input: ModeInputV2,
    defaults_world: Option<&WorldRulesPatch>,
    defaults_base_node: &PackNode,
    groups: &BTreeMap<String, Vec<String>>,
    presets: &BTreeMap<String, Preset>,
    raw_presets: &BTreeMap<String, PresetNode>,
    world_presets: &BTreeMap<String, WorldPreset>,
) -> Result<Mode, String> {
    let owner = input.id.clone();
    validate_ascii_id(&owner, "mode.id")?;
    let name = resolve_label(input.name, input.name_key.as_deref(), &owner, "name")?;
    let description = resolve_label(input.description, input.description_key.as_deref(), &owner, "description")?;
    let world = resolve_world_rules(defaults_world, &input.world, groups, presets, raw_presets, world_presets, &owner)?;
    let base = resolve_inline_pack(input.base, groups, raw_presets, &[], &format!("{owner}.base"))?;
    let defaults_base = expand_dag(
        defaults_base_node,
        None,
        raw_presets,
        &base.exclude_presets,
        &format!("{owner}.defaults.base"),
    )?;
    let teams = TeamsPack {
        t: input
            .teams
            .t
            .map(|p| resolve_inline_pack(p, groups, raw_presets, &[], &format!("{owner}.teams.t")))
            .transpose()?,
        ct: input
            .teams
            .ct
            .map(|p| resolve_inline_pack(p, groups, raw_presets, &[], &format!("{owner}.teams.ct")))
            .transpose()?,
    };
    let mut grant_ids = std::collections::BTreeSet::new();
    let mut grants = Vec::with_capacity(input.grants.len());
    for g in input.grants {
        g.validate_shape(&owner)?;
        if !grant_ids.insert(g.id.clone()) {
            return Err(format!("{owner}: duplicate grant channel id '{}'", g.id));
        }
        let go = format!("{owner}.grants.{}", g.id);
        let self_pool = resolve_pool_entries(g.payload.self_pool, groups, presets, raw_presets, &format!("{go}.payload.self_pool"))?;
        let team_aura_pool = resolve_pool_entries(
            g.payload.team_aura_pool,
            groups,
            presets,
            raw_presets,
            &format!("{go}.payload.team_aura_pool"),
        )?;
        grants.push(GrantChannel {
            id: g.id,
            layer: g.layer,
            select: g.select,
            delivery: g.delivery,
            payload: GrantPayload {
                self_pool,
                team_aura_pool,
                aura_include_self: g.payload.aura_include_self,
            },
            exclude_presets: g.exclude_presets,
            exclude_tags: g.exclude_tags,
            lifecycle: g.lifecycle,
        });
    }
    Ok(Mode {
        id: input.id,
        enabled: input.enabled,
        name,
        description,
        name_key: input.name_key,
        description_key: input.description_key,
        world,
        defaults_base,
        base,
        teams,
        grants,
    })
}

fn resolve_warmup(
    input: WarmupInputV2,
    groups: &BTreeMap<String, Vec<String>>,
    presets: &BTreeMap<String, Preset>,
    raw_presets: &BTreeMap<String, PresetNode>,
    world_presets: &BTreeMap<String, WorldPreset>,
) -> Result<WarmupConfig, String> {
    let world = resolve_world_rules(None, &input.world, groups, presets, raw_presets, world_presets, "warmup")?;
    let baseline = serde_json::from_str::<CapabilityPackInput>(
        r#"{
            "loadout": { "clear": true, "knives": 1, "ammo": "reserve", "fast_switch": true },
            "modifiers": { "health": 100, "armor": 100 },
            "mechanisms": { "self_push": { "enabled": true, "forced": false, "impulse_scale": 1.0 }, "respawn": { "delay_seconds": 1.0 } }
        }"#,
    )
    .expect("built-in warmup baseline JSON is valid");
    let baseline_pack = resolve_inline_pack(baseline, groups, raw_presets, &[], "warmup.builtin")?;
    let user_base = resolve_inline_pack(input.base, groups, raw_presets, &[], "warmup.base")?;

    // Combine baseline_pack + user_base into one resolved `CapabilityPack` for warmup mode.base.
    let mut combined_loadout = baseline_pack.loadout;
    combined_loadout.compose(user_base.loadout);
    let mut combined_modifiers = baseline_pack.modifier_layers;
    combined_modifiers.extend(user_base.modifier_layers);
    let mut combined_visual = baseline_pack.visual;
    combined_visual.compose(user_base.visual);
    let mut combined_mechs = baseline_pack.mechanisms;
    combined_mechs.compose(user_base.mechanisms);
    let rules = compose_rules([
        (baseline_pack.rules_policy, baseline_pack.rules.as_slice(), baseline_pack.rules_cleared),
        (user_base.rules_policy, user_base.rules.as_slice(), user_base.rules_cleared),
    ]);
    let clears_lower = baseline_pack.rules_cleared
        || baseline_pack.rules_policy == RulesPolicy::Replace
        || user_base.rules_cleared
        || user_base.rules_policy == RulesPolicy::Replace;
    let base = CapabilityPack {
        exclude_presets: user_base.exclude_presets,
        loadout: combined_loadout,
        modifier_layers: combined_modifiers,
        visual: combined_visual,
        mechanisms: combined_mechs,
        rules_policy: if clears_lower { RulesPolicy::Replace } else { RulesPolicy::Merge },
        rules_cleared: clears_lower && rules.is_empty(),
        rules,
    };

    let teams = TeamsPack {
        t: input
            .teams
            .t
            .map(|p| resolve_inline_pack(p, groups, raw_presets, &[], "warmup.teams.t"))
            .transpose()?,
        ct: input
            .teams
            .ct
            .map(|p| resolve_inline_pack(p, groups, raw_presets, &[], "warmup.teams.ct"))
            .transpose()?,
    };

    Ok(WarmupConfig {
        enabled: input.enabled,
        mode: Mode {
            id: "warmup".into(),
            enabled: true,
            name: String::new(),
            description: String::new(),
            name_key: Some("warmup.name".into()),
            description_key: Some("warmup.description".into()),
            world,
            defaults_base: CapabilityPack::default(),
            base,
            teams,
            grants: Vec::new(),
        },
    })
}
