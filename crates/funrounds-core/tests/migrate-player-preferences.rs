// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use rand::TryRng;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let nonce = rand::rngs::SysRng.try_next_u64().unwrap();
        let path = std::env::temp_dir().join(format!("funrounds-migrate-{}-{nonce:016x}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn store(&self) -> PathBuf {
        self.0.join("funrounds/players.jsonc")
    }

    fn command(&self, source: Option<&Path>) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_migrate-player-preferences"));
        command.current_dir(std::env::temp_dir()).arg(&self.0);
        if let Some(source) = source {
            command.arg("--source").arg(source);
        }
        command
    }

    fn convert(&self, source: Option<&Path>) -> Output {
        self.command(source).output().unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn converts_the_old_readers_toml_dialect_and_both_source_paths() {
    let normal = "[knock]\n\"42\" = \"off\"\n\"43\" = \"airborne\"\n\"18446744073709551615\" = \"always\"\n";
    let inline = "knock = {\n \"42\" = \"off\",\n \"43\" = \"airborne\",\n \"18446744073709551615\" = \"always\",\n}\n";
    for (legacy, explicit) in [
        (normal.to_owned(), false),
        (format!("\u{feff}{normal}"), false),
        (inline.to_owned(), true),
    ] {
        let folder = Folder::new();
        let source = if explicit {
            folder.0.join("old-data/funrounds/player-preferences.toml")
        } else {
            folder.0.join("fr_players.toml")
        };
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, &legacy).unwrap();
        let result = folder.convert(explicit.then_some(&source));
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        let target = folder.store();
        let output: Value = serde_json::from_slice(&fs::read(&target).unwrap()).unwrap();
        assert_eq!(output, json!({"knock":{"42":"off","43":"airborne","18446744073709551615":"always"}}));
        assert_eq!(fs::read_to_string(source).unwrap(), legacy);
        assert_eq!(fs::read_dir(target.parent().unwrap()).unwrap().count(), 1);
    }
}

#[test]
fn rejects_invalid_legacy_sources_without_leaking_accounts_or_creating_a_store() {
    for legacy in [
        "[knock]\n\"private-key\" = malformed",
        "[knock]\n\"private-key\" = \"off\"",
        "[knock]\n\"42\" = \"off\"\n\"42\" = \"always\"",
        "knock = {\n \"42\" = \"off\",\n \"42\" = \"always\",\n}",
        "[knock]\n\"042\" = \"off\"",
        "[knock]\n\"0\" = \"off\"",
        "[knock]\n\"18446744073709551616\" = \"off\"",
        "[knock]\n\"42\" = \"unknown\"",
        "[knock]\n[extra]",
        "",
    ] {
        let folder = Folder::new();
        let source = folder.0.join("fr_players.toml");
        fs::write(&source, legacy).unwrap();
        let result = folder.convert(None);
        assert!(!result.status.success(), "accepted {legacy:?}");
        let error = String::from_utf8(result.stderr).unwrap();
        assert!(error.contains("invalid legacy preferences"));
        assert!(!error.contains("private-key") && !error.contains("18446744073709551616"));
        assert_eq!(fs::read_to_string(source).unwrap(), legacy);
        assert!(!folder.store().exists());
    }
}

#[test]
fn never_replaces_an_existing_valid_or_broken_store() {
    for previous in [r#"{"knock":{"99":"always"}}"#, "corrupt previous target"] {
        let folder = Folder::new();
        let source = folder.0.join("fr_players.toml");
        let original = "[knock]\n\"42\" = \"off\"\n";
        fs::write(&source, original).unwrap();
        let target = folder.store();
        fs::create_dir(target.parent().unwrap()).unwrap();
        fs::write(&target, previous).unwrap();
        let result = folder.convert(None);
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("destination already exists"));
        assert_eq!(fs::read_to_string(target).unwrap(), previous);
        assert_eq!(fs::read_to_string(source).unwrap(), original);
    }
}

#[test]
fn competing_converters_publish_exactly_one_complete_store_without_merging() {
    let folder = Folder::new();
    let sources = [folder.0.join("fr_players.toml"), folder.0.join("other.toml")];
    let originals = ["[knock]\n\"42\" = \"off\"\n", "[knock]\n\"43\" = \"always\"\n"];
    for (source, original) in sources.iter().zip(originals) {
        fs::write(source, original).unwrap();
    }
    let first = folder.command(None).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let second = folder
        .command(Some(&sources[1]))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let output = [first.wait_with_output().unwrap(), second.wait_with_output().unwrap()];
    let [winner, loser] = if output[0].status.success() { [0, 1] } else { [1, 0] };
    assert!(output[winner].status.success());
    assert!(!output[loser].status.success());
    assert!(String::from_utf8_lossy(&output[loser].stderr).contains("destination already exists"));
    let target = folder.store();
    let content: Value = serde_json::from_slice(&fs::read(&target).unwrap()).unwrap();
    assert_eq!(content, [json!({"knock":{"42":"off"}}), json!({"knock":{"43":"always"}})][winner]);
    assert_eq!(fs::read_dir(target.parent().unwrap()).unwrap().count(), 1);
    for (source, original) in sources.iter().zip(originals) {
        assert_eq!(fs::read_to_string(source).unwrap(), original);
    }
}
