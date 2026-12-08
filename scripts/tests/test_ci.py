import importlib.util
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
import re
from unittest.mock import patch
import zipfile


SPEC = importlib.util.spec_from_file_location("ci", Path(__file__).resolve().parents[1] / "ci.py")
ci = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(ci)


class CITests(unittest.TestCase):
    def test_business_files_do_not_embed_machine_specific_paths(self):
        pattern = re.compile(r"(?<!\w)[A-Za-z]:[/\\]|/(?:home|Users)/[^/\s]+/")
        for directory in ("crates", "bindings", "configs", "runtime", "tests", "ui-addon"):
            for path in (ci.ROOT / directory).rglob("*"):
                if path.is_file() and path.suffix in (".rs", ".cpp", ".hpp", ".asm", ".toml", ".txt", ".pplugin", ".json", ".jsonc", ".xml", ".css"):
                    self.assertIsNone(pattern.search(path.read_text("utf-8")), str(path.relative_to(ci.ROOT)))

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.make_repo()

    def write(self, path, text):
        target = self.root / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text, "utf-8")
        return target

    def make_repo(self, version="1.2.3"):
        self.write("Cargo.toml", f'[workspace.package]\nversion = "{version}"\n')
        self.write("Cargo.lock", "\n".join(
            f'[[package]]\nname = "{name}"\nversion = "{version}"'
            for name in ("funrounds-core", "funrounds-plugin")
        ))
        self.write("crates/funrounds-core/src/lib.rs", f'pub const VERSION: &str = "{version}";\n')
        main = {"version": version, "dependencies": [{"name": "s2sdk", "constraints": ">=3.5.2"},
                {"name": "imomoe_native_base", "constraints": ">=0.8.0"}]}
        self.write("packaging/funrounds.pplugin", json.dumps(main))
        self.write("bindings/s2sdk.pplugin", '{"version":"3.5.2"}')
        self.write("bindings/imomoe_native_base.pplugin", '{"version":"0.8.0"}')
        self.write("runtime/s2sdk.json", '{"version":"3.5.2"}')
        self.write("runtime/rust-module.json", '{"version":"1.3.0","linux_library_prefix":"lib"}')
        self.write("configs/funrounds.example.jsonc", '{"schema_version": 2, "modes": []}')
        for language in ("zh-CN", "en"):
            self.write(f"configs/i18n/{language}.jsonc", '{"messages":{"mode.example.name":"Example"}}')
        for schema in ("funrounds", "i18n", "modes", "presets", "world_presets"):
            self.write(f"configs/schemas/{schema}.schema.json", "{}")
        self.write("LICENSE", "License")
        self.write("licenses/dependency.txt", "Dependency notice")

    def assets(self, version="1.2.3"):
        output = self.root / "dist"
        output.mkdir(exist_ok=True)
        for platform in ci.PLATFORMS:
            (output / f"funrounds-{version}-{platform}.zip").write_bytes(b"archive")
        return output

    def env(self):
        event = {"repository": {"default_branch": "main"}, "before": "a" * 40}
        path = self.write("event.json", json.dumps(event))
        return {"GITHUB_EVENT_NAME": "push", "GITHUB_REF": "refs/heads/main", "GITHUB_SHA": "b" * 40,
                "GITHUB_REPOSITORY": "example/project", "GITHUB_EVENT_PATH": str(path)}

    def test_version_and_prerelease_metadata(self):
        self.assertFalse(ci.metadata(self.root)["prerelease"])
        self.make_repo("1.2.3-alpha.test")
        self.assertTrue(ci.metadata(self.root)["prerelease"])
        self.write("crates/funrounds-core/src/lib.rs", 'pub const VERSION: &str = "1.2.3-Alpha Test";')
        self.assertEqual(ci.metadata(self.root)["tag"], "v1.2.3-alpha.test")

    def test_metadata_rejects_stale_versions(self):
        for path in ("Cargo.lock", "packaging/funrounds.pplugin",
                     "crates/funrounds-core/src/lib.rs"):
            with self.subTest(path=path):
                self.make_repo()
                target = self.root / path
                target.write_text(target.read_text("utf-8").replace("1.2.3", "1.2.2"), "utf-8")
                with self.assertRaises(ValueError):
                    ci.metadata(self.root)

    def test_invalid_semver_is_rejected(self):
        for version in ("0.2-Alpha Test", "01.2.3", "1.2.3-alpha.01", "1.2.3\nother=value"):
            with self.subTest(version=version):
                self.write("Cargo.toml", '[workspace.package]\nversion = ' + json.dumps(version))
                with self.assertRaises(ValueError):
                    ci.metadata(self.root)

    def test_release_only_on_default_branch_push(self):
        env = self.env()
        event = json.loads(Path(env["GITHUB_EVENT_PATH"]).read_text("utf-8"))
        self.assertTrue(ci.release_push(event, env))
        for changed in ({"GITHUB_REF": "refs/heads/feature"}, {"GITHUB_EVENT_NAME": "pull_request"}):
            self.assertFalse(ci.release_push(event, dict(env, **changed)))
        self.assertFalse(ci.release_push(dict(event, deleted=True), env))

    @patch.object(ci.subprocess, "run")
    @patch.object(ci.subprocess, "check_output")
    def test_version_change_uses_push_base_not_head_parent(self, output, run):
        before = "a" * 40
        output.side_effect = ["Cargo.toml\n", '[workspace.package]\nversion="1.2.2"']
        self.assertTrue(ci.version_changed({"before": before}, "1.2.3", self.root))
        self.assertIn(f"{before}:Cargo.toml", output.call_args.args[0])
        output.side_effect = ["Cargo.toml\n", '[workspace.package]\nversion="1.2.3"']
        self.assertFalse(ci.version_changed({"before": before}, "1.2.3", self.root))
        self.assertTrue(ci.version_changed({"before": "0" * 40}, "1.2.3", self.root))
        output.side_effect = [""]
        self.assertTrue(ci.version_changed({"before": before}, "1.2.3", self.root))

    def test_package_contains_only_funrounds_and_its_public_resources(self):
        for platform, rust_name in ci.PLATFORMS.items():
            with self.subTest(platform=platform):
                rust_entry = "funrounds_plugin.dll" if platform == "windows-x64" else "libfunrounds_plugin.so"
                self.write(f"target/release/{rust_name}", "binary")
                self.write("target/release/libplugify-plugin-s2sdk.so", "stale SDK binary")
                self.write("target/release/imomoe-native-base.dll", "unrelated plugin")
                self.write("configs/fr_players.jsonc", "private preferences")
                self.write("configs/funrounds.jsonc", "private modes")
                self.write("configs/presets/private.jsonc", "private preset")
                self.write("configs/world_presets/private.jsonc", "private world preset")
                self.write("docs/private.txt", "not an artifact")
                archive = ci.package(platform, self.root / "dist", self.root)
                with zipfile.ZipFile(archive) as bundle:
                    names = bundle.namelist()
                    self.assertEqual(
                        [name for name in names if name.startswith("addons/plugify/envs/")],
                        [f"addons/plugify/envs/funrounds/bin/{rust_entry}", "addons/plugify/envs/funrounds/funrounds.pplugin"],
                    )
                    self.assertIn("licenses/dependency.txt", names)
                    self.assertIn("addons/plugify/configs/funrounds/funrounds.example.jsonc", names)
                    for schema in ("funrounds", "i18n", "modes", "presets", "world_presets"):
                        self.assertIn(f"addons/plugify/configs/funrounds/schemas/{schema}.schema.json", names)
                    for language in ("zh-CN", "en"):
                        self.assertIn(f"addons/plugify/configs/funrounds/i18n/{language}.jsonc", names)
                    self.assertFalse(any("fr_players" in name or "private" in name or name.endswith("/funrounds.jsonc") for name in names))

    def test_missing_binary_fails_before_creating_archive(self):
        with self.assertRaisesRegex(ValueError, "Missing or empty"):
            ci.package("windows-x64", self.root / "dist", self.root)
        self.assertFalse((self.root / "dist").exists())

    def test_metadata_rejects_runtime_sdk_mismatch(self):
        for path in ("bindings/s2sdk.pplugin", "runtime/s2sdk.json"):
            with self.subTest(path=path):
                self.make_repo()
                self.write(path, '{"version":"3.0.0"}')
                with self.assertRaisesRegex(ValueError, "S2SDK runtime dependency"):
                    ci.metadata(self.root)

    def test_package_rejects_missing_config_resources(self):
        self.write("target/release/funrounds_plugin.dll", "binary")
        (self.root / "configs/i18n/en.jsonc").unlink()
        with self.assertRaisesRegex(ValueError, "Missing or empty"):
            ci.package("windows-x64", self.root / "dist", self.root)
        self.assertFalse((self.root / "dist").exists())

    @patch.object(ci.subprocess, "check_output")
    def test_linux_abi_comparison_is_not_decimal(self, output):
        output.side_effect = ["GLIBC_2.2.5 GLIBC_2.7 GLIBC_2.31", "NEEDED libc.so.6"]
        ci.check_linux_abi([Path("sample.so")])
        output.side_effect = ["GLIBC_2.32"]
        with self.assertRaises(ValueError):
            ci.check_linux_abi([Path("sample.so")])

    @patch.object(ci.subprocess, "check_output")
    def test_linux_binaries_do_not_depend_on_build_machine_paths(self, output):
        for dynamic in ("(RUNPATH) Library runpath: [$ORIGIN:/workspace/sdk/lib]",
                        "(NEEDED) Shared library: [/workspace/sdk/libv8.so]"):
            output.side_effect = ["GLIBC_2.29", dynamic]
            with self.assertRaisesRegex(ValueError, "Build-machine"):
                ci.check_linux_abi([Path("sample.so")])
        output.side_effect = ["GLIBC_2.29", "(RUNPATH) Library runpath: [$ORIGIN]"]
        ci.check_linux_abi([Path("sample.so")])
        output.side_effect = ["GLIBC_2.31", "Shared library: [libstdc++.so.6]"]
        with self.assertRaises(ValueError):
            ci.check_linux_abi([Path("sample.so")])

    @patch.object(ci, "version_changed", return_value=True)
    @patch.object(ci, "gh_json")
    @patch.object(ci.subprocess, "run")
    def test_release_stages_draft_then_publishes_exact_sha(self, run, api, changed):
        api.side_effect = [None, None]
        ci.publish(self.assets(), self.env(), self.root)
        create, publish = [call.args[0] for call in run.call_args_list]
        self.assertIn("--draft", create)
        self.assertIn("b" * 40, create)
        notes = create[create.index("--notes") + 1]
        self.assertIn("Rust language module 1.3.0", notes)
        self.assertIn("s2sdk >=3.5.2", notes)
        self.assertIn("imomoe_native_base >=0.8.0", notes)
        self.assertIn(f"{ci.NATIVE_BASE_RELEASES}/tag/v0.8.0", notes)
        self.assertIn("schema v2", notes)
        self.assertIn("--draft=false", publish)
        self.assertIn("--prerelease=false", publish)

    @patch.object(ci, "version_changed", return_value=True)
    @patch.object(ci, "gh_json")
    @patch.object(ci.subprocess, "run")
    def test_prerelease_and_draft_retry(self, run, api, changed):
        self.make_repo("1.2.3-alpha.test")
        api.side_effect = [None, {"draft": True, "target_commitish": "b" * 40}]
        ci.publish(self.assets("1.2.3-alpha.test"), self.env(), self.root)
        self.assertIn("--clobber", run.call_args_list[0].args[0])
        self.assertIn("--prerelease=true", run.call_args_list[-1].args[0])
        self.assertIn("--latest=false", run.call_args_list[-1].args[0])

    @patch.object(ci, "version_changed", return_value=True)
    @patch.object(ci, "gh_json")
    @patch.object(ci.subprocess, "run")
    def test_existing_tag_cannot_be_moved(self, run, api, changed):
        api.return_value = {"object": {"type": "commit", "sha": "c" * 40}}
        with self.assertRaisesRegex(ValueError, "different commit"):
            ci.publish(self.assets(), self.env(), self.root)
        run.assert_not_called()

    @patch.object(ci, "version_changed", return_value=False)
    @patch.object(ci, "gh_json")
    def test_unchanged_version_never_accesses_release_api(self, api, changed):
        with self.assertRaisesRegex(ValueError, "version-changing"):
            ci.publish(self.assets(), self.env(), self.root)
        api.assert_not_called()

    @patch.object(ci, "version_changed", return_value=True)
    @patch.object(ci, "gh_json")
    def test_missing_platform_archive_never_accesses_release_api(self, api, changed):
        assets = self.assets()
        next(assets.iterdir()).unlink()
        with self.assertRaisesRegex(ValueError, "Both platform"):
            ci.publish(assets, self.env(), self.root)
        api.assert_not_called()

    @patch.object(ci, "version_changed", return_value=True)
    @patch.object(ci, "gh_json")
    @patch.object(ci.subprocess, "run")
    def test_published_release_rerun_is_read_only(self, run, api, changed):
        assets = self.assets()
        api.side_effect = [{"object": {"type": "commit", "sha": "b" * 40}},
                           {"draft": False, "prerelease": False, "assets": [{"name": path.name, "size": 10} for path in assets.iterdir()]}]
        ci.publish(assets, self.env(), self.root)
        run.assert_not_called()

    @patch.object(ci.subprocess, "run")
    def test_api_error_is_not_treated_as_missing_release(self, run):
        run.return_value = subprocess.CompletedProcess([], 1, "", "authentication failed (HTTP 401)")
        with self.assertRaises(RuntimeError):
            ci.gh_json("example", missing=True)
        run.return_value = subprocess.CompletedProcess([], 1, "", "Not Found (HTTP 404)")
        self.assertIsNone(ci.gh_json("example", missing=True))


if __name__ == "__main__":
    unittest.main()
