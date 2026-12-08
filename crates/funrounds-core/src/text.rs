// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::jsonc::{Document, ErrorBag, compare_filenames, jsonc_files, pointer};
use serde::Deserialize;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

const ZH_CN: &str = include_str!("../../../configs/i18n/zh-CN.jsonc");
const EN: &str = include_str!("../../../configs/i18n/en.jsonc");
// Shared with the offline package verifier; locale extensions are not system messages.
const SYSTEM_KEYS: &str = include_str!("system-text-keys.txt");

// A reserved, internal token compiled from each catalog's configured marker.
// It cannot be authored directly in a catalog or injected by a named argument.
const CHAT_PREFIX: char = '\0';

pub fn fill_chat_prefixes<'a, 'p>(text: &'a str, mut draw: impl FnMut() -> Option<&'p str>) -> Cow<'a, str> {
    let Some((first, rest)) = text.split_once(CHAT_PREFIX) else {
        return Cow::Borrowed(text);
    };
    let mut output = String::from(first);
    for part in rest.split(CHAT_PREFIX) {
        let body = part.strip_prefix(' ').unwrap_or(part);
        if let Some(prefix) = draw() {
            output.push_str(if output.ends_with(' ') {
                prefix.strip_prefix(' ').unwrap_or(prefix)
            } else {
                prefix
            });
        } else if (part.is_empty() || part.starts_with('\n')) && output.ends_with(' ') {
            output.pop();
        }
        output.push_str(body);
    }
    Cow::Owned(output)
}

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(crate) struct CatalogInput {
    #[serde(rename = "$schema", default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    _schema: Option<String>,
    #[serde(default, deserialize_with = "crate::jsonc::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::non_null))]
    chat_prefix_placeholder: Option<String>,
    #[cfg_attr(feature = "schema", schemars(transform = crate::v2::schema::catalog_messages))]
    messages: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
pub struct TextCatalog {
    messages: BTreeMap<String, String>,
    locations: BTreeMap<String, String>,
}

impl PartialEq for TextCatalog {
    fn eq(&self, other: &Self) -> bool {
        self.messages == other.messages
    }
}
impl Eq for TextCatalog {}

impl TextCatalog {
    pub fn parse(source: &str) -> Result<Self, String> {
        Self::parse_at(None, source)
    }

    pub fn paths(directory: &Path) -> Result<Vec<PathBuf>, String> {
        jsonc_files(directory)
    }

    pub fn load(path: &Path, language: &str) -> Result<Self, String> {
        let source = std::fs::read_to_string(path).map_err(|error| format!("{}#: {error}", path.display()))?;
        Self::parse_file(path, &source, language)
    }

    fn parse_file(path: &Path, source: &str, language: &str) -> Result<Self, String> {
        let catalog = Self::parse_at(Some(path), source)?;
        validate_language(language).map_err(|error| format!("{}#: {error}", path.display()))?;
        catalog.validate_language(language)?;
        Ok(catalog)
    }

    fn parse_at(path: Option<&Path>, source: &str) -> Result<Self, String> {
        let (doc, value) = Document::read(path.unwrap_or(Path::new("<catalog>")), source)?;
        let input: CatalogInput = doc.decode(value)?;
        if input.messages.is_empty() {
            return Err(doc.error("/messages", "text catalog must contain at least one message"));
        }
        if input
            .chat_prefix_placeholder
            .as_deref()
            .is_some_and(|marker| marker.trim().is_empty() || marker.chars().any(char::is_control))
        {
            return Err(doc.error("/chat_prefix_placeholder", "must be nonempty single-line text"));
        }
        let mut messages = input.messages;
        let mut locations = BTreeMap::new();
        let mut errors = ErrorBag::default();
        for (key, text) in &mut messages {
            let at = pointer("/messages", key);
            if let Err(error) = validate_key(key) {
                errors.push(doc.error(&at, error));
            }
            if text.contains(CHAT_PREFIX) {
                errors.push(doc.error(&at, "text contains a NUL character"));
            }
            if let Some(marker) = input.chat_prefix_placeholder.as_deref() {
                *text = text.replace(marker, "\0");
            }
            if let Err(error) = placeholders(text) {
                errors.push(doc.error(&at, error));
            }
            if path.is_some() {
                locations.insert(key.clone(), doc.location(&at));
            }
        }
        errors.finish()?;
        Ok(Self { messages, locations })
    }
    fn get(&self, key: &str) -> Option<&str> {
        self.messages.get(key).map(String::as_str)
    }
    fn validate_language(&self, language: &str) -> Result<(), String> {
        validate_language(language)?;
        let embedded = TextCatalog::parse(match language {
            "zh-CN" => ZH_CN,
            _ => EN,
        })?;
        validate_shared_placeholders(self, &embedded, language, "embedded")
    }
    fn validate_compatible_with(&self, language: &str, other: &Self, other_language: &str) -> Result<(), String> {
        validate_language(language)?;
        validate_language(other_language)?;
        validate_shared_placeholders(self, other, language, other_language)
    }
    fn render(&self, key: &str, args: &[(&str, &str)]) -> Result<String, String> {
        let text = self.render_marked(key, args)?;
        Ok(match fill_chat_prefixes(&text, || None) {
            Cow::Borrowed(_) => text,
            Cow::Owned(plain) => plain,
        })
    }
    fn render_marked(&self, key: &str, args: &[(&str, &str)]) -> Result<String, String> {
        let template = self.get(key).ok_or_else(|| format!("missing text key: {key}"))?;
        render_template(key, template, args)
    }
}

/// External catalogs with the paired, compiled-in fallback.
#[derive(Clone, Debug)]
pub struct TextBundle {
    default_language: String,
    external: HashMap<String, TextCatalog>,
    embedded: HashMap<String, TextCatalog>,
}

impl TextBundle {
    pub fn default_language(&self) -> &str {
        &self.default_language
    }
    pub fn embedded(default_language: &str) -> Result<Self, String> {
        Self::load(default_language, std::iter::empty())
    }
    /// Parse in-memory (language, path, JSONC source) catalogs for the config's default language.
    /// For strict validation, call [`Self::validate_v2_complete_catalogs`] before [`Self::validate_v2_config`].
    /// To allow fallback, call only [`Self::validate_v2_config`].
    pub fn parse_catalogs(default_language: &str, mut catalogs: Vec<(String, PathBuf, String)>) -> Result<Self, String> {
        catalogs.sort_by(|(_, a, _), (_, b, _)| compare_filenames(a, b));
        let mut parsed = Vec::with_capacity(catalogs.len());
        let mut errors = ErrorBag::default();
        for (language, path, source) in catalogs {
            match TextCatalog::parse_file(&path, &source, &language) {
                Ok(catalog) => parsed.push((language, catalog)),
                Err(error) => errors.extend(error),
            }
        }
        errors.finish()?;
        Self::load(default_language, parsed)
    }
    pub fn load(default_language: &str, catalogs: impl IntoIterator<Item = (String, TextCatalog)>) -> Result<Self, String> {
        validate_language(default_language)?;
        let embedded = HashMap::from([
            ("zh-CN".to_owned(), TextCatalog::parse(ZH_CN)?),
            ("en".to_owned(), TextCatalog::parse(EN)?),
        ]);
        for (language, catalog) in &embedded {
            validate_required_text(language, catalog, SYSTEM_KEYS.lines())?;
        }
        validate_shared_placeholders(&embedded["zh-CN"], &embedded["en"], "zh-CN", "en")?;
        let mut external: HashMap<String, TextCatalog> = HashMap::new();
        let mut errors = ErrorBag::default();
        for (language, catalog) in catalogs {
            if let Err(error) = validate_language(&language) {
                errors.push(error);
                continue;
            }
            if let Err(error) = catalog.validate_language(&language) {
                errors.extend(error);
            }
            for (other_language, other) in &external {
                if let Err(error) = catalog.validate_compatible_with(&language, other, other_language) {
                    errors.extend(error);
                }
            }
            match external.entry(language) {
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert(catalog);
                }
                std::collections::hash_map::Entry::Occupied(slot) => {
                    errors.push(format!("duplicate text catalog for language {}", slot.key()));
                }
            }
        }
        errors.finish()?;
        Ok(Self {
            default_language: default_language.into(),
            external,
            embedded,
        })
    }
    /// Startup retains valid files and excludes a conflicting secondary locale. Reports are intended for one summary log.
    pub fn load_startup(
        default_language: &str,
        candidates: impl IntoIterator<Item = (String, Result<TextCatalog, String>)>,
    ) -> Result<(Self, Vec<String>), String> {
        validate_language(default_language)?;
        let mut candidates = candidates.into_iter().collect::<Vec<_>>();
        // Give the configured default priority, then resolve secondary conflicts deterministically.
        candidates.sort_by(|(a, _), (b, _)| (a != default_language, a).cmp(&(b != default_language, b)));
        let mut accepted: Vec<(String, TextCatalog)> = Vec::new();
        let mut reports = Vec::new();
        for (language, candidate) in candidates {
            match candidate.and_then(|catalog| {
                catalog.validate_language(&language)?;
                for (other_language, other) in &accepted {
                    if language == *other_language {
                        return Err(format!("duplicate text catalog for language {language}"));
                    }
                    catalog.validate_compatible_with(&language, other, other_language)?;
                }
                Ok(catalog)
            }) {
                Ok(catalog) => accepted.push((language, catalog)),
                Err(error) => reports.push(format!("{language} rejected: {error}")),
            }
        }
        if !accepted.iter().any(|(language, _)| language == default_language) {
            reports.push(format!("{default_language} missing or invalid; embedded text will be used"));
        }
        Ok((Self::load(default_language, accepted)?, reports))
    }
    /// Load the usable startup catalogs for v2, reporting rejected files individually.
    /// Validate the candidate config separately against the resulting bundle.
    pub fn load_startup_for_v2_config(
        default_language: &str,
        candidates: impl IntoIterator<Item = (String, Result<TextCatalog, String>)>,
        config: &crate::v2::Config,
    ) -> Result<(Self, Vec<String>), String> {
        // Reject invalid label values before they can cause conflicts with usable catalogs.
        let candidates = candidates.into_iter().map(|(language, candidate)| {
            let candidate = candidate.and_then(|catalog| {
                validate_catalog_labels(v2_config_labels(config), &language, &catalog)?;
                Ok(catalog)
            });
            (language, candidate)
        });
        Self::load_startup(default_language, candidates)
    }
    pub fn external_languages(&self) -> impl Iterator<Item = &str> {
        self.external.keys().map(String::as_str)
    }
    /// New locales use the built-in English catalog only after external per-key fallback.
    fn embedded_for(&self, language: &str) -> &TextCatalog {
        self.embedded.get(language).unwrap_or(&self.embedded["en"])
    }
    /// System and v2 label keys absent from this locale's external catalog.
    pub fn missing_keys_v2(&self, language: &str, config: Option<&crate::v2::Config>) -> Vec<String> {
        let labels = config.into_iter().flat_map(v2_config_labels);
        self.missing_external_keys(language, required_label_keys(labels))
    }

    fn missing_external_keys<'a>(&self, language: &str, keys: impl IntoIterator<Item = &'a str>) -> Vec<String> {
        let catalog = self.external.get(language);
        keys.into_iter()
            .filter(|key| catalog.and_then(|catalog| catalog.get(key)).is_none())
            .map(str::to_owned)
            .collect()
    }
    /// Resolve requested external text, then server-default external text, then embedded server-default text.
    pub fn render(&self, language: &str, key: &str, args: &[(&str, &str)]) -> Result<String, String> {
        self.catalog_for_key(language, key).render(key, args)
    }

    pub(crate) fn render_label(&self, language: &str, literal: &str, key: Option<&str>) -> Result<String, String> {
        match key {
            Some(key) if literal.is_empty() => self.render(language, key, &[]),
            _ => Ok(literal.to_owned()),
        }
    }
    /// Render text for the adapter. Resolve the reserved prefix tokens with
    /// `fill_chat_prefixes` before emitting this string to a chat or log channel.
    pub fn render_marked(&self, language: &str, key: &str, args: &[(&str, &str)]) -> Result<String, String> {
        self.catalog_for_key(language, key).render_marked(key, args)
    }
    fn catalog_for_key(&self, language: &str, key: &str) -> &TextCatalog {
        if let Some(catalog) = self.external.get(language)
            && catalog.get(key).is_some()
        {
            return catalog;
        }
        if let Some(catalog) = self.external.get(&self.default_language)
            && catalog.get(key).is_some()
        {
            return catalog;
        }
        self.embedded_for(&self.default_language)
    }
    /// Resolve a global label for a nominated server default, rather than falling
    /// back through the current server's different default language.
    pub fn render_default(&self, language: &str, key: &str, args: &[(&str, &str)]) -> Result<String, String> {
        validate_language(language)?;
        if let Some(catalog) = self.external.get(language)
            && catalog.get(key).is_some()
        {
            return catalog.render(key, args);
        }
        self.embedded_for(language).render(key, args)
    }

    /// Each distributed locale must cover the system messages and the configured labels.
    pub fn validate_v2_complete_catalogs(&self, config: &crate::v2::Config) -> Result<(), String> {
        self.validate_complete_labels(v2_config_labels(config))
    }

    fn validate_complete_labels<'a>(&self, labels: impl Iterator<Item = (&'a str, &'static str, Option<&'a str>, &'a str)>) -> Result<(), String> {
        if !self.external.contains_key(&self.default_language) {
            return Err(format!("missing default-language catalog: {}", self.default_language));
        }
        let required = required_label_keys(labels);
        let mut languages: Vec<_> = self.external_languages().collect();
        languages.sort_unstable();
        let mut errors = ErrorBag::default();
        for language in languages {
            if let Err(error) = validate_required_text(language, &self.external[language], required.iter().copied()) {
                errors.extend(error);
            }
        }
        errors.finish()
    }

    pub fn validate_v2_config(&self, config: &crate::v2::Config) -> Result<(), String> {
        self.validate_labels(&config.default_language, v2_config_labels(config))
    }

    fn validate_labels<'a>(
        &self,
        config_default_language: &str,
        labels: impl Iterator<Item = (&'a str, &'static str, Option<&'a str>, &'a str)>,
    ) -> Result<(), String> {
        if self.default_language != config_default_language {
            return Err(format!(
                "text bundle default language {:?} does not match config {:?}",
                self.default_language, config_default_language
            ));
        }
        let embedded_default = self.embedded_for(&self.default_language);
        let external_default = self.external.get(&self.default_language);
        let mut errors = ErrorBag::default();
        for (owner, field, key, literal) in labels {
            if !literal.is_empty() {
                if literal.trim().is_empty() || literal.contains(['\r', '\n', '\0']) {
                    errors.push(format!("{owner}: {field} text must be nonempty single-line text"));
                }
                continue;
            }
            if let Some(key) = key {
                let Some(value) = external_default
                    .and_then(|catalog| catalog.get(key))
                    .or_else(|| embedded_default.get(key))
                else {
                    errors.push(format!("{owner}: {field} references missing default-language text key {key:?}"));
                    continue;
                };
                if let Err(error) = validate_display_text(value, owner, field, key, "server default") {
                    errors.extend_prefixed(external_default.and_then(|c| c.locations.get(key)).map(String::as_str), error);
                }
                let mut locales: Vec<_> = self.external.keys().collect();
                locales.sort_unstable();
                for locale in locales {
                    let catalog = &self.external[locale];
                    if let Some(value) = catalog.get(key)
                        && let Err(error) = validate_display_text(value, owner, field, key, locale)
                    {
                        errors.extend_prefixed(catalog.locations.get(key).map(String::as_str), error);
                    }
                }
            }
        }
        errors.finish()
    }
}

