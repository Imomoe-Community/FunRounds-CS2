// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use funrounds_core::migrate::{MAIN_PATH, MigrateInput, MigrateOptions, PRESETS_PATH, WORLD_PRESETS_PATH, migrate_v1_set};
use std::{
    collections::BTreeSet,
    env, fs, io,
    io::Write,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::atomic::{AtomicU64, Ordering},
};

const USAGE: &str =
    "usage: funrounds-migrate --input <v1_dir_or_main_jsonc> --output <v2_dir> [--allow-v2-numeric-stacking] [--allow-fallback] [--force]";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let mut input = None;
    let mut output = None;
    let mut force = false;
    let mut options = MigrateOptions::default();
    let mut args = env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--input") if input.is_none() => input = Some(PathBuf::from(args.next().ok_or(USAGE)?)),
            Some("--output") if output.is_none() => output = Some(PathBuf::from(args.next().ok_or(USAGE)?)),
            Some("--force") => force = true,
            Some("--allow-fallback") => options.allow_i18n_fallback = true,
            Some("--allow-v2-numeric-stacking") => options.allow_v2_numeric_stacking = true,
            Some("--help" | "-h") if input.is_none() && output.is_none() => {
                println!("{USAGE}");
                return Ok(());
            }
            _ => return Err(USAGE.into()),
        }
    }
    let (mut input, output) = input.zip(output).ok_or(USAGE)?;
    if input.is_dir() {
        input = input.join(MAIN_PATH);
    }
    let input_path = std::path::absolute(&input).map_err(|err| at(&input, err))?;
    let parent = input_path.parent().ok_or(USAGE)?;
    let root = fs::canonicalize(parent).map_err(|err| at(parent, err))?;
    let main = fs::canonicalize(&input_path).map_err(|err| at(&input, err))?;
    let output = std::path::absolute(&output).map_err(|err| at(&output, err))?;
    let output = canonical_destination(&output)?;
    let mut sources = vec![main.clone()];
    reject_input_path(&output, &root, &sources)?;
    if let Some(existing) = directory_names(&output)?
        && !force
        && !existing.is_empty()
    {
        return Err(format!(
            "{}: output directory is non-empty; use --force to replace matching files",
            output.display()
        ));
    }
    let main_source = fs::read_to_string(&main).map_err(|err| at(&main, err))?;
    let modes = read_fragments(&root, "modes", &mut sources)?.unwrap_or_default();
    let i18n = read_fragments(&root, "i18n", &mut sources)?;
    let migrated = migrate_v1_set(
        &MigrateInput {
            main_path: &input.to_string_lossy(),
            main_source: &main_source,
            modes,
            i18n,
        },
        &options,
    )?;
    let files = [
        (MAIN_PATH.into(), migrated.main),
        (PRESETS_PATH.into(), migrated.presets),
        (WORLD_PRESETS_PATH.into(), migrated.world_presets),
    ]
    .into_iter()
    .chain(migrated.modes)
    .chain(migrated.i18n)
    .collect::<Vec<_>>();

    // A stale fragment would be loaded alongside the checked migration. Keep
    // unrelated files intact, and require a clean destination for such a set.
    let expected: BTreeSet<_> = files.iter().map(|(path, _)| path.as_str()).collect();
    for dir in ["modes", "presets", "world_presets", "i18n"] {
        let directory = output.join(dir);
        preflight_target(&directory, &root, &sources)?;
        for name in directory_names(&directory)?.unwrap_or_default() {
            let path = directory.join(&name);
            if is_jsonc(&name) && is_file(&path)? && !expected.contains(format!("{dir}/{}", name.display()).as_str()) {
                return Err(format!(
                    "{}: extra JSONC fragment; move it out or choose an empty output directory",
                    path.display()
                ));
            }
        }
    }
    for (relative, _) in &files {
        preflight_target(&output.join(relative), &root, &sources)?;
    }
    for (relative, source) in files {
        let path = output.join(relative);
        let parent = path.parent().expect("output path has a parent");
        fs::create_dir_all(parent).map_err(|err| at(parent, err))?;
        write_replacing(&path, &source)?;
    }
    for warning in migrated.warnings {
        eprintln!("warning: {warning}");
    }
    Ok(())
}

