// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{fs, path::PathBuf, process::ExitCode};

fn run() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let usage = "usage: generate-config-schema --out-dir <dir> [--check]";
    if args.next().is_none_or(|flag| flag != "--out-dir") {
        return Err(usage.into());
    }
    let dir = PathBuf::from(args.next().ok_or(usage)?);
    let check = match args.next() {
        None => false,
        Some(flag) if flag == "--check" && args.next().is_none() => true,
        _ => return Err(usage.into()),
    };
    if !check {
        fs::create_dir_all(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    }
    for (file, schema) in funrounds_core::config_schemas() {
        let path = dir.join(file);
        if check {
            let contents = fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
            if contents != schema.as_bytes() {
                return Err(format!("{} is out of date; regenerate the configuration schemas", path.display()));
            }
        } else {
            fs::write(&path, schema).map_err(|error| format!("{}: {error}", path.display()))?;
        }
    }
    Ok(())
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
