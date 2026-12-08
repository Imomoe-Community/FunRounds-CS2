// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use funrounds_core::v2;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let seq = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("funrounds-migrate-{}-{nonce}-{seq}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn migrate(input: &Path, output: &Path, flags: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_funrounds-migrate"))
        .arg("--input")
        .arg(input)
        .arg("--output")
        .arg(output)
        .args(flags)
        .output()
        .unwrap()
}

#[test]
fn directory_and_named_main_preserve_fragments_without_overwriting_by_default() {
    let fixture = Fixture::new();
    let input = fixture.0.join("v1");
    let output = fixture.0.join("v2");
    fs::create_dir_all(input.join("modes")).unwrap();
    fs::create_dir_all(input.join("i18n")).unwrap();
    fs::create_dir(input.join("modes/ignored.jsonc")).unwrap();
    fs::create_dir(input.join("i18n/ignored.jsonc")).unwrap();
    let main = input.join("funrounds.jsonc");
    fs::write(&main, "{}").unwrap();
    fs::write(
        input.join("modes/20-optional.jsonc"),
        r#"{"modes":[{"id":"optional","enabled":false,"name":"Optional","description":"Optional mode"}]}"#,
    )
    .unwrap();
    fs::write(
        input.join("modes/02-default.JSONC"),
        r#"[{"id":"normal","enabled":true,"name":"Normal","description":"Normal mode"}]"#,
    )
    .unwrap();
    fs::write(input.join("i18n/zh-CN.jsonc"), include_str!("../../../configs/i18n/zh-CN.jsonc")).unwrap();

    let result = migrate(&input, &output, &[]);
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let config = v2::Config::load(output.join("funrounds.jsonc")).unwrap();
    assert_eq!(
        config.modes.iter().map(|mode| (mode.id.as_str(), mode.enabled)).collect::<Vec<_>>(),
        [("normal", true), ("optional", false)]
    );
    assert!(output.join("i18n/zh-CN.jsonc").exists());
    assert!(output.join("presets/01-extracted.jsonc").exists());
    assert!(output.join("world_presets/01-mutators.jsonc").exists());
    assert!(!output.join("modes/ignored.jsonc").exists());
    assert!(!output.join("i18n/ignored.jsonc").exists());
    fs::write(output.join("operator.txt"), "keep me").unwrap();
    let result = migrate(&main, &output, &[]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("non-empty"));
    assert!(migrate(&main, &output, &["--force"]).status.success());
    assert_eq!(fs::read_to_string(output.join("operator.txt")).unwrap(), "keep me");
    assert!(v2::Config::load(output.join("funrounds.jsonc")).is_ok());

    fs::write(output.join("modes/stale.jsonc"), "[]").unwrap();
    let result = migrate(&main, &output, &["--force"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("extra JSONC fragment"));
}

#[test]
fn numeric_stacking_opt_in_warns_and_writes_a_loadable_set() {
    let fixture = Fixture::new();
    let input = fixture.0.join("v1");
    fs::create_dir(&input).unwrap();
    let main = input.join("legacy.jsonc");
    let output = fixture.0.join("v2");
    fs::write(
        &main,
        r#"{
        "ability_presets":{"heavy":{"fall_damage_multiplier":20},"other":{"head_scale":1.25}},
        "modes":[{
            "id":"stack","enabled":true,"name":"Stack","description":"Stack",
            "skill_pick":{"pool":["heavy","other"],"offer_count":2},
            "vip":{"roles":["heavy"],"team_buff_pool":["other"]}
        }]
    }"#,
    )
    .unwrap();

    let rejected = migrate(&main, &output, &[]);
    assert!(!rejected.status.success());
    let error = String::from_utf8_lossy(&rejected.stderr);
    assert!(
        error.contains("stack") && error.contains("v1 clamp") && error.contains("--allow-v2-numeric-stacking"),
        "{error}"
    );
    assert!(!output.exists());

    let accepted = migrate(&main, &output, &["--allow-v2-numeric-stacking"]);
    assert!(accepted.status.success(), "{}", String::from_utf8_lossy(&accepted.stderr));
    let warning = String::from_utf8_lossy(&accepted.stderr);
    assert!(
        warning.contains("warning:") && warning.contains("stack") && warning.contains("fall_damage_scale"),
        "{warning}"
    );
    assert!(v2::Config::load(output.join("funrounds.jsonc")).is_ok());
}

