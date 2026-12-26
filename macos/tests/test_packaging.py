"""Packaging failures must preserve installed artifacts and reject host dependencies."""

import importlib.util
import io
import json
import plistlib
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import MagicMock, patch

sys.dont_write_bytecode = True
ROOT = Path(__file__).resolve().parents[2]


def load_script(name):
    spec = importlib.util.spec_from_file_location(name, ROOT / "scripts" / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


packaging = load_script("bundle-macos")
libraries = load_script("bundle-macos-libs")


class PackagingTests(unittest.TestCase):
    def test_busy_image_retries_only_the_interrupted_step(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            image = root / "Teams.dmg"
            contents = root / "dmg"
            contents.mkdir()
            attempts = []

            def hdiutil(tool, operation, *args, **kwargs):
                self.assertEqual(tool, "hdiutil")
                self.assertEqual(args[-1], str(image))
                attempts.append(operation)
                if operation == "create":
                    self.assertFalse(image.exists())
                    if len(attempts) == 1:
                        image.write_bytes(b"partial")
                        raise subprocess.CalledProcessError(1, operation, stderr="hdiutil: create failed - Resource busy\n")
                    image.write_bytes(b"complete")
                else:
                    self.assertEqual(image.read_bytes(), b"complete")
                    if attempts.count("verify") <= 4:
                        raise subprocess.CalledProcessError(1, operation, stderr="hdiutil: verify failed - Resource temporarily unavailable\n")

            with (
                patch.object(packaging, "run", side_effect=hdiutil),
                patch.object(packaging.time, "sleep") as sleep,
                patch("sys.stderr", io.StringIO()),
            ):
                packaging.build_image(contents, image)
            self.assertEqual(attempts, ["create"] * 2 + ["verify"] * 5)
            self.assertEqual(sleep.call_count, 5)

    def test_image_corruption_is_fatal_and_busy_retries_are_bounded(self):
        for reason, retries in (("invalid checksum", 0), ("Resource busy", 6)):
            failure = subprocess.CalledProcessError(1, "verify", stderr=f"hdiutil: verify failed - {reason}\n")
            with (
                self.subTest(reason=reason),
                patch.object(packaging, "run", side_effect=[None] + [failure] * (retries + 1)) as run,
                patch.object(packaging.time, "sleep") as sleep,
                patch("sys.stderr", io.StringIO()),
            ):
                with self.assertRaises(subprocess.CalledProcessError):
                    packaging.build_image(Path("dmg"), Path("Teams.dmg"))
                self.assertEqual(run.call_count, 2 + retries)
                self.assertEqual(sleep.call_count, retries)
                self.assertLessEqual(sum(call.args[0] for call in sleep.call_args_list), 60)

    def test_package_architecture_comes_from_the_compiled_binary(self):
        binary = Path("target/x86_64-apple-darwin/release/teams")
        for architecture in ("x86_64", "arm64"):
            with self.subTest(architecture=architecture), patch.object(packaging, "run") as inspect:
                inspect.return_value.stdout = architecture + "\n"
                self.assertEqual(packaging.binary_architecture(binary), architecture)
                inspect.assert_called_once_with("lipo", "-archs", str(binary), capture_output=True, text=True)

    def test_multiple_slices_cannot_be_labelled_as_one_architecture(self):
        with patch.object(packaging, "run") as inspect:
            inspect.return_value.stdout = "x86_64 arm64\n"
            with self.assertRaisesRegex(RuntimeError, "x86_64 arm64"):
                packaging.binary_architecture(Path("teams"))

    def test_build_takes_helper_from_core_and_executable_from_app(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            executable = root / "teams"
            helper = root / "core/teams-macos"
            helper.parent.mkdir()
            executable.touch()
            helper.touch()
            messages = [
                {"package_id": "core", "reason": "build-script-executed", "out_dir": str(helper.parent)},
                {"package_id": "app", "reason": "build-script-executed", "out_dir": str(root / "app")},
                {"package_id": "app", "reason": "compiler-artifact", "executable": str(executable)},
            ]
            process = MagicMock()
            process.__enter__.return_value = process
            process.stdout = io.StringIO("\n".join(json.dumps(message) for message in messages))
            process.wait.return_value = 0
            with patch.object(packaging.subprocess, "Popen", return_value=process) as popen:
                self.assertEqual(packaging.build("release", "app", "core"), (executable, helper))
            command = popen.call_args.args[0]
            self.assertNotIn("--config", command)
            self.assertEqual(command[command.index("--manifest-path") + 1], "ui-rune/Cargo.toml")
            self.assertEqual(command[command.index("--bin") + 1], "teams")
            self.assertEqual(command[command.index("--features") + 1], "desktop-launch")
            self.assertIn("--locked", command)

    def test_build_passes_patch_config_when_provided(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            executable = root / "teams"
            helper = root / "core/teams-macos"
            config = root / "config.toml"
            helper.parent.mkdir()
            executable.touch()
            helper.touch()
            messages = [
                {"package_id": "core", "reason": "build-script-executed", "out_dir": str(helper.parent)},
                {"package_id": "app", "reason": "compiler-artifact", "executable": str(executable)},
            ]
            process = MagicMock()
            process.__enter__.return_value = process
            process.stdout = io.StringIO("\n".join(json.dumps(message) for message in messages))
            process.wait.return_value = 0
            with patch.object(packaging.subprocess, "Popen", return_value=process) as popen:
                self.assertEqual(packaging.build("release", "app", "core", config=config), (executable, helper))
            command = popen.call_args.args[0]
            self.assertEqual(command[command.index("--config") + 1], str(config))

    def test_rune_bundle_declares_the_executable_links_and_privacy_usage(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            binary = root / "teams"
            binary.write_bytes(b"fixture")
            app = root / "Teams.app"
            packaging.rune_bundle(app, binary, "0.1.0")
            packaging.complete_plist(app)
            info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
            self.assertEqual(info["CFBundleIdentifier"], "gg.augie.teams-rune")
            self.assertEqual(info["CFBundleName"], "Teams")
            self.assertEqual(info["CFBundleExecutable"], "teams")
            self.assertEqual(info["CFBundleURLTypes"][0]["CFBundleURLSchemes"], ["msteams"])
            self.assertTrue(info["NSCameraUsageDescription"])
            self.assertTrue(info["NSMicrophoneUsageDescription"])
            self.assertEqual((app / "Contents/MacOS" / info["CFBundleExecutable"]).read_bytes(), b"fixture")

    def test_source_archive_has_unknown_revision(self):
        with tempfile.TemporaryDirectory() as directory:
            with patch.object(packaging, "ROOT", Path(directory)):
                self.assertEqual(packaging.source_revision(), "unknown")

    def test_missing_git_has_unknown_revision(self):
        with patch.object(packaging, "run", side_effect=FileNotFoundError("git")):
            self.assertEqual(packaging.source_revision(), "unknown")

    def test_available_revision_preserves_dirty_marker(self):
        result = subprocess.CompletedProcess([], 0, stdout="062b8d2-dirty\n")
        with patch.object(packaging, "run", return_value=result):
            self.assertEqual(packaging.source_revision(), "062b8d2-dirty")

    def test_replacing_app_preserves_old_executable_until_publish_finishes(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            stage = root / "stage"
            stage.mkdir()
            old = root / "Teams Client.app"
            new = stage / old.name
            old.mkdir()
            new.mkdir()
            (old / "executable").write_text("old")
            (new / "executable").write_text("new")
            packaging.publish([(new, old)], stage)
            self.assertEqual((old / "executable").read_text(), "new")
            self.assertEqual((stage / "previous-0/executable").read_text(), "old")

    def test_failed_second_artifact_restores_both_previous_artifacts(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            stage = root / "stage"
            stage.mkdir()
            app = root / "app"
            dmg = root / "app.dmg"
            new = stage / "new"
            app.write_text("old app")
            dmg.write_text("old dmg")
            new.write_text("new app")
            with self.assertRaises(OSError):
                packaging.publish([(new, app), (stage / "missing", dmg)], stage)
            self.assertEqual(app.read_text(), "old app")
            self.assertEqual(dmg.read_text(), "old dmg")

    def check_library(self, reference, minimum="14.0"):
        with tempfile.TemporaryDirectory() as directory:
            app = Path(directory)
            executable = app / "Contents/MacOS/teams"
            executable.parent.mkdir(parents=True)
            executable.touch()
            frameworks = app / "Contents/Frameworks"
            frameworks.mkdir()
            (frameworks / "local.dylib").touch()

            def output(command, **kwargs):
                if command[0] == "xcrun":
                    return f"    minos {minimum}\n"
                return f"{command[-1]}:\n\t{reference} (compatibility version 1.0.0, current version 1.0.0)\n"

            with patch.object(libraries.subprocess, "run"), patch.object(libraries.subprocess, "check_output", side_effect=output):
                libraries.verify(app, "x86_64", "14.0")

    def test_rejects_homebrew_library_references(self):
        with self.assertRaisesRegex(RuntimeError, "still depends on"):
            self.check_library("/usr/local/opt/example/lib/example.dylib")

    def test_rejects_library_paths_escaping_bundle(self):
        with self.assertRaisesRegex(RuntimeError, "still depends on"):
            self.check_library("@loader_path/../../../outside.dylib")

    def test_accepts_bundled_and_system_dependencies(self):
        self.check_library("@loader_path/../Frameworks/local.dylib")
        self.check_library("/usr/lib/libSystem.B.dylib")

    def test_rejects_newer_macos_requirement(self):
        with self.assertRaisesRegex(RuntimeError, "requires macOS 15.0"):
            self.check_library("/usr/lib/libSystem.B.dylib", minimum="15.0")


if __name__ == "__main__":
    unittest.main()