fn validate_required_text<'a>(language: &str, catalog: &TextCatalog, keys: impl IntoIterator<Item = &'a str>) -> Result<(), String> {
    let mut errors = ErrorBag::default();
    for key in keys {
        let Some(value) = catalog.get(key) else {
            errors.push(format!("{language} catalog is missing required text key {key:?}"));
            continue;
        };
        if value.trim().is_empty() {
            let msg = format!("{language} catalog has empty required text key {key:?}");
            errors.extend_prefixed(catalog.locations.get(key).map(String::as_str), msg);
        }
    }
    errors.finish()
}

fn v2_config_labels(config: &crate::v2::Config) -> impl Iterator<Item = (&str, &'static str, Option<&str>, &str)> {
    let mode_iter = config.modes.iter().chain(config.warmup.iter().map(|w| &w.mode)).flat_map(|mode| {
        [
            ("name_key", mode.name_key.as_deref(), mode.name.as_str()),
            ("description_key", mode.description_key.as_deref(), mode.description.as_str()),
        ]
        .map(|(field, key, value)| (mode.id.as_str(), field, key, value))
    });
    let preset_iter = config.presets.values().flat_map(|p| {
        [
            (p.id.as_str(), "name_key", p.name_key.as_deref(), p.name.as_deref().unwrap_or_default()),
            (
                p.id.as_str(),
                "description_key",
                p.description_key.as_deref(),
                p.description.as_deref().unwrap_or_default(),
            ),
        ]
    });
    let world_preset_iter = config.world_presets.values().flat_map(|wp| {
        [
            (wp.id.as_str(), "name_key", wp.name_key.as_deref(), wp.name.as_deref().unwrap_or_default()),
            (
                wp.id.as_str(),
                "description_key",
                wp.description_key.as_deref(),
                wp.description.as_deref().unwrap_or_default(),
            ),
        ]
    });
    let inline_grant_iter = config.modes.iter().flat_map(|m| {
        let grant_entries = m.grants.iter().flat_map(move |g| {
            g.payload
                .self_pool
                .iter()
                .chain(&g.payload.team_aura_pool)
                .map(move |e| (g.id.as_str(), e))
        });
        let boss_battle_entries = m
            .world
            .boss_battle
            .iter()
            .flat_map(|b| b.boss_pool.iter().map(|e| ("world.boss_battle.boss_pool", e)));
        let boss_evo_entries = m
            .world
            .boss_evolution
            .iter()
            .flat_map(|b| b.boss_pool.iter().map(|e| ("world.boss_evolution.boss_pool", e)));

        grant_entries
            .chain(boss_battle_entries)
            .chain(boss_evo_entries)
            .filter_map(|(owner, entry)| match entry {
                crate::v2::PoolEntry::Inline {
                    name,
                    name_key,
                    description,
                    description_key,
                    ..
                } => Some([
                    (owner, "name_key", name_key.as_deref(), name.as_deref().unwrap_or_default()),
                    (
                        owner,
                        "description_key",
                        description_key.as_deref(),
                        description.as_deref().unwrap_or_default(),
                    ),
                ]),
                _ => None,
            })
            .flatten()
    });
    mode_iter.chain(preset_iter).chain(world_preset_iter).chain(inline_grant_iter)
}

