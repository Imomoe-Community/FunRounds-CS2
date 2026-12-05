// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{
    Config, Mode,
    config::load::{Document, jsonc_files, pointer},
};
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
    #[serde(rename = "$schema", default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    _schema: Option<String>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    chat_prefix_placeholder: Option<String>,
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::catalog_messages))]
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
        let catalog = Self::parse_at(Some(path), &source)?;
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
        for (key, text) in &mut messages {
            let at = pointer("/messages", key);
            validate_key(key).map_err(|error| doc.error(&at, error))?;
            if text.contains(CHAT_PREFIX) {
                return Err(doc.error(&at, "text contains a NUL character"));
            }
            if let Some(marker) = input.chat_prefix_placeholder.as_deref() {
                *text = text.replace(marker, "\0");
            }
            placeholders(text).map_err(|error| doc.error(&at, error))?;
            if path.is_some() {
                locations.insert(key.clone(), doc.location(&at));
            }
        }
        Ok(Self { messages, locations })
    }
    fn get(&self, key: &str) -> Option<&str> {
        self.messages.get(key).map(String::as_str)
    }
    pub fn parse_for_language(source: &str, language: &str) -> Result<Self, String> {
        let catalog = Self::parse(source)?;
        catalog.validate_language(language)?;
        Ok(catalog)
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
        for (language, catalog) in catalogs {
            validate_language(&language)?;
            catalog.validate_language(&language)?;
            for (other_language, other) in &external {
                catalog.validate_compatible_with(&language, other, other_language)?;
            }
            if external.insert(language.clone(), catalog).is_some() {
                return Err(format!("duplicate text catalog for language {language}"));
            }
        }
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
    pub fn load_startup_for_config(
        default_language: &str,
        candidates: impl IntoIterator<Item = (String, Result<TextCatalog, String>)>,
        config: &Config,
    ) -> Result<(Self, Vec<String>), String> {
        let (mut bundle, mut reports) = Self::load_startup(default_language, candidates)?;
        let embedded_default = bundle.embedded.get(default_language).unwrap_or(&bundle.embedded["en"]);
        bundle.external.retain(|language, catalog| {
            if let Err(error) = validate_catalog_mode_values(config, language, catalog, embedded_default) {
                reports.push(format!("{language} rejected: {error}"));
                false
            } else {
                true
            }
        });
        Ok((bundle, reports))
    }
    pub fn external_languages(&self) -> impl Iterator<Item = &str> {
        self.external.keys().map(String::as_str)
    }
    /// New locales use the built-in English catalog only after external per-key fallback.
    fn embedded_for(&self, language: &str) -> &TextCatalog {
        self.embedded.get(language).unwrap_or(&self.embedded["en"])
    }
    fn required_keys(config: Option<&Config>) -> BTreeSet<&str> {
        // Bundled mode example labels and the warmup labels are only needed
        // when consumed by the current config, unlike system messages.
        let labels = config.into_iter().flat_map(config_modes).flat_map(|mode| {
            mode_label_fields(mode)
                .into_iter()
                .filter(|(_, _, inline)| inline.is_empty())
                .filter_map(|(_, key, _)| key)
        });
        SYSTEM_KEYS.lines().chain(labels).collect()
    }

    /// Required keys absent from this locale's external catalog and resolved by fallback.
    pub fn missing_keys(&self, language: &str, config: Option<&Config>) -> Vec<String> {
        let catalog = self.external.get(language);
        Self::required_keys(config)
            .into_iter()
            .filter(|key| catalog.and_then(|catalog| catalog.get(key)).is_none())
            .map(str::to_owned)
            .collect()
    }
    /// Resolve requested external text, then server-default external text, then embedded server-default text.
    pub fn render(&self, language: &str, key: &str, args: &[(&str, &str)]) -> Result<String, String> {
        self.catalog_for_key(language, key).render(key, args)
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
    pub fn validate_complete_catalogs(&self, config: &Config) -> Result<(), String> {
        if !self.external.contains_key(&self.default_language) {
            return Err(format!("missing default-language catalog: {}", self.default_language));
        }
        let required = Self::required_keys(Some(config));
        let mut languages: Vec<_> = self.external_languages().collect();
        languages.sort_unstable();
        for language in languages {
            validate_required_text(language, &self.external[language], required.iter().copied())?;
        }
        Ok(())
    }
    pub fn validate_config(&self, config: &Config) -> Result<(), String> {
        if self.default_language != config.default_language {
            return Err(format!(
                "text bundle default language {:?} does not match config {:?}",
                self.default_language, config.default_language
            ));
        }
        let embedded_default = self.embedded_for(&self.default_language);
        let external_default = self.external.get(&self.default_language);
        for mode in config_modes(config) {
            validate_mode_keys(mode, external_default, embedded_default, &self.external)?;
        }
        Ok(())
    }
}

fn validate_required_text<'a>(language: &str, catalog: &TextCatalog, keys: impl IntoIterator<Item = &'a str>) -> Result<(), String> {
    for key in keys {
        let value = catalog
            .get(key)
            .ok_or_else(|| format!("{language} catalog is missing required text key {key:?}"))?;
        if value.trim().is_empty() {
            return Err(format!("{language} catalog has empty required text key {key:?}"));
        }
    }
    Ok(())
}

