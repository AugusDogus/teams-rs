import importlib.util
from pathlib import Path
import struct
import tempfile
import unittest
from unittest.mock import patch
from xml.etree import ElementTree

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("packaging", ROOT / "scripts/bundle-windows.py")
packaging = importlib.util.module_from_spec(spec)
spec.loader.exec_module(packaging)


class WindowsPackaging(unittest.TestCase):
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
            root = Path(temp)
            runtime = root / "bin"
            runtime.mkdir()
            app = root / "teams-rune.exe"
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
                    return str(root / "lib/libstdc++.a")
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
            icon = (stage / "teams.ico").read_bytes()
            self.assertEqual(struct.unpack_from("<HHH", icon), (0, 1, 6))
            for i in range(6):
                length, start = struct.unpack_from("<II", icon, 6 + 16 * i + 8)
                self.assertEqual(icon[start:start + 4], b"\x89PNG")
                self.assertLessEqual(start + length, len(icon))
            manifest = ElementTree.parse(stage / "teams.manifest")
            self.assertEqual(manifest.find(".//{*}requestedExecutionLevel").get("level"), "asInvoker")
            self.assertEqual(manifest.find(".//{*}dpiAwareness").text, "PerMonitorV2")