fn validate_display_text(text: &str, owner: &str, field: &str, key: &str, locale: &str) -> Result<(), String> {
    if text.trim().is_empty() || text.contains(['\r', '\n', '\0']) {
        return Err(format!("{owner}: {field} text key {key:?} must be nonempty single-line text ({locale})"));
    }
    if !placeholders(text)?.is_empty() {
        return Err(format!("{owner}: {field} text key {key:?} must not have placeholders ({locale})",));
    }
    Ok(())
}

fn required_label_keys<'a>(labels: impl Iterator<Item = (&'a str, &'static str, Option<&'a str>, &'a str)>) -> BTreeSet<&'a str> {
    SYSTEM_KEYS
        .lines()
        .chain(labels.filter_map(|(_, _, key, literal)| literal.is_empty().then_some(key).flatten()))
        .collect()
}

fn validate_catalog_labels<'a>(
    labels: impl Iterator<Item = (&'a str, &'static str, Option<&'a str>, &'a str)>,
    language: &str,
    catalog: &TextCatalog,
) -> Result<(), String> {
    let mut errors = ErrorBag::default();
    for (owner, field, key, literal) in labels {
        if !literal.is_empty() {
            continue;
        }
        if let Some(key) = key
            && let Some(value) = catalog.get(key)
            && let Err(error) = validate_display_text(value, owner, field, key, language)
        {
            errors.extend_prefixed(catalog.locations.get(key).map(String::as_str), error);
        }
    }
    errors.finish()
}

