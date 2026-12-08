"""Validate release metadata, package FunRounds, and publish successful CI builds."""

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import tomllib
import zipfile


ROOT = Path(__file__).resolve().parents[1]
SEMVER = re.compile(
    r"(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)"
    r"(?:-([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?"
    r"(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?"
)
PLATFORMS = {
    "windows-x64": "funrounds_plugin.dll",
    "linux-x64": "libfunrounds_plugin.so",
}
NATIVE_BASE_RELEASES = "https://github.com/Imomoe-Community/Imomoe-NativeBase-CS2/releases"


def metadata(root=ROOT):
    version = tomllib.loads((root / "Cargo.toml").read_text("utf-8"))["workspace"]["package"]["version"]
    match = SEMVER.fullmatch(version)
    if not match or any(part.isdigit() and len(part) > 1 and part[0] == "0" for part in (match[4] or "").split(".")):
        raise ValueError("workspace.package.version must be a valid SemVer")
    main = json.loads((root / "packaging/funrounds.pplugin").read_text("utf-8"))
    if main["version"] != version:
        raise ValueError("Cargo.toml and the FunRounds manifest must have the same version")
    binding = json.loads((root / "bindings/s2sdk.pplugin").read_text("utf-8"))
    runtime = json.loads((root / "runtime/s2sdk.json").read_text("utf-8"))
    constraint = next(item["constraints"] for item in main["dependencies"] if item["name"] == "s2sdk")
    sdk_version = binding["version"]
    if runtime["version"] != sdk_version or constraint not in (f"={sdk_version}", f">={sdk_version}"):
        raise ValueError("S2SDK runtime dependency, runtime pin, and binding version must agree")
    packages = tomllib.loads((root / "Cargo.lock").read_text("utf-8"))["package"]
    for name in ("funrounds-core", "funrounds-plugin"):
        if next(package["version"] for package in packages if package["name"] == name) != version:
            raise ValueError("Cargo.lock workspace versions are stale; run cargo check")
    source = (root / "crates/funrounds-core/src/lib.rs").read_text("utf-8")
    label = re.search(r'pub const VERSION: &str = "([^"\n]+)";', source)
    display = label[1] if label else version
    if label:
        normalized = re.fullmatch(r"(\d+\.\d+(?:\.\d+)?)(?:-([A-Za-z0-9. -]+))?", display)
        if not normalized:
            raise ValueError("VERSION display label must identify the workspace version")
        number, suffix = normalized.groups()
        number += ".0" if number.count(".") == 1 else ""
        normalized_version = number + ("-" + suffix.lower().replace(" ", ".") if suffix else "")
        if normalized_version != version.split("+")[0]:
            raise ValueError("Update the core VERSION display label with the workspace version")
    return {"version": version, "tag": f"v{version}", "prerelease": bool(match[4]), "display": display}


def version_changed(event, current, root=ROOT):
    before = event["before"]
    if set(before) == {"0"}:
        return True
    if not re.fullmatch(r"[0-9a-f]{40,64}", before):
        raise ValueError("Invalid push base commit")
    subprocess.run(["git", "cat-file", "-e", f"{before}^{{commit}}"], cwd=root, check=True)
    exists = subprocess.check_output(["git", "ls-tree", "--name-only", before, "--", "Cargo.toml"], cwd=root, text=True)
    if not exists.strip():
        return True
    source = subprocess.check_output(["git", "show", f"{before}:Cargo.toml"], cwd=root, text=True)
    previous = tomllib.loads(source)["workspace"]["package"]["version"]
    return previous != current


def release_push(event, env):
    return (
        env.get("GITHUB_EVENT_NAME") == "push"
        and not event.get("deleted", False)
        and env.get("GITHUB_REF") == f"refs/heads/{event['repository']['default_branch']}"
    )


def package(platform, output_dir, root=ROOT):
    info = metadata(root)
    rust_name = PLATFORMS[platform]
    rust_entry = rust_name
    if platform == "linux-x64":
        runtime = json.loads((root / "runtime/rust-module.json").read_text("utf-8"))
        rust_entry = f"{runtime['linux_library_prefix']}funrounds_plugin.so"
    envs = "addons/plugify/envs"
    entries = {
        f"{envs}/funrounds/bin/{rust_entry}": root / "target/release" / rust_name,
        f"{envs}/funrounds/funrounds.pplugin": root / "packaging/funrounds.pplugin",
        "LICENSE": root / "LICENSE",
    }
    config_root = "addons/plugify/configs/funrounds"
    for relative in ("funrounds.example.jsonc", "i18n/en.jsonc", "i18n/zh-CN.jsonc",
                     "schemas/funrounds.schema.json", "schemas/i18n.schema.json", "schemas/modes.schema.json",
                     "schemas/presets.schema.json", "schemas/world_presets.schema.json"):
        entries[f"{config_root}/{relative}"] = root / "configs" / relative
    for path in (root / "licenses").rglob("*"):
        if path.is_file():
            entries[path.relative_to(root).as_posix()] = path
    for path in entries.values():
        if not path.is_file() or path.stat().st_size == 0:
            raise ValueError(f"Missing or empty package input: {path}")
    output_dir.mkdir(parents=True, exist_ok=True)
    archive = output_dir / f"funrounds-{info['version']}-{platform}.zip"
    with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as bundle:
        for name, path in sorted(entries.items()):
            bundle.write(path, name)
    return archive


def gh_json(endpoint, missing=False):
    result = subprocess.run(["gh", "api", endpoint], text=True, capture_output=True)
    if result.returncode:
        if missing and "(HTTP 404)" in result.stderr:
            return None
        raise RuntimeError(result.stderr.strip())
    return json.loads(result.stdout)


