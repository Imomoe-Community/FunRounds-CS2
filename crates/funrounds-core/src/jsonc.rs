// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use jsonc_parser::{CollectOptions, ParseOptions, ast, common::Ranged};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::{
    cmp::Ordering,
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

pub(crate) const MAX_ERRORS: usize = 25;

#[derive(Default)]
pub(crate) struct ErrorBag {
    errors: Vec<String>,
    overflow: usize,
}

impl ErrorBag {
    pub(crate) fn push(&mut self, error: impl Into<String>) {
        if self.errors.len() < MAX_ERRORS {
            self.errors.push(error.into());
        } else {
            self.overflow += 1;
        }
    }

    pub(crate) fn extend(&mut self, error: String) {
        self.extend_prefixed(None, error);
    }

    pub(crate) fn extend_prefixed(&mut self, origin: Option<&str>, error: String) {
        let mut push_line = |line: &str| match origin {
            Some(loc) if !line.starts_with(loc) => self.push(format!("{loc}: {line}")),
            _ => self.push(line),
        };
        if let Some((head, tail)) = error.rsplit_once("\n... and ")
            && let Some(count) = tail.strip_suffix(" more errors").and_then(|s| s.parse::<usize>().ok())
        {
            for line in head.lines().filter(|line| !line.is_empty()) {
                push_line(line);
            }
            self.overflow += count;
            return;
        }
        for line in error.lines().filter(|line| !line.is_empty()) {
            push_line(line);
        }
    }

    pub(crate) fn finish(self) -> Result<(), String> {
        if self.errors.is_empty() {
            return Ok(());
        }
        let mut out = self.errors.join("\n");
        if self.overflow > 0 {
            out.push_str(&format!("\n... and {} more errors", self.overflow));
        }
        Err(out)
    }
}

pub(crate) fn pointer(parent: &str, key: &str) -> String {
    format!("{parent}/{}", key.replace('~', "~0").replace('/', "~1"))
}

pub(crate) struct Document<'a> {
    file: &'a Path,
    source: &'a str,
    pub(crate) spans: BTreeMap<String, usize>,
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

    pub(crate) fn decode_at<T: DeserializeOwned>(&self, at: &str, value: Value) -> Result<T, String> {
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
    paths.sort_by(|a, b| compare_filenames(a, b));
    Ok(paths)
}

pub(crate) fn compare_filenames(a: &Path, b: &Path) -> Ordering {
    natural(
        &a.file_name().unwrap_or_default().to_string_lossy(),
        &b.file_name().unwrap_or_default().to_string_lossy(),
    )
    .then_with(|| a.cmp(b))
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

pub(crate) fn valid_ascii_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

pub(crate) fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}
