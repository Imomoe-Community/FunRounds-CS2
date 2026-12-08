// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use funrounds_core::{TextBundle, TextCatalog, v2::Config};
use std::{env, path::Path, process::ExitCode};

fn validate_file(path: &Path) -> Result<(), String> {
    Config::load(path).map(|_| ())
}

fn validate_bundle(config: &Config, directory: &Path, allow_fallback: bool) -> Result<(), String> {
    let catalogs = TextCatalog::paths(directory)?
        .into_iter()
        .map(|path| {
            let language = path.file_stem().unwrap().to_str().unwrap().to_owned();
            TextCatalog::load(&path, &language).map(|catalog| (language, catalog))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let bundle = TextBundle::load(config.default_language.as_str(), catalogs)?;
    if !allow_fallback {
        bundle
            .validate_v2_complete_catalogs(config)
            .map_err(|error| format!("{}: {error}", directory.display()))?;
    }
    bundle.validate_v2_config(config)
}

fn run() -> Result<(), String> {
    let mut arguments = env::args_os();
    let program = arguments.next().unwrap_or_default();
    let usage_str = usage(&program);
    let path = arguments.next().ok_or_else(|| usage_str.clone())?;
    let next = arguments.next();
    if next.is_none() {
        return validate_file(Path::new(&path));
    }
    if next.as_deref() != Some(std::ffi::OsStr::new("--i18n-dir")) {
        return Err(usage_str);
    }
    let directory = arguments.next().ok_or_else(|| usage_str.clone())?;
    let allow_fallback = match arguments.next() {
        None => false,
        Some(flag) if flag == "--allow-fallback" => true,
        Some(_) => return Err(usage_str),
    };
    if arguments.next().is_some() {
        return Err(usage_str);
    }
    let config = Config::load(Path::new(&path))?;
    validate_bundle(&config, Path::new(&directory), allow_fallback)
}

fn usage(program: &std::ffi::OsStr) -> String {
    format!(
        "usage: {} <main.jsonc> [--i18n-dir <directory> [--allow-fallback]]",
        Path::new(program).display()
    )
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{validate_bundle, validate_file};
    use funrounds_core::{TextBundle, v2::Config};
    use std::{
        fs,
        path::Path,
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    fn unique_temp_suffix() -> String {
        static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let seq = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        format!("{}-{nonce}-{seq}", std::process::id())
    }

    #[test]
    fn validates_the_explicit_synthetic_configuration_path() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/configs/minimal.jsonc");
        validate_file(&path).unwrap();
    }

    #[test]
    fn rejects_malformed_file_contents() {
        let path = std::env::temp_dir().join(format!("funrounds-invalid-config-{}.jsonc", unique_temp_suffix()));
        fs::write(
            &path,
            r#"{
    "schema_version": 2,
    "modes": [
        {
            "id": 4,
            "enabled": true
        }
    ]
}"#,
        )
        .unwrap();
        let result = validate_file(&path);
        fs::remove_file(&path).unwrap();
        assert!(result.unwrap_err().contains("/modes/0/id"));
    }

    #[test]
    fn strict_package_config_accepts_an_explicit_null_and_rejects_a_misspelled_rule() {
        let directory = temp_dir("package-random-spawn");
        let path = directory.join("funrounds.jsonc");
        let source = r#"{
            "schema_version": 2,
            "defaults": {"world": {"random_spawn": "all"}},
            "modes": [{
                "id": "host-spawn", "enabled": true, "name": "Host spawn", "description": "Fixture",
                "world": {"random_spawn": null}
            }]
        }"#;
        fs::write(&path, source).unwrap();
        validate_file(&path).unwrap();
        fs::write(&path, source.replace(r#""random_spawn": null"#, r#""random_spwan": null"#)).unwrap();
        let invalid = validate_file(&path).unwrap_err();
        fs::remove_dir_all(directory).unwrap();
        assert!(invalid.contains("random_spwan"), "{invalid}");
    }

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("funrounds-{label}-{}", unique_temp_suffix()));
        fs::create_dir(&path).unwrap();
        path
    }

    fn keyed_config(name_key: &str) -> Config {
        Config::parse(&format!(
            r#"{{
    "schema_version": 2,
    "i18n": {{
        "default_language": "zh-CN"
    }},
    "modes": [
        {{
            "id": "custom",
            "enabled": true,
            "name_key": "{name_key}",
            "description_key": "mode.example.description"
        }}
    ]
}}"#
        ))
        .unwrap()
    }

    #[test]
    fn fallback_accepts_partial_default_catalog_with_builtin_mode_keys() {
        let directory = temp_dir("i18n-fallback-partial");
        let config = keyed_config("mode.example.name");
        let path = directory.join("zh-CN.jsonc");
        let source = r#"{"messages": {"mode.example.name": "加速！"}}"#;
        fs::write(&path, source).unwrap();
        let bundle = TextBundle::parse_catalogs(&config.default_language, vec![("zh-CN".into(), path, source.into())]).unwrap();

        bundle.validate_v2_config(&config).unwrap();
        validate_bundle(&config, &directory, true).unwrap();
        let missing = bundle.validate_v2_complete_catalogs(&config).unwrap_err();
        assert_eq!(
            validate_bundle(&config, &directory, false).unwrap_err(),
            format!("{}: {missing}", directory.display())
        );

        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn scans_all_catalogs_without_requiring_english() {
        let directory = temp_dir("i18n-languages");
        let config = keyed_config("mode.example.name");
        fs::write(directory.join("zh-CN.jsonc"), include_str!("../../../../configs/i18n/zh-CN.jsonc")).unwrap();
        fs::write(directory.join("README.txt"), "ignored").unwrap();
        fs::create_dir(directory.join("backup.jsonc")).unwrap();
        validate_bundle(&config, &directory, false).unwrap();
        fs::write(directory.join("ja.jsonc"), r#"{"messages": {"mode.example.name": "加速"}}"#).unwrap();
        validate_bundle(&config, &directory, true).unwrap();
        assert!(validate_bundle(&config, &directory, false).is_err());
        fs::write(directory.join("ja.jsonc"), include_str!("../../../../configs/i18n/en.jsonc")).unwrap();
        let config = Config::parse(
            r#"{
    "schema_version": 2,
    "i18n": {
        "default_language": "ja"
    },
    "modes": [
        {
            "id": "custom",
            "enabled": true,
            "name_key": "mode.example.name",
            "description_key": "mode.example.description"
        }
    ]
}"#,
        )
        .unwrap();
        validate_bundle(&config, &directory, false).unwrap();
        let path = directory.join("pt-BR.jsonc");
        let invalid = r#"{"messages": {"welcome": "wrong {placeholder}"}}"#;
        fs::write(&path, invalid).unwrap();
        let error = TextBundle::parse_catalogs("ja", vec![("pt-BR".into(), path, invalid.into())]).unwrap_err();
        assert!(error.contains("pt-BR.jsonc:") && error.contains("#/messages/welcome"), "{error}");
        assert_eq!(validate_bundle(&config, &directory, true).unwrap_err(), error);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn fallback_rejects_malformed_catalogs_and_missing_configured_custom_keys() {
        let directory = temp_dir("i18n-fallback-invalid");
        let config = keyed_config("custom.mode.name");
        fs::write(directory.join("zh-CN.jsonc"), "not valid JSONC = [\n").unwrap();
        assert!(validate_bundle(&config, &directory, true).is_err());

        fs::write(directory.join("zh-CN.jsonc"), r#"{"messages": {"mode.example.name": "加速！"}}"#).unwrap();
        assert!(validate_bundle(&config, &directory, true).is_err());
        fs::remove_dir_all(directory).unwrap();
    }
}
