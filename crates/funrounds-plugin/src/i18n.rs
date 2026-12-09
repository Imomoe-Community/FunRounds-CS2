// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use funrounds_core::{TextBundle, TextCatalog, fill_chat_prefixes};
use plugify::Str;
use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Semantic feedback kept independent of the receiver's current language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Message {
    pub key: &'static str,
    pub values: Vec<(String, String)>,
}
impl Message {
    pub(crate) fn new(key: &'static str) -> Self {
        Self { key, values: Vec::new() }
    }
    pub(crate) fn arg(mut self, name: &str, value: impl ToString) -> Self {
        self.values.push((name.into(), value.to_string()));
        self
    }
    pub(crate) fn render(&self, texts: &TextBundle, language: &str) -> String {
        let args = self.values.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect::<Vec<_>>();
        texts
            .render_marked(language, self.key, &args)
            .expect("validated feedback template and arguments")
    }
}

/// Preserve the previous round's label in available languages so a default-language
/// reload does not leave the global previous-round team name in the old language.
#[derive(Clone, Debug)]
pub(crate) struct ModeNames {
    localized: BTreeMap<String, String>,
    historical: String,
}
impl ModeNames {
    pub(crate) fn capture(name: &str, name_key: Option<&str>, texts: &TextBundle) -> Result<Self, String> {
        let Some(key) = name_key.filter(|_| name.is_empty()) else {
            return Ok(Self {
                localized: BTreeMap::new(),
                historical: name.to_owned(),
            });
        };
        let historical = texts.render(texts.default_language(), key, &[])?;
        let localized = texts
            .external_languages()
            .chain(["zh-CN", "en", texts.default_language()])
            .map(|language| {
                // A retired key can lack a translation for the new default.
                let label = texts.render_default(language, key, &[]).unwrap_or_else(|_| historical.clone());
                (language.to_owned(), label)
            })
            .collect();
        Ok(Self { localized, historical })
    }
    pub(crate) fn for_default(&self, language: &str) -> &str {
        self.localized.get(language).map_or(&self.historical, String::as_str)
    }
}

pub(crate) fn config_path(root: &Path) -> PathBuf {
    root.join("funrounds/funrounds.jsonc")
}

/// Startup rejects just the invalid catalog; reload rejects the whole candidate.
pub(crate) fn load(directory: &Path, default: &str, strict: bool, config: Option<&funrounds_core::v2::Config>) -> Result<TextBundle, String> {
    let mut candidates = Vec::new();
    let mut reports = Vec::new();
    let paths = match TextCatalog::paths(directory) {
        Ok(paths) => paths,
        Err(error) if strict => return Err(error),
        Err(error) => {
            reports.push(error);
            Vec::new()
        }
    };
    for path in paths {
        let language = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        candidates.push((language.clone(), TextCatalog::load(&path, &language)));
    }
    let texts = if strict {
        let catalogs = candidates
            .into_iter()
            .map(|(language, catalog)| catalog.map(|catalog| (language, catalog)))
            .collect::<Result<Vec<_>, _>>()?;
        TextBundle::load(default, catalogs)?
    } else {
        let (texts, rejected) = if let Some(config) = config {
            TextBundle::load_startup_for_v2_config(default, candidates, config)?
        } else {
            TextBundle::load_startup(default, candidates)?
        };
        reports.extend(rejected);
        texts
    };
    let mut languages = texts.external_languages().collect::<Vec<_>>();
    languages.sort_unstable();
    for language in languages {
        let missing = texts.missing_keys_v2(language, config);
        if !missing.is_empty() {
            reports.push(format!("{language}: {} missing keys use fallback", missing.len()));
        }
    }
    if !reports.is_empty() {
        crate::logging::emit!(Warn, "config", "text catalogs: {}", reports.join("; "));
    }
    Ok(texts)
}

/// Unlike status replies, console text keeps whitespace and the original line layout.
pub(crate) fn console_parts(mut message: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        if message.is_empty() {
            return None;
        }
        let end = message.floor_char_boundary(1024.min(message.len()));
        let (part, tail) = message.split_at(end);
        message = tail;
        Some(part)
    })
}

pub(crate) fn language(slot: i32, texts: &TextBundle) -> String {
    if slot >= 0 && unsafe { crate::s2sdk::__s2sdk_GetClientLanguageCode }.is_some() {
        return crate::s2sdk::GetClientLanguageCode(slot).to_string();
    }
    texts.default_language().to_owned()
}

/// Chat carries a leading colour over continuation chunks. Console uses its larger channel budget.
fn chat_parts<'a>(message: &'a str, brand_line: impl Fn(&'a str) -> Cow<'a, str>) -> Vec<String> {
    let mut result = Vec::new();
    let parts = |line: &str, result: &mut Vec<String>| {
        let mut rest = line;
        let mut color = None;
        while !rest.is_empty() {
            let prefix = color.map_or_else(String::new, |c: char| format!(" {c}"));
            let end = rest.floor_char_boundary((190 - prefix.len()).min(rest.len()));
            let (part, tail) = rest.split_at(end);
            result.push(format!("{prefix}{part}"));
            color = part.chars().rev().find(|c| matches!(*c as u32, 1..=16)).or(color);
            rest = tail;
        }
    };
    // Split before applying the prefix: the bluegrey chat color is byte 0x0A.
    for line in message.lines() {
        parts(&brand_line(line), &mut result);
    }
    result
}

type GetChatPrefix = unsafe extern "C" fn(&mut Str) -> bool;

#[allow(non_upper_case_globals)]
#[unsafe(no_mangle)]
pub(crate) static mut __imomoe_chat_prefix_GetChatPrefix: Option<GetChatPrefix> = None;

