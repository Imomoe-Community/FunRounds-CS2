// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use funrounds_core::player_preferences::{RELATIVE_PATH, SavedPreferences};
use rand::TryRng;
use std::{
    env,
    fs::{self, OpenOptions},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

const USAGE: &str = "Usage: migrate-player-preferences <Plugify configs directory> [--source <legacy TOML>]";
const EXISTS: &str = "destination already exists; no preferences were replaced or merged";
const INVALID: &str = "invalid legacy preferences; repair the source before converting";
const OUTPUT: &str = "could not create the destination";

fn convert(configs: &Path, source: Option<&Path>) -> Result<(), &'static str> {
    let target = configs.join(RELATIVE_PATH);
    match target.symlink_metadata() {
        Ok(_) => return Err(EXISTS),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(_) => return Err(OUTPUT),
    }
    let source = source.map_or_else(|| configs.join("fr_players.toml"), Path::to_path_buf);
    let text = fs::read_to_string(source).map_err(|error| {
        if error.kind() == ErrorKind::InvalidData {
            INVALID
        } else {
            "could not read legacy preferences"
        }
    })?;
    // Use the last TOML reader and the same validation as the runtime, but never print parser errors with account keys.
    let saved: SavedPreferences = toml::from_str(&text).map_err(|_| INVALID)?;
    saved.validate_accounts().map_err(|_| INVALID)?;
    let json = serde_json::to_string_pretty(&saved).map_err(|_| "could not encode preferences")?;
    publish(&target, &json).map_err(|error| if error.kind() == ErrorKind::AlreadyExists { EXISTS } else { OUTPUT })
}

fn publish(target: &Path, json: &str) -> io::Result<()> {
    fs::create_dir_all(target.parent().expect("the preference file has a parent"))?;
    let nonce = rand::rngs::SysRng.try_next_u64().map_err(io::Error::other)?;
    let staged = target.with_extension(format!("jsonc.{nonce:016x}.tmp"));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&staged)?;
    let result = file
        .write_all(json.as_bytes())
        .and_then(|()| file.write_all(b"\n"))
        .and_then(|()| file.sync_all());
    drop(file);
    // Unlike rename, this atomically publishes the complete file only if no target exists.
    let result = result.and_then(|()| fs::hard_link(&staged, target));
    let _ = fs::remove_file(staged);
    result
}

fn main() -> ExitCode {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    let (configs, source) = match args.as_slice() {
        [flag] if flag == "--help" || flag == "-h" => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        [configs] => (PathBuf::from(configs), None),
        [configs, flag, source] if flag == "--source" => (PathBuf::from(configs), Some(Path::new(source))),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match convert(&configs, source) {
        Ok(()) => {
            println!("Created {RELATIVE_PATH}; the legacy source is unchanged.");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