#[test]
fn fallback_flag_accepts_partial_catalog_but_rejects_missing_mode_label() {
    let fixture = Fixture::new();
    let input = fixture.0.join("v1");
    let output = fixture.0.join("v2");
    fs::create_dir_all(input.join("i18n")).unwrap();
    fs::write(
        input.join("funrounds.jsonc"),
        r#"{
        "i18n":{"default_language":"en"},
        "modes":[{"id":"custom","enabled":true,"name_key":"mode.custom.name","description":"Custom"}]
    }"#,
    )
    .unwrap();
    let catalog = input.join("i18n/en.jsonc");
    fs::write(&catalog, r#"{"messages":{"mode.custom.name":"Custom"}}"#).unwrap();

    let strict = migrate(&input, &output, &[]);
    assert!(!strict.status.success());
    assert!(String::from_utf8_lossy(&strict.stderr).contains("missing"));
    assert!(!output.exists());

    let fallback = migrate(&input, &output, &["--allow-fallback"]);
    assert!(fallback.status.success(), "{}", String::from_utf8_lossy(&fallback.stderr));
    assert!(v2::Config::load(output.join("funrounds.jsonc")).is_ok());

    fs::write(&catalog, r#"{"messages":{"other.key":"Other"}}"#).unwrap();
    let missing = migrate(&input, &output, &["--allow-fallback", "--force"]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("missing default-language text key"));
}

const LOCAL_MODE: &str = r#"{"modes":[{"id":"normal","enabled":true,"name":"Normal","description":"Normal mode"}]}"#;

#[test]
fn force_replaces_a_hard_link_without_modifying_the_v1_source() {
    let fixture = Fixture::new();
    let input = fixture.0.join("v1");
    let output = fixture.0.join("v2");
    fs::create_dir(&input).unwrap();
    fs::create_dir(&output).unwrap();
    let source = input.join("funrounds.jsonc");
    let destination = output.join("funrounds.jsonc");
    fs::write(&source, LOCAL_MODE).unwrap();
    fs::hard_link(&source, &destination).unwrap();

    let result = migrate(&input, &output, &["--force"]);
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    assert_eq!(fs::read_to_string(&source).unwrap(), LOCAL_MODE);
    let migrated = v2::Config::load(&destination).unwrap();
    assert_eq!(migrated.schema_version, 2);
    assert_eq!(migrated.modes[0].id, "normal");
}

#[test]
fn force_rejects_relative_overlap_before_creating_the_target() {
    let fixture = Fixture::new();
    let input = fixture.0.join("v1");
    fs::create_dir(&input).unwrap();
    fs::write(input.join("funrounds.jsonc"), LOCAL_MODE).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_funrounds-migrate"))
        .current_dir(&fixture.0)
        .args(["--input", "v1", "--output", "v1/../v1/child", "--force"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("output overlaps"),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(!input.join("child").exists());
    assert_eq!(fs::read_to_string(input.join("funrounds.jsonc")).unwrap(), LOCAL_MODE);
}

#[test]
#[cfg(any(unix, windows))]
fn force_rejects_directory_and_file_symlink_aliases_before_writing() {
    #[cfg(unix)]
    use std::os::unix::fs::{symlink as symlink_dir, symlink as symlink_file};
    #[cfg(windows)]
    use std::os::windows::fs::{symlink_dir, symlink_file};

    let fixture = Fixture::new();
    let input = fixture.0.join("v1");
    let main = input.join("funrounds.jsonc");
    let alias = fixture.0.join("alias");
    fs::create_dir(&input).unwrap();
    fs::write(&main, LOCAL_MODE).unwrap();
    match symlink_dir(&input, &alias) {
        Ok(()) => {}
        #[cfg(windows)]
        Err(error) if error.raw_os_error() == Some(1314) => {
            eprintln!("symlink assertions skipped: Windows denied symlink creation (1314)");
            return;
        }
        Err(error) => panic!("create directory symlink: {error}"),
    }
    let reject = |output: &Path| {
        let result = migrate(&input, output, &["--force"]);
        assert!(!result.status.success());
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("output overlaps"),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    };
    reject(&alias.join("new"));
    assert!(!input.join("new").exists());

    let output = fixture.0.join("v2");
    fs::create_dir(&output).unwrap();
    symlink_dir(&input, output.join("presets")).unwrap();
    reject(&output);
    assert!(!output.join("funrounds.jsonc").exists());

    let file_output = fixture.0.join("v2-file");
    fs::create_dir(&file_output).unwrap();
    symlink_file(&main, file_output.join("funrounds.jsonc")).unwrap();
    reject(&file_output);
    assert!(!file_output.join("presets").exists());
    assert_eq!(fs::read_to_string(&main).unwrap(), LOCAL_MODE);

    // An input fragment can resolve outside the input root. Protect its target too.
    let external = fixture.0.join("external.jsonc");
    fs::write(&external, "[]").unwrap();
    fs::create_dir(input.join("modes")).unwrap();
    symlink_file(&external, input.join("modes/borrowed.jsonc")).unwrap();
    let external_output = fixture.0.join("v2-external");
    fs::create_dir(&external_output).unwrap();
    symlink_file(&external, external_output.join("funrounds.jsonc")).unwrap();
    reject(&external_output);
    assert_eq!(fs::read_to_string(&external).unwrap(), "[]");
}
