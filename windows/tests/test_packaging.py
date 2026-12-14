import hashlib
import importlib.util
import json
from pathlib import Path
import struct
import tempfile
import unittest
from unittest.mock import patch
from xml.etree import ElementTree
import zipfile

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("packaging", ROOT / "scripts/bundle-windows.py")
packaging = importlib.util.module_from_spec(spec)
spec.loader.exec_module(packaging)


class WindowsPackaging(unittest.TestCase):
    def test_prepare_uses_the_shell_bundled_with_git(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp).resolve() / "Git for Windows"
            git = root / "cmd/git.exe"
            git.parent.mkdir(parents=True)
            git.touch()
            shell = root / "bin/bash.exe"
            with patch.object(packaging.shutil, "which", return_value=str(git)):
                with self.assertRaisesRegex(RuntimeError, "Git Bash"):
                    packaging.git_bash()
                shell.parent.mkdir()
                shell.touch()
                self.assertEqual(packaging.git_bash(), shell)

    def test_only_a_full_release_gets_the_portable_update_receipt(self):
        with tempfile.TemporaryDirectory() as temp:
            directory = Path(temp)
            exe = directory / "teams.exe"
            dll = directory / "WebView2Loader.dll"
            exe.write_bytes(b"app")
            dll.write_bytes(b"runtime")
            archive = directory / "portable.zip"
            receipt = "Teams/teams-beta.json"
            packaging.write_package(archive, [exe, dll], updates=False)
            with zipfile.ZipFile(archive) as package:
                self.assertNotIn(receipt, package.namelist())
            packaging.write_package(archive, [exe, dll], updates=True)
            with zipfile.ZipFile(archive) as package:
                self.assertEqual(set(package.namelist()), {receipt, "Teams/teams.exe", "Teams/WebView2Loader.dll", "Teams/LICENSE"})
                expected = {
                    name.removeprefix("Teams/"): hashlib.sha256(package.read(name)).hexdigest()
                    for name in package.namelist() if name != receipt
                }
                self.assertEqual(json.loads(package.read(receipt)), expected)

    def test_package_requires_x64_gui_binary(self):
        with tempfile.TemporaryDirectory() as temp:
            exe = Path(temp) / "app.exe"
            pe = bytearray(512)
            pe[:2] = b"MZ"
            struct.pack_into("<I", pe, 60, 128)
            pe[128:134] = b"PE\0\0\x64\x86"
            struct.pack_into("<H", pe, 152, 0x20B)
            struct.pack_into("<H", pe, 220, 2)
            exe.write_bytes(pe)
            packaging.verify_pe(exe, gui=True)
            for position, bad in [(132, 0x4c), (220, 3)]:
                changed = pe.copy()
                changed[position] = bad
                exe.write_bytes(changed)
                with self.assertRaises(ValueError):
                    packaging.verify_pe(exe, gui=True)

    def test_mingw_follows_transitive_runtime_imports_and_rejects_missing_dlls(self):
        with tempfile.TemporaryDirectory() as temp:
            # Windows may shorten TEMP to an 8.3 path. Match the resolved
            # compiler directory that mingw_runtime uses for its DLLs.
            root = Path(temp).resolve()
            archive = root / "lib/libstdc++.a"
            archive.parent.mkdir()
            archive.touch()
            runtime = root / "bin"
            runtime.mkdir()
            app = root / "teams.exe"
            cpp = runtime / "libstdc++-6.dll"
            threads = runtime / "libwinpthread-1.dll"
            cpp.touch()
            imports = {
                app: "DLL Name: USER32.dll\nDLL Name: libstdc++-6.dll",
                cpp: "DLL Name: libwinpthread-1.dll",
                threads: "DLL Name: KERNEL32.dll",
            }

            def compiler(command, **kwargs):
                if command[0].endswith("-gcc"):
                    return str(archive)
                return imports[command[-1]]

            with patch.object(packaging.subprocess, "check_output", side_effect=compiler):
                with self.assertRaisesRegex(RuntimeError, "libwinpthread"):
                    packaging.mingw_runtime(app)
                threads.touch()
                self.assertEqual(packaging.mingw_runtime(app), [cpp, threads])

    def test_icon_and_manifest_have_native_sizes_and_no_elevation(self):
        with tempfile.TemporaryDirectory() as temp, patch.object(packaging.subprocess, "run"):
            stage = Path(temp)
            packaging.resources(stage, packaging.MSVC, "0.1.0")
            resource = (stage / "teams.rc").read_text(encoding="ascii")
            self.assertIn('VALUE "ProductName", "Teams"', resource)
            self.assertIn('VALUE "OriginalFilename", "teams.exe"', resource)
            icon = (stage / "teams.ico").read_bytes()
            self.assertEqual(struct.unpack_from("<HHH", icon), (0, 1, 6))
            for i in range(6):
                length, start = struct.unpack_from("<II", icon, 6 + 16 * i + 8)
                self.assertEqual(icon[start:start + 4], b"\x89PNG")
                self.assertLessEqual(start + length, len(icon))
            manifest = ElementTree.parse(stage / "teams.manifest")
            self.assertEqual(manifest.find(".//{*}requestedExecutionLevel").get("level"), "asInvoker")
            self.assertEqual(manifest.find(".//{*}dpiAwareness").text, "PerMonitorV2")