def check_linux_abi(paths):
    for path in paths:
        versions = subprocess.check_output(["readelf", "--version-info", str(path)], text=True)
        required = [tuple(map(int, value.split("."))) for value in re.findall(r"GLIBC_([0-9.]+)", versions)]
        if not required or max(required) > (2, 31):
            raise ValueError(f"Unsupported glibc requirement in {path}")
        dynamic = subprocess.check_output(["readelf", "-d", str(path)], text=True)
        if "Shared library: [libstdc++" in dynamic:
            raise ValueError(f"Unexpected shared C++ runtime in {path}")
        needed = re.findall(r"Shared library: \[([^]]+)\]", dynamic)
        rpaths = re.findall(r"\((?:RUNPATH|RPATH)\).*?\[([^]]*)\]", dynamic)
        if any("/" in name for name in needed) or any(entry.startswith("/") for value in rpaths for entry in value.split(":")):
            raise ValueError(f"Build-machine library path in {path}")


def publish(artifact_dir, env=os.environ, root=ROOT):
    info = metadata(root)
    event = json.loads(Path(env["GITHUB_EVENT_PATH"]).read_text("utf-8"))
    if not release_push(event, env) or not version_changed(event, info["version"], root):
        raise ValueError("Publishing requires a version-changing push to the default branch")
    sha, repo, tag = env["GITHUB_SHA"], env["GITHUB_REPOSITORY"], info["tag"]
    if not re.fullmatch(r"[0-9a-f]{40,64}", sha) or not re.fullmatch(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+", repo):
        raise ValueError("Invalid release repository or commit")
    assets = [artifact_dir / f"funrounds-{info['version']}-{platform}.zip" for platform in PLATFORMS]
    if any(not path.is_file() or path.stat().st_size == 0 for path in assets):
        raise ValueError("Both platform archives are required before publishing")
    reference = gh_json(f"repos/{repo}/git/ref/tags/{tag}", missing=True)
    if reference:
        obj = reference["object"]
        while obj["type"] == "tag":
            obj = gh_json(f"repos/{repo}/git/tags/{obj['sha']}")["object"]
        if obj["type"] != "commit" or obj["sha"] != sha:
            raise ValueError("Existing release tag points to a different commit; refusing to move it")
    release = gh_json(f"repos/{repo}/releases/tags/{tag}", missing=True)
    if release and not release["draft"]:
        available = {asset["name"] for asset in release["assets"] if asset["size"] > 0}
        if not reference or release["prerelease"] != info["prerelease"] or not {path.name for path in assets} <= available:
            raise ValueError("Published release is incomplete; refusing to overwrite it")
        print(f"{tag} already published for this commit")
        return
    if release:
        if release["target_commitish"] != sha:
            raise ValueError("Existing draft targets a different commit")
        command = ["gh", "release", "upload", tag, *map(str, assets), "--clobber", "--repo", repo]
    else:
        main = json.loads((root / "packaging/funrounds.pplugin").read_text("utf-8"))
        required = (item for item in main["dependencies"] if not item.get("optional", False))
        dependencies = ", ".join(f"{item['name']} {item['constraints']}" for item in required)
        native_base = json.loads((root / "bindings/imomoe_native_base.pplugin").read_text("utf-8"))
        rust_module = json.loads((root / "runtime/rust-module.json").read_text("utf-8"))
        runtime_release = f"{NATIVE_BASE_RELEASES}/tag/v{native_base['version']}"
        notes = (f"Requires Plugify with the C++ language module and Rust language module {rust_module['version']}, "
                 f"plus {dependencies}.\n\n"
                 f"Install the NativeBase and matching S2SDK archives from the [NativeBase release]({runtime_release}) "
                 "for your platform, then install the FunRounds archive. "
                 "The FunRounds archive contains the plugin and a generic `funrounds.example.jsonc` using schema v2.")
        command = ["gh", "release", "create", tag, *map(str, assets), "--draft", "--target", sha,
                   "--title", info["display"], "--notes", notes, "--generate-notes", "--repo", repo]
        if info["prerelease"]:
            command += ["--prerelease"]
    subprocess.run(command, cwd=root, check=True)
    command = ["gh", "release", "edit", tag, "--draft=false", f"--prerelease={str(info['prerelease']).lower()}", "--repo", repo]
    if info["prerelease"]:
        command += ["--latest=false"]
    subprocess.run(command, cwd=root, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("version")
    pack = commands.add_parser("package")
    pack.add_argument("--platform", choices=PLATFORMS, required=True)
    pack.add_argument("--output-dir", type=Path, default=Path("dist"))
    release = commands.add_parser("release")
    release.add_argument("--artifacts", type=Path, default=Path("dist"))
    abi = commands.add_parser("abi")
    abi.add_argument("paths", type=Path, nargs="+")
    args = parser.parse_args()
    if args.command == "version":
        info = metadata()
        event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text("utf-8")) if os.environ.get("GITHUB_EVENT_PATH") else {}
        info["release"] = release_push(event, os.environ) and version_changed(event, info["version"])
        lines = [f"{key}={str(value).lower() if isinstance(value, bool) else value}" for key, value in info.items()]
        print("\n".join(lines))
        if os.environ.get("GITHUB_OUTPUT"):
            with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
                output.write("\n".join(lines) + "\n")
    elif args.command == "package":
        print(package(args.platform, args.output_dir))
    elif args.command == "release":
        publish(args.artifacts)
    else:
        check_linux_abi(args.paths)


if __name__ == "__main__":
    main()