#[derive(Default)]
pub(crate) struct ChatPrefix(OnceCell<Option<String>>);

impl ChatPrefix {
    fn replace<'a>(&self, message: &'a str) -> Cow<'a, str> {
        fill_chat_prefixes(message, || self.0.get_or_init(draw_chat_prefix).as_deref())
    }
}

fn draw_chat_prefix() -> Option<String> {
    let get = unsafe { __imomoe_chat_prefix_GetChatPrefix }?;
    let mut prefix = Str::new();
    if !unsafe { get(&mut prefix) } {
        return None;
    }
    let wire = prefix.as_str();
    let body = wire.strip_prefix(' ')?.strip_suffix("\x01 ")?;
    (wire.len() <= 96
        && body.chars().any(|c| !c.is_control() && !c.is_whitespace())
        && !body.chars().any(|c| c.is_control() && !matches!(c, '\x01'..='\x10')))
    .then(|| wire.to_owned())
}

pub(crate) fn plain_text(message: &str) -> String {
    message
        .split('\n')
        .map(|line| {
            fill_chat_prefixes(line, || None)
                .chars()
                .filter(|c| !matches!(c, '\x01'..='\x10'))
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn send_chat(slot: i32, message: &str) {
    send_chat_with_prefix(slot, message, &ChatPrefix::default());
}

pub(crate) fn send_chat_with_prefix(slot: i32, message: &str, prefix: &ChatPrefix) {
    send_parts(slot, chat_parts(message, |line| prefix.replace(line)));
}

pub(crate) fn send_chat_unmodified(slot: i32, message: &str) {
    send_parts(slot, chat_parts(message, Cow::Borrowed));
}

fn send_parts(slot: i32, parts: Vec<String>) {
    let Some(print) = (unsafe { crate::s2sdk::__s2sdk_PrintToChat }) else {
        return;
    };
    for part in parts {
        unsafe { print(slot, &Str::from_str(&part)) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_prefix_at_each_template_position_without_branding_arguments() {
        let prefix = || Some(" \x0A[\x10Community\x0A]\x01 ");
        for marker in ["{brand}", "【服务器】"] {
            let source = format!(
                r#"{{"chat_prefix_placeholder": {marker:?},"messages": {{"test.body": "{marker} \u0004Use C4.\nWarning: {marker} {{name}}"}}}}"#,
            );
            let catalog = TextCatalog::parse(&source).unwrap();
            let texts = TextBundle::load("en", [("en".into(), catalog)]).unwrap();
            let message = texts.render_marked("en", "test.body", &[("name", marker)]).unwrap();
            assert_eq!(plain_text(&message), format!("Use C4.\nWarning: {marker}"));
            assert_eq!(
                chat_parts(&message, |line| fill_chat_prefixes(line, prefix)),
                [
                    " \x0A[\x10Community\x0A]\x01 \x04Use C4.".into(),
                    format!("Warning: \x0A[\x10Community\x0A]\x01 {marker}"),
                ]
            );
        }
    }
    #[test]
    fn previous_round_name_follows_a_changed_server_default_language() {
        let texts = TextBundle::load(
            "zh-CN",
            [
                (
                    "zh-CN".into(),
                    TextCatalog::parse(include_str!("../../../configs/i18n/zh-CN.jsonc")).unwrap(),
                ),
                ("en".into(), TextCatalog::parse(include_str!("../../../configs/i18n/en.jsonc")).unwrap()),
                ("ja".into(), TextCatalog::parse(r#"{"messages": {"warmup.name": "準備"}}"#).unwrap()),
            ],
        )
        .unwrap();
        let config = funrounds_core::v2::Config::parse(
            r#"{
    "schema_version": 2,
    "modes": [
        {
            "id": "previous",
            "enabled": true,
            "name_key": "warmup.name",
            "description_key": "warmup.description"
        }
    ]
}"#,
        )
        .unwrap();
        let mode = &config.modes[0];
        let names = ModeNames::capture(&mode.name, mode.name_key.as_deref(), &texts).unwrap();
        assert_eq!(names.for_default("zh-CN"), "热身");
        assert_eq!(names.for_default("en"), "Warmup");
        assert_eq!(names.for_default("ja"), "準備");
        assert_eq!(names.for_default("pt-BR"), "热身");
        let embedded = TextBundle::embedded("zh-CN").unwrap();
        let names = ModeNames::capture(&mode.name, mode.name_key.as_deref(), &embedded).unwrap();
        assert_eq!(names.for_default("en"), "Warmup");
        assert_eq!(names.for_default("zh-CN"), "热身");
    }

    #[test]
    fn config_uses_the_fixed_nested_jsonc_path() {
        let root = Path::new("plugify/configs");
        assert_eq!(config_path(root), root.join("funrounds/funrounds.jsonc"));
    }
    #[test]
    fn console_preserves_blank_lines_and_utf8_without_truncation() {
        let message = format!("\n\n{}\n\nEnd\n", "文本".repeat(600));
        let parts = console_parts(&message).collect::<Vec<_>>();
        assert!(parts.iter().all(|part| part.len() <= 1024));
        assert_eq!(parts.concat(), message);
    }
    #[test]
    fn long_chat_is_utf8_safe_and_retains_colour() {
        let parts = chat_parts(&format!(" \u{4}{}", "双语".repeat(200)), Cow::Borrowed);
        assert!(parts.len() > 2);
        assert!(parts.iter().all(|part| part.len() <= 190 && part.starts_with(" \u{4}")));
        assert_eq!(
            parts.iter().map(|s| s.trim_start_matches(" \u{4}")).collect::<String>(),
            "双语".repeat(200)
        );
    }
}