fn config_modes(config: &Config) -> impl Iterator<Item = &Mode> {
    config.modes.iter().chain(config.warmup.iter().map(|warmup| &warmup.mode))
}

fn mode_label_fields(mode: &Mode) -> [(&'static str, Option<&str>, &str); 2] {
    [
        ("name_key", mode.name_key.as_deref(), mode.name.as_str()),
        ("description_key", mode.description_key.as_deref(), mode.description.as_str()),
    ]
}

fn validate_mode_keys(
    mode: &Mode,
    external_default: Option<&TextCatalog>,
    embedded_default: &TextCatalog,
    external: &HashMap<String, TextCatalog>,
) -> Result<(), String> {
    for (field, key, legacy) in mode_label_fields(mode) {
        if !legacy.is_empty() && (legacy.trim().is_empty() || legacy.contains(['\r', '\n', '\0'])) {
            return Err(format!("{}: {field} text must be nonempty single-line text", mode.id));
        }
        if !legacy.is_empty() {
            continue;
        }
        if let Some(key) = key {
            let text = external_default
                .and_then(|catalog| catalog.get(key))
                .or_else(|| embedded_default.get(key))
                .ok_or_else(|| format!("{}: {field} references missing default-language text key {key:?}", mode.id))?;
            validate_display_text(text, mode, field, key, "server default")?;
            for (locale, external_catalog) in external {
                if let Some(text) = external_catalog.get(key) {
                    validate_display_text(text, mode, field, key, locale)?;
                }
            }
        }
    }
    Ok(())
}

fn validate_display_text(text: &str, mode: &Mode, field: &str, key: &str, locale: &str) -> Result<(), String> {
    if text.trim().is_empty() || text.contains(['\r', '\n', '\0']) {
        return Err(format!(
            "{}: {field} text key {key:?} must be nonempty single-line text ({locale})",
            mode.id
        ));
    }
    if !placeholders(text)?.is_empty() {
        return Err(format!("{}: {field} text key {key:?} must not have placeholders ({locale})", mode.id));
    }
    Ok(())
}

fn validate_catalog_mode_values(config: &Config, language: &str, catalog: &TextCatalog, embedded_default: &TextCatalog) -> Result<(), String> {
    for mode in config_modes(config) {
        for (field, key, legacy) in mode_label_fields(mode) {
            if !legacy.is_empty() {
                continue;
            }
            if let Some(key) = key {
                let value = if language == config.default_language {
                    catalog.get(key).or_else(|| embedded_default.get(key))
                } else {
                    catalog.get(key)
                };
                if let Some(value) = value {
                    validate_display_text(value, mode, field, key, language)
                        .map_err(|error| catalog.locations.get(key).map_or_else(|| error.clone(), |at| format!("{at}: {error}")))?;
                }
            }
        }
    }
    Ok(())
}

fn validate_shared_placeholders(a: &TextCatalog, b: &TextCatalog, language_a: &str, language_b: &str) -> Result<(), String> {
    for key in a.messages.keys().filter(|key| b.messages.contains_key(*key)) {
        if placeholders(&a.messages[key])? != placeholders(&b.messages[key])? {
            let at = a.locations.get(key).or_else(|| b.locations.get(key)).map_or(key.as_str(), String::as_str);
            return Err(format!("{at}: {language_a} and {language_b} placeholder sets differ"));
        }
    }
    Ok(())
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
    fn custom_locales_work_without_an_external_english_catalog() {
        let ja = TextCatalog::parse(r#"{"messages": {"mode.custom.name": "カスタム","warmup.name": "準備"}}"#).unwrap();
        let pt = TextCatalog::parse(r#"{"messages": {"mode.custom.name": "Personalizado"}}"#).unwrap();
        let bundle = TextBundle::load("ja", [("ja".into(), ja), ("pt-BR".into(), pt)]).unwrap();
        let config = Config::parse(
            r#"{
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
        bundle.validate_config(&config).unwrap();
        assert_eq!(bundle.render("pt-BR", "mode.custom.name", &[]).unwrap(), "Personalizado");
        assert_eq!(bundle.render("en", "mode.custom.name", &[]).unwrap(), "カスタム");
        assert_eq!(bundle.render("pt-BR", "warmup.name", &[]).unwrap(), "準備");
        assert_eq!(bundle.render_default("ja", "warmup.name", &[]).unwrap(), "準備");
        assert_eq!(
            bundle.render("ja", "warmup.description", &[]).unwrap(),
            TextBundle::embedded("en").unwrap().render("en", "warmup.description", &[]).unwrap()
        );
        assert!(bundle.missing_keys("ja", Some(&config)).contains(&"warmup.description".to_owned()));
        for language in ["", "../en", "ja/JP", "en--US", "9en"] {
            assert!(TextBundle::embedded(language).is_err());
        }
    }

    #[test]
    fn config_keys_are_optional_but_key_only_values_require_default_catalog_entries() {
        let bundle = TextBundle::embedded("en").unwrap();
        let source = r#"{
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
        let config = Config::parse(source).unwrap();
        bundle.validate_config(&config).unwrap();
        assert_eq!(config.modes[0].localized_name(&bundle, "en").unwrap(), "Warmup");
        let missing = Config::parse(&source.replace("warmup.name", "missing.name")).unwrap();
        assert!(
            bundle
                .validate_config(&missing)
                .unwrap_err()
                .contains("missing default-language text key")
        );
        let legacy = Config::parse(
            r#"{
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
        bundle.validate_config(&legacy).unwrap();
    }

    #[test]
    fn partial_external_default_falls_back_per_key_for_mode_names_and_descriptions() {
        let zh = TextCatalog::parse(r#"{"messages": {"welcome": "partial {version}"}}"#).unwrap();
        let bundle = TextBundle::load("zh-CN", [("zh-CN".into(), zh)]).unwrap();
        let config = Config::parse(
            r#"{
    "modes": [
        {
            "id": "3",
            "enabled": true,
            "name_key": "mode.example.name",
            "description_key": "mode.example.description"
        }
    ]
}"#,
        )
        .unwrap();
        bundle.validate_config(&config).unwrap();
        assert_eq!(config.modes[0].localized_name(&bundle, "en").unwrap(), "通用示例");
        assert!(!bundle.missing_keys("zh-CN", Some(&config)).is_empty());
    }

    #[test]
    fn strict_coverage_and_fallback_use_the_same_configured_labels() {
        let config = Config::parse(
            r#"{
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
        en.messages.retain(|key, _| !key.starts_with("mode.example."));
        for retired in ["chicken.c4_triggered", "chicken.eat_fatal", "chicken.eat_switch"] {
            en.messages.remove(retired);
        }
        en.messages.insert("custom.disabled".into(), "Disabled".into());
        en.messages.insert("custom.only-en".into(), "Extra".into());
        let mut zh = TextCatalog::parse(ZH_CN).unwrap();
        zh.messages.retain(|key, _| !key.starts_with("mode.example."));
        zh.messages.remove("warmup.name");

        let partial = TextBundle::load("en", [("en".into(), en.clone()), ("zh-CN".into(), zh.clone())]).unwrap();
        partial.validate_config(&config).unwrap();
        assert!(partial.missing_keys("en", Some(&config)).is_empty());
        assert_eq!(partial.missing_keys("zh-CN", Some(&config)), ["custom.disabled", "warmup.name"]);
        assert!(partial.validate_complete_catalogs(&config).unwrap_err().contains("custom.disabled"));
        zh.messages.insert("custom.disabled".into(), "Disabled".into());
        let partial = TextBundle::load("en", [("en".into(), en.clone()), ("zh-CN".into(), zh.clone())]).unwrap();
        assert!(partial.validate_complete_catalogs(&config).unwrap_err().contains("warmup.name"));
        zh.messages.insert("warmup.name".into(), "Warmup".into());
        let full = TextBundle::load("en", [("en".into(), en), ("zh-CN".into(), zh)]).unwrap();
        full.validate_complete_catalogs(&config).unwrap();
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
    fn localized_mode_labels_must_remain_single_line_and_placeholder_free() {
        let en = TextCatalog::parse(r#"{"messages": {"mode.example.name": "Bad\nName"}}"#).unwrap();
        let bundle = TextBundle::load("en", [("en".into(), en.clone())]).unwrap();
        let config = Config::parse(
            r#"{
    "i18n": {
        "default_language": "en"
    },
    "modes": [
        {
            "id": "3",
            "enabled": true,
            "name_key": "mode.example.name",
            "description_key": "mode.example.description"
        }
    ]
}"#,
        )
        .unwrap();
        assert!(bundle.validate_config(&config).unwrap_err().contains("single-line"));

        let zh = TextCatalog::parse(r#"{"messages": {"mode.example.name": "保留有效名称"}}"#).unwrap();
        let (startup, reports) = TextBundle::load_startup_for_config("en", [("en".into(), Ok(en)), ("zh-CN".into(), Ok(zh))], &config).unwrap();
        startup.validate_config(&config).unwrap();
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
}