fn validate_shared_placeholders(a: &TextCatalog, b: &TextCatalog, language_a: &str, language_b: &str) -> Result<(), String> {
    let mut errors = ErrorBag::default();
    for key in a.messages.keys().filter(|key| b.messages.contains_key(*key)) {
        match (placeholders(&a.messages[key]), placeholders(&b.messages[key])) {
            (Ok(pa), Ok(pb)) if pa == pb => {}
            (Ok(_), Ok(_)) => {
                let at = a.locations.get(key).or_else(|| b.locations.get(key)).map_or(key.as_str(), String::as_str);
                errors.push(format!("{at}: {language_a} and {language_b} placeholder sets differ"));
            }
            (Err(e), _) | (_, Err(e)) => {
                let at = a.locations.get(key).or_else(|| b.locations.get(key)).map(String::as_str);
                errors.extend_prefixed(at, e);
            }
        }
    }
    errors.finish()
}
pub(crate) fn validate_language(language: &str) -> Result<(), String> {
    if language.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && language
            .split(['-', '_'])
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_alphanumeric()))
    {
        Ok(())
    } else {
        Err(format!(
            "invalid text language {language:?}; use an ASCII language code such as zh-CN, en or pt-BR"
        ))
    }
}
fn validate_key(key: &str) -> Result<(), String> {
    if key
        .split('.')
        .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'))
    {
        Ok(())
    } else {
        Err(format!("invalid text key {key:?}; use dotted ASCII identifiers"))
    }
}
fn placeholders(template: &str) -> Result<BTreeSet<String>, String> {
    let chars: Vec<char> = template.chars().collect();
    let mut names = BTreeSet::new();
    let mut index = 0;
    while index < chars.len() {
        match chars[index] {
            '{' if chars.get(index + 1) == Some(&'{') => index += 2,
            '}' if chars.get(index + 1) == Some(&'}') => index += 2,
            '{' => {
                let start = index + 1;
                let mut end = start;
                while end < chars.len() && chars[end] != '}' {
                    end += 1;
                }
                if end == chars.len() {
                    return Err("unclosed placeholder".into());
                }
                let name: String = chars[start..end].iter().collect();
                let mut bytes = name.bytes();
                if !bytes.next().is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
                    || !bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                {
                    return Err(format!("invalid named placeholder {{{name}}}"));
                }
                names.insert(name);
                index = end + 1;
            }
            '}' => return Err("unescaped closing brace".into()),
            _ => index += 1,
        }
    }
    Ok(names)
}
fn render_template(key: &str, template: &str, args: &[(&str, &str)]) -> Result<String, String> {
    let required = placeholders(template)?;
    let supplied: BTreeSet<String> = args.iter().map(|(name, _)| (*name).to_owned()).collect();
    if required != supplied {
        return Err(format!("{key}: placeholder mismatch (expected {required:?}, got {supplied:?})"));
    }
    let values: HashMap<&str, &str> = args.iter().copied().collect();
    let chars: Vec<char> = template.chars().collect();
    let mut output = String::with_capacity(template.len());
    let mut index = 0;
    while index < chars.len() {
        match chars[index] {
            '{' if chars.get(index + 1) == Some(&'{') => {
                output.push('{');
                index += 2;
            }
            '}' if chars.get(index + 1) == Some(&'}') => {
                output.push('}');
                index += 2;
            }
            '{' => {
                let start = index + 1;
                let end = chars[start..]
                    .iter()
                    .position(|character| *character == '}')
                    .expect("validated placeholder")
                    + start;
                let name: String = chars[start..end].iter().collect();
                output.extend(values[name.as_str()].chars().filter(|&ch| ch != CHAT_PREFIX));
                index = end + 1;
            }
            character => {
                output.push(character);
                index += 1;
            }
        }
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn renders_named_values_once_and_unescapes_literal_braces() {
        let catalog = TextCatalog::parse(r#"{"messages": {"test.body": "Hi {name}, {{ready}}"}}"#).unwrap();
        assert_eq!(catalog.render("test.body", &[("name", "{value}")]).unwrap(), "Hi {value}, {ready}");
        assert!(catalog.render("test.body", &[]).unwrap_err().contains("placeholder mismatch"));
    }
    #[test]
    fn rejects_bad_placeholders_and_reports_language_key_mismatch() {
        for value in ["\"{name\"", "\"{0}\"", "\"stray }\""] {
            let source = format!(r#"{{"messages": {{"test.body": {value}}}}}"#);
            assert!(TextCatalog::parse(&source).is_err(), "{value}");
        }
        let zh = TextCatalog::parse(r#"{"messages": {"test.body": "Hi {name}"}}"#).unwrap();
        let en = TextCatalog::parse(r#"{"messages": {"test.body": "Hi"}}"#).unwrap();
        assert!(
            validate_shared_placeholders(&zh, &en, "zh-CN", "en")
                .unwrap_err()
                .contains("placeholder sets differ")
        );
    }
    #[test]
    fn resolves_requested_external_then_default_external_then_embedded_default() {
        let zh = TextCatalog::parse(r#"{"messages": {"test.a": "外部默认","test.b": "外部乙"}}"#).unwrap();
        let en = TextCatalog::parse(r#"{"messages": {"test.a": "requested"}}"#).unwrap();
        let bundle = TextBundle::load("zh-CN", [("zh-CN".into(), zh), ("en".into(), en)]).unwrap();
        assert_eq!(bundle.render("en", "test.a", &[]).unwrap(), "requested");
        assert_eq!(bundle.render("en", "test.b", &[]).unwrap(), "外部乙");
        assert_eq!(bundle.render("en", "warmup.name", &[]).unwrap(), "热身");
    }

    #[test]
    fn legacy_external_catalog_falls_back_to_embedded_wire_announcements() {
        let legacy = TextCatalog::parse(
            r#"{
                "chat_prefix_placeholder": "<prefix>",
                "messages": {
                    "c4.purchased_start": "<prefix> C4 purchased for ${price}. Starting self-destruct.",
                    "chicken.c4_retired": "<prefix> The C4 chicken has left. Grudge: {before} → {after}.",
                    "wire.defused": "<prefix> Wire cut: {wire}. Defuse completing.",
                    "wire.exploded": "<prefix> Wire cut: {wire}. C4 is about to explode!"
                }
            }"#,
        )
        .unwrap();
        let bundle = TextBundle::load("en", [("en".into(), legacy)]).unwrap();
        let embedded = TextBundle::embedded("en").unwrap();
        let args = [("player", "Robin"), ("wire", "Red")];
        let wrong_wire_args = [("player", "Robin"), ("wire", "Red"), ("correct", "Blue")];
        for (key, args) in [
            ("wire.announce.defused", args.as_slice()),
            ("wire.announce.defused_no_kit", args.as_slice()),
            ("wire.announce.exploded", wrong_wire_args.as_slice()),
            ("wire.announce.exploded_no_kit", args.as_slice()),
        ] {
            assert_eq!(
                bundle.render("en", key, args).unwrap(),
                embedded.render("en", key, args).unwrap(),
                "{key}"
            );
        }
    }

    #[test]
    fn custom_locales_work_without_an_external_english_catalog() {
        let ja = TextCatalog::parse(r#"{"messages": {"mode.custom.name": "カスタム","warmup.name": "準備"}}"#).unwrap();
        let pt = TextCatalog::parse(r#"{"messages": {"mode.custom.name": "Personalizado"}}"#).unwrap();
        let bundle = TextBundle::load("ja", [("ja".into(), ja), ("pt-BR".into(), pt)]).unwrap();
        let config = crate::v2::Config::parse(
            r#"{
    "schema_version": 2,
    "i18n": {
        "default_language": "ja"
    },
    "modes": [
        {
            "id": "custom",
            "enabled": true,
            "name_key": "mode.custom.name",
            "description_key": "warmup.description"
        }
    ]
}"#,
        )
        .unwrap();
        bundle.validate_v2_config(&config).unwrap();
        assert_eq!(bundle.render("pt-BR", "mode.custom.name", &[]).unwrap(), "Personalizado");
        assert_eq!(bundle.render("en", "mode.custom.name", &[]).unwrap(), "カスタム");
        assert_eq!(bundle.render("pt-BR", "warmup.name", &[]).unwrap(), "準備");
        assert_eq!(bundle.render_default("ja", "warmup.name", &[]).unwrap(), "準備");
        assert_eq!(
            bundle.render("ja", "warmup.description", &[]).unwrap(),
            TextBundle::embedded("en").unwrap().render("en", "warmup.description", &[]).unwrap()
        );
        assert!(bundle.missing_keys_v2("ja", Some(&config)).contains(&"warmup.description".to_owned()));
        for language in ["", "../en", "ja/JP", "en--US", "9en"] {
            assert!(TextBundle::embedded(language).is_err());
        }
    }

    #[test]
    fn config_keys_are_optional_but_key_only_values_require_default_catalog_entries() {
        let bundle = TextBundle::embedded("en").unwrap();
        let source = r#"{
    "schema_version": 2,
    "i18n": {
        "default_language": "en"
    },
    "modes": [
        {
            "id": "custom",
            "enabled": true,
            "name_key": "warmup.name",
            "description_key": "warmup.description"
        }
    ]
}"#;
        let config = crate::v2::Config::parse(source).unwrap();
        bundle.validate_v2_config(&config).unwrap();
        assert_eq!(config.modes[0].localized_name(&bundle, "en").unwrap(), "Warmup");
        let missing = crate::v2::Config::parse(&source.replace("warmup.name", "missing.name")).unwrap();
        assert!(
            bundle
                .validate_v2_config(&missing)
                .unwrap_err()
                .contains("missing default-language text key")
        );
        let legacy = crate::v2::Config::parse(
            r#"{
    "schema_version": 2,
    "i18n": {
        "default_language": "en"
    },
    "modes": [
        {
            "id": "custom",
            "enabled": true,
            "name": "Old",
            "description": "Custom",
            "name_key": "missing.name"
        }
    ]
}"#,
        )
        .unwrap();
        assert_eq!(legacy.modes[0].localized_name(&bundle, "en").unwrap(), "Old");
        bundle.validate_v2_config(&legacy).unwrap();
    }

    #[test]
    fn partial_external_default_falls_back_per_key_for_mode_names_and_descriptions() {
        let zh = TextCatalog::parse(r#"{"messages": {"welcome": "partial {version}"}}"#).unwrap();
        let bundle = TextBundle::load("zh-CN", [("zh-CN".into(), zh)]).unwrap();
        let config = crate::v2::Config::parse(
            r#"{
    "schema_version": 2,
    "modes": [
        {
            "id": "example",
            "enabled": true,
            "name_key": "mode.example.name",
            "description_key": "mode.example.description"
        }
    ]
}"#,
        )
        .unwrap();
        bundle.validate_v2_config(&config).unwrap();
        assert_eq!(config.modes[0].localized_name(&bundle, "en").unwrap(), "通用示例");
        assert!(!bundle.missing_keys_v2("zh-CN", Some(&config)).is_empty());
    }

    #[test]
    fn strict_coverage_and_fallback_use_the_same_configured_labels() {
        let config = crate::v2::Config::parse(
            r#"{
                "schema_version": 2,
                "i18n": {"default_language":"en"},
                "modes": [
                    {"id":"base","enabled":true,"name":"Inline","name_key":"custom.ignored","description":"Base"},
                    {"id":"disabled","enabled":false,"name_key":"custom.disabled","description":"Disabled"}
                ],
                "warmup":{"enabled":false}
            }"#,
        )
        .unwrap();
        let mut en = TextCatalog::parse(EN).unwrap();
        en.messages.retain(|key, _| !key.starts_with("mode.example-"));
        en.messages.insert("custom.disabled".into(), "Disabled".into());
        en.messages.insert("custom.only-en".into(), "Extra".into());
        let mut zh = TextCatalog::parse(ZH_CN).unwrap();
        zh.messages.retain(|key, _| !key.starts_with("mode.example-"));
        zh.messages.remove("warmup.name");

        let partial = TextBundle::load("en", [("en".into(), en.clone()), ("zh-CN".into(), zh.clone())]).unwrap();
        partial.validate_v2_config(&config).unwrap();
        assert!(partial.missing_keys_v2("en", Some(&config)).is_empty());
        assert_eq!(partial.missing_keys_v2("zh-CN", Some(&config)), ["custom.disabled", "warmup.name"]);
        assert!(partial.validate_v2_complete_catalogs(&config).unwrap_err().contains("custom.disabled"));
        zh.messages.insert("custom.disabled".into(), "Disabled".into());
        let partial = TextBundle::load("en", [("en".into(), en.clone()), ("zh-CN".into(), zh.clone())]).unwrap();
        assert!(partial.validate_v2_complete_catalogs(&config).unwrap_err().contains("warmup.name"));
        zh.messages.insert("warmup.name".into(), "Warmup".into());
        let full = TextBundle::load("en", [("en".into(), en), ("zh-CN".into(), zh)]).unwrap();
        full.validate_v2_complete_catalogs(&config).unwrap();
    }

    #[test]
    fn startup_rejects_one_mismatched_locale_and_preserves_the_server_default() {
        let zh = TextCatalog::parse(r#"{"messages": {"custom.name": "普通模式"}}"#).unwrap();
        let en = TextCatalog::parse(r#"{"messages": {"custom.name": "Mode {name}"}}"#).unwrap();
        let (bundle, reports) = TextBundle::load_startup("zh-CN", [("zh-CN".into(), Ok(zh)), ("en".into(), Ok(en))]).unwrap();
        assert_eq!(bundle.render("zh-CN", "custom.name", &[]).unwrap(), "普通模式");
        assert_eq!(bundle.render("en", "custom.name", &[]).unwrap(), "普通模式");
        assert!(reports.iter().any(|report| report.starts_with("en rejected:")));

        // A third default with no file must not turn a secondary-locale conflict into a startup failure.
        let ja = TextCatalog::parse(r#"{"messages": {"custom.name": "名前"}}"#).unwrap();
        let pt = TextCatalog::parse(r#"{"messages": {"custom.name": "Nome {name}"}}"#).unwrap();
        let (bundle, reports) = TextBundle::load_startup("fr", [("pt-BR".into(), Ok(pt)), ("ja".into(), Ok(ja))]).unwrap();
        assert_eq!(bundle.render("ja", "custom.name", &[]).unwrap(), "名前");
        assert_eq!(bundle.render("fr", "warmup.name", &[]).unwrap(), "Warmup");
        assert!(reports.iter().any(|report| report.starts_with("pt-BR rejected:")));
    }

    #[test]
    fn v2_startup_rejects_invalid_labels_without_discarding_good_locales() {
        let config = crate::v2::Config::parse(
            r#"{
                "schema_version": 2,
                "i18n": { "default_language": "en" },
                "presets": { "speed": { "name_key": "custom.speed", "modifiers": { "speed": 1.5 } } },
                "world_presets": { "sky": { "name_key": "custom.sky", "time_scale": 1.1 } },
                "modes": [{
                    "id": "round",
                    "enabled": true,
                    "name_key": "mode.example.name",
                    "description": "Literal description",
                    "grants": [{
                        "id": "extra",
                        "select": { "kind": "all_players" },
                        "lifecycle": "round",
                        "payload": { "self_pool": [{ "inline": {}, "name_key": "custom.inline" }] }
                    }]
                }]
            }"#,
        )
        .unwrap();
        let mut en = TextCatalog::parse(EN).unwrap();
        en.messages.remove("mode.example.name");
        for (key, value) in [("custom.speed", "Speed"), ("custom.sky", "Sky"), ("custom.inline", "Extra")] {
            en.messages.insert(key.into(), value.into());
        }
        let mut fr = TextCatalog::parse(EN).unwrap();
        fr.messages.insert("mode.example.name".into(), "Mode {name}".into());
        let mut ja = TextCatalog::parse(EN).unwrap();
        ja.messages.insert("mode.example.name".into(), "ライフル".into());
        let (bundle, reports) =
            TextBundle::load_startup_for_v2_config("en", [("fr".into(), Ok(fr)), ("ja".into(), Ok(ja)), ("en".into(), Ok(en))], &config).unwrap();

        assert_eq!(reports.len(), 1);
        assert!(reports[0].starts_with("fr rejected:"));
        assert!(reports[0].contains("must not have placeholders"));
        bundle.validate_v2_config(&config).unwrap();
        assert!(bundle.validate_v2_complete_catalogs(&config).is_err());
        assert_eq!(
            bundle.missing_keys_v2("ja", Some(&config)),
            ["custom.inline", "custom.sky", "custom.speed"]
        );
        assert_eq!(bundle.missing_keys_v2("en", Some(&config)), ["mode.example.name"]);
        assert!(bundle.missing_keys_v2("ja", None).is_empty());
        let mode = &config.modes[0];
        assert_eq!(mode.localized_name(&bundle, "ja").unwrap(), "ライフル");
        let embedded = TextBundle::embedded("en").unwrap();
        assert_eq!(
            mode.localized_name(&bundle, "fr").unwrap(),
            embedded.render("en", "mode.example.name", &[]).unwrap()
        );
        assert_eq!(mode.localized_description(&bundle, "ja").unwrap(), "Literal description");
    }

    #[test]
    fn localized_mode_labels_must_remain_single_line_and_placeholder_free() {
        let en = TextCatalog::parse(r#"{"messages": {"mode.example.name": "Bad\nName"}}"#).unwrap();
        let bundle = TextBundle::load("en", [("en".into(), en.clone())]).unwrap();
        let config = crate::v2::Config::parse(
            r#"{
    "schema_version": 2,
    "i18n": {
        "default_language": "en"
    },
    "modes": [
        {
            "id": "example",
            "enabled": true,
            "name_key": "mode.example.name",
            "description_key": "mode.example.description"
        }
    ]
}"#,
        )
        .unwrap();
        assert!(bundle.validate_v2_config(&config).unwrap_err().contains("single-line"));

        let zh = TextCatalog::parse(r#"{"messages": {"mode.example.name": "保留有效名称"}}"#).unwrap();
        let (startup, reports) = TextBundle::load_startup_for_v2_config("en", [("en".into(), Ok(en)), ("zh-CN".into(), Ok(zh))], &config).unwrap();
        startup.validate_v2_config(&config).unwrap();
        assert_eq!(startup.render("zh-CN", "mode.example.name", &[]).unwrap(), "保留有效名称");
        assert_eq!(
            startup.render("en", "mode.example.name", &[]).unwrap(),
            bundle.embedded["en"].render("mode.example.name", &[]).unwrap()
        );
        assert!(reports.iter().any(|report| report.starts_with("en rejected:")));

        let en = TextCatalog::parse(r#"{"messages": {"mode.example.name": "Mode {x}"}}"#).unwrap();
        assert!(
            TextBundle::load("en", [("en".into(), en)])
                .unwrap_err()
                .contains("placeholder sets differ")
        );
    }

    #[test]
    fn text_bundle_accumulates_multiple_errors_with_file_locations() {
        let mut en = serde_json::from_str::<serde_json::Value>(EN).unwrap();
        let messages = en["messages"].as_object_mut().unwrap();
        messages.insert("mode.example.name".into(), "Mode {extra}".into());
        messages.insert("welcome".into(), "Hi {wrong}".into());
        let src = serde_json::to_string_pretty(&en).unwrap();
        let err = TextBundle::parse_catalogs("en", vec![("en".into(), PathBuf::from("en.jsonc"), src)]).unwrap_err();
        assert!(err.contains("#/messages/mode.example.name"), "{err}");
        assert!(err.contains("#/messages/welcome"), "{err}");
        assert!(err.contains("en.jsonc:"), "{err}");

        // Single parse error stays a single line for Editor diagnostics compatibility.
        let single_err = TextBundle::parse_catalogs(
            "en",
            vec![(
                "en".into(),
                PathBuf::from("single.jsonc"),
                r#"{"messages":{"only.bad":"Hi {unclosed"}}"#.into(),
            )],
        )
        .unwrap_err();
        assert_eq!(single_err.lines().count(), 1, "{single_err}");
    }
}