fn write_replacing(path: &Path, contents: &str) -> Result<(), String> {
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    let parent = path.parent().expect("output path has a parent");
    let (temp, mut file) = loop {
        let counter = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let temp = parent.join(format!(".funrounds-migrate-{}-{counter}.tmp", std::process::id()));
        match fs::OpenOptions::new().write(true).create_new(true).open(&temp) {
            Ok(file) => break (temp, file),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(at(&temp, err)),
        }
    };
    let written = file.write_all(contents.as_bytes());
    drop(file);
    if let Err(err) = written {
        let _ = fs::remove_file(&temp);
        return Err(at(&temp, err));
    }

    // Replace the directory entry, so an existing hard link cannot truncate its source.
    if let Err(err) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(at(path, err));
    }
    Ok(())
}

fn canonical_destination(path: &Path) -> Result<PathBuf, String> {
    let mut ancestor = path;
    let mut missing = Vec::new();
    loop {
        match fs::symlink_metadata(ancestor) {
            Ok(_) => {
                let mut target = fs::canonicalize(ancestor).map_err(|err| at(ancestor, err))?;
                target.extend(missing.into_iter().rev());
                return Ok(target);
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                // Resolve the existing ancestor before attaching unwritten components.
                let (parent, name) = ancestor.parent().zip(ancestor.file_name()).ok_or_else(|| at(ancestor, err))?;
                missing.push(name);
                ancestor = parent;
            }
            Err(err) => return Err(at(ancestor, err)),
        }
    }
}

fn inside(path: &Path, root: &Path) -> bool {
    if cfg!(windows) {
        let mut components = path.components();
        root.components().all(|root| {
            components.next().is_some_and(|part| {
                part.as_os_str()
                    .as_encoded_bytes()
                    .eq_ignore_ascii_case(root.as_os_str().as_encoded_bytes())
            })
        })
    } else {
        path.starts_with(root)
    }
}

fn same_path(left: &Path, right: &Path) -> bool {
    inside(left, right) && inside(right, left)
}

fn reject_input_path(target: &Path, root: &Path, sources: &[PathBuf]) -> Result<(), String> {
    if inside(target, root) || sources.iter().any(|source| same_path(target, source)) {
        return Err(format!("{}: output overlaps the v1 input", target.display()));
    }
    Ok(())
}

fn preflight_target(path: &Path, root: &Path, sources: &[PathBuf]) -> Result<(), String> {
    let target = canonical_destination(path)?;
    reject_input_path(&target, root, sources)?;
    if !same_path(&target, path) {
        return Err(format!("{}: managed output path aliases {}", path.display(), target.display()));
    }
    Ok(())
}

fn read_fragments(root: &Path, directory: &str, sources: &mut Vec<PathBuf>) -> Result<Option<Vec<(String, String)>>, String> {
    let dir = root.join(directory);
    let Some(names) = directory_names(&dir)? else { return Ok(None) };
    let mut fragments = Vec::new();
    for name in names.into_iter().filter(|name| is_jsonc(name)) {
        let path = dir.join(&name);
        if !is_file(&path)? {
            continue;
        }
        let name = name.to_str().ok_or_else(|| format!("{}: JSONC filename is not UTF-8", path.display()))?;
        let canonical = fs::canonicalize(&path).map_err(|err| at(&path, err))?;
        let source = fs::read_to_string(&canonical).map_err(|err| at(&path, err))?;
        sources.push(canonical);
        fragments.push((format!("{directory}/{name}"), source));
    }
    Ok(Some(fragments))
}

fn is_file(path: &Path) -> Result<bool, String> {
    fs::metadata(path).map(|metadata| metadata.is_file()).map_err(|err| at(path, err))
}

fn is_jsonc(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("jsonc"))
}

fn directory_names(path: &Path) -> Result<Option<Vec<PathBuf>>, String> {
    match fs::read_dir(path) {
        Ok(entries) => entries
            .map(|entry| entry.map(|entry| PathBuf::from(entry.file_name())).map_err(|err| at(path, err)))
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(at(path, error)),
    }
}

fn at(path: &Path, error: io::Error) -> String {
    format!("{}: {error}", path.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_paths_protect_input_subtree_and_individual_sources() {
        let input = Path::new("root/v1");
        let source = PathBuf::from("extra/catalog.jsonc");
        let sources = [source.clone()];
        assert!(reject_input_path(input, input, &sources).is_err());
        assert!(reject_input_path(&input.join("nested"), input, &sources).is_err());
        assert!(reject_input_path(&source, input, &sources).is_err());
        assert!(reject_input_path(Path::new("root/v10/nested"), input, &sources).is_ok());
    }
}
