"""Packaging failures must preserve installed artifacts and reject host dependencies."""

import importlib.util
import io
import json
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
    def test_build_takes_helper_from_core_and_executable_from_app(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            executable = root / "teams-client"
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
            with patch.object(packaging.subprocess, "Popen", return_value=process):
                self.assertEqual(packaging.build("release", "app", "core"), (executable, helper))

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
            executable = app / "Contents/MacOS/teams-client"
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

    def homebrew(self, root, *missing):
        prefix = root / "homebrew"
        for path in ("lib/libMoltenVK.dylib", "include/vulkan/vulkan.h", "bin/glslc"):
            if path not in missing:
                (prefix / path).parent.mkdir(parents=True, exist_ok=True)
                (prefix / path).touch()
        return prefix

    def test_intel_vulkan_sdk_links_moltenvk_as_libvulkan(self):
        # whisper.cpp links -lvulkan from $VULKAN_SDK/lib; MoltenVK there
        # needs neither Homebrew's loader (macOS 15 and up) nor a manifest.
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            prefix = self.homebrew(root)
            sdk = packaging.moltenvk_sdk(root / "target", prefix)
            self.assertEqual((sdk / "lib/libvulkan.dylib").resolve(), (prefix / "lib/libMoltenVK.dylib").resolve())
            self.assertTrue((sdk / "include/vulkan/vulkan.h").is_file())
            self.assertTrue((sdk / "bin/glslc").is_file())
            # A second build reuses the layout.
            self.assertEqual(packaging.moltenvk_sdk(root / "target", prefix), sdk)

    def test_intel_vulkan_sdk_names_the_missing_formula(self):
        for missing, formula in (("lib/libMoltenVK.dylib", "molten-vk"), ("include/vulkan/vulkan.h", "vulkan-headers"), ("bin/glslc", "shaderc")):
            with self.subTest(missing=missing), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                with self.assertRaisesRegex(RuntimeError, f"brew install {formula}"):
                    packaging.moltenvk_sdk(root / "target", self.homebrew(root, missing))


if __name__ == "__main__":
    unittest.main()
