import argparse
import base64
import hashlib
import importlib.util
import io
import json
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import unittest
from unittest.mock import patch
import zipfile

from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))
import beta

VERSION = tomllib.loads((ROOT / "ui-rune/Cargo.toml").read_text())["package"]["version"]
spec = importlib.util.spec_from_file_location("prerelease", ROOT / "scripts/package-prerelease.py")
release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release)


def unpack(path):
    data = subprocess.check_output(["zstd", "-dq", "--memory=8MB", "-c", path])
    return tarfile.open(fileobj=io.BytesIO(data))


class Prerelease(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = root = Path(tmp.name)
        self.args = args = argparse.Namespace(
            key=root / "sign.pem", sequence=7, output=root / "out",
            linux=root / "release", appimage=root / "teams.AppImage", windows=root / "app.zip",
            arm=root / "arm64/app.dmg", intel=root / "x86_64/app.dmg",
        )
        key = Ed25519PrivateKey.generate()
        args.key.write_bytes(key.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8,
                                               serialization.NoEncryption()))
        args.key.chmod(0o600)
        self.pub = key.public_key()
        self.enterContext(patch.object(release, "PUBLIC_KEY", root / "beta.pub"))
        release.PUBLIC_KEY.write_bytes(self.pub.public_bytes_raw())
        args.linux.mkdir()
        args.appimage.write_bytes(b"\x7fELF\x02\x01\x01\x00AI\x02" + bytes(5) + b"\x03\x00\x3e\x00")
        for file in ["teams", "libwebgpu_dawn.so", "unrelated.so"]:
            (args.linux / file).write_bytes(b"linux")
        for dmg in [args.arm, args.intel]:
            contents = dmg.parent / "Teams.app/Contents"
            (contents / "MacOS").mkdir(parents=True)
            (contents / "Resources").mkdir()
            binary = contents / "MacOS/teams"
            binary.write_bytes(b"macOS")
            binary.chmod(0o755)
            (contents / "MacOS/link").symlink_to(binary.name)
            build = dict(architecture=dmg.parent.name, profile="release", version=VERSION)
            (contents / "Resources/build.json").write_text(json.dumps(build))
            dmg.write_bytes(b"dmg")
        with zipfile.ZipFile(args.windows, "w") as archive:
            files = {"teams.exe": b"binary", "dxil.dll": b"dll", "LICENSE": b"license"}
            for name, data in files.items():
                archive.writestr("Teams/" + name, data)
            receipt = {name: hashlib.sha256(data).hexdigest() for name, data in files.items()}
            archive.writestr("Teams/teams-beta.json", json.dumps(receipt))

    def test_notes_match_only_the_packaged_version(self):
        with patch.object(release, "ROOT", self.root):
            notes = self.root / "ui-rune/release-notes.json"
            notes.parent.mkdir()
            notes.write_text(json.dumps({"1.2.3": ["One", "Two"]}))
            self.assertEqual(release.release_notes("1.2.3"), "One\nTwo")
            self.assertEqual(release.release_notes("1.2.4"), "")
            for invalid in [["a\nb"], ["a" * 161], ["a"] * 7, "not a list"]:
                notes.write_text(json.dumps({"1.2.3": invalid}))
                with self.assertRaises(ValueError):
                    release.release_notes("1.2.3")

    def test_layout_and_signatures(self):
        self.enterContext(patch.object(release, "release_notes", return_value="Choose a speed.\nSee photos sooner."))
        release.package(self.args)
        out = self.args.output
        manifest = json.loads((out / "beta.json").read_bytes())
        self.assertEqual((manifest["schema"], manifest["sequence"], manifest["release"]["version"]), (1, 7, VERSION))
        self.assertEqual(manifest["release"]["notes"], "Choose a speed.\nSee photos sooner.")
        targets = manifest["release"]["targets"]
        self.assertEqual(len(targets), 9)
        files = {}
        for name, entry in targets.items():
            url = entry["url"]
            self.assertTrue(url.startswith(f"https://github.com/AugusDogus/teams-rs/releases/download/v{VERSION}/"))
            path = files[name] = out / url.rsplit("/", 1)[1]
            size = path.stat().st_size
            digest = hashlib.sha256(path.read_bytes()).hexdigest()
            self.assertEqual((size, digest), (entry["size"], entry["sha256"]))
            message = f"rune-update-v1\0target\0teams-rune\0desktop\0beta\0{7}\0{VERSION}\0{name}\0{size}\0sha256:{digest}\0".encode()
            signature = base64.b64decode(entry["signature"], validate=True)
            self.pub.verify(signature, message)
            with self.assertRaises(InvalidSignature):
                self.pub.verify(signature, message.replace(b"beta", b"stable"))

        image = files["linux-x64-appimage"]
        self.assertEqual(image.name, "teams.AppImage")
        self.assertEqual(image.read_bytes(), self.args.appimage.read_bytes())
        self.assertEqual(image.stat().st_mode & 0o777, 0o755)
        with unpack(files["linux-x64-zst"]) as linux:
            self.assertEqual(set(linux.getnames()), {"bin", "bin/teams", "bin/libwebgpu_dawn.so", "LICENSE"})
            self.assertEqual(linux.getmember("bin/teams").mode, 0o755)
        with unpack(out / f"Teams-{VERSION}-linux-x64.tar.zst") as linux:
            self.assertEqual(linux.extractfile("teams/bin/teams").read(), b"linux")
            receipt = json.load(linux.extractfile("teams/install.json"))
            self.assertEqual(receipt, dict(schema=1, channel="beta", installed_at=0, xdg_registered=False))
        with unpack(files["windows-x64-zst"]) as windows, zipfile.ZipFile(self.args.windows) as archive:
            for name in archive.namelist():
                self.assertEqual(windows.extractfile(name).read(), archive.read(name))
        for key in ["macos-arm64-zst", "macos-x64-zst"]:
            with unpack(files[key]) as mac:
                self.assertEqual(mac.getmember("Teams.app/Contents/MacOS/teams").mode, 0o755)
                self.assertEqual(mac.getmember("Teams.app/Contents/MacOS/link").linkname, "teams")
        sums = (out / "SHA256SUMS").read_bytes()
        subprocess.run(["sha256sum", "--quiet", "-c", "SHA256SUMS"], cwd=out, check=True)
        self.assertEqual(len(sums.splitlines()), 10)
        self.args.output = self.root / "repeat"
        release.package(self.args)
        self.assertEqual((self.args.output / "SHA256SUMS").read_bytes(), sums)

    def test_wrong_appimage_type_or_architecture_rejected(self):
        header = self.args.appimage.read_bytes()
        for data in [b"not an ELF", header.replace(b"AI\x02", b"AI\x01"), header[:-2] + b"\xb7\x00"]:
            self.args.appimage.write_bytes(data)
            with self.assertRaisesRegex(ValueError, "AppImage"):
                release.package(self.args)
            self.assertFalse(self.args.output.exists())

    def test_verify_rejects_wrong_sequence_modified_assets_and_invalid_signatures(self):
        self.enterContext(patch.object(beta, "PUBLIC_KEY", release.PUBLIC_KEY))
        release.package(self.args)
        out = self.args.output
        self.assertEqual(len(beta.verify(out, VERSION, 7)), 11)
        with self.assertRaisesRegex(ValueError, "sequence"):
            beta.verify(out, VERSION, 8)
        with (out / "teams.AppImage").open("ab") as file:
            file.write(b"modified")
        with self.assertRaisesRegex(ValueError, "checksum"):
            beta.verify(out, VERSION, 7)
        (out / "teams.AppImage").write_bytes(self.args.appimage.read_bytes())
        release.PUBLIC_KEY.write_bytes(Ed25519PrivateKey.generate().public_key().public_bytes_raw())
        with self.assertRaises(InvalidSignature):
            beta.verify(out, VERSION, 7)

    def test_wrong_signer_rejected(self):
        release.PUBLIC_KEY.write_bytes(bytes(32))
        with self.assertRaisesRegex(ValueError, "key"):
            release.package(self.args)
        self.assertFalse(self.args.output.exists())

    def test_key_in_app_package_rejected(self):
        destination = self.args.arm.parent / "Teams.app/sign.pem"
        self.args.key = self.args.key.rename(destination)
        with self.assertRaisesRegex(ValueError, "signing inputs"):
            release.package(self.args)
        self.assertFalse(self.args.output.exists())

    def test_bundle_symlink_must_stay_in_app(self):
        (self.args.arm.parent / "Teams.app/link").symlink_to("../app.dmg")
        with self.assertRaisesRegex(ValueError, "Unsafe bundle symlink"):
            release.package(self.args)
        self.assertFalse(self.args.output.exists())

    def test_wrong_macos_slice_rejected(self):
        self.args.arm = self.args.intel
        with self.assertRaisesRegex(ValueError, "arm64"):
            release.package(self.args)
        self.assertFalse(self.args.output.exists())

    def test_unlisted_windows_dll_rejected(self):
        with zipfile.ZipFile(self.args.windows, "a") as archive:
            archive.writestr("Teams/unexpected.dll", b"extra")
        with self.assertRaisesRegex(ValueError, "receipt"):
            release.package(self.args)
        self.assertFalse(self.args.output.exists())

    def test_nightly_channel_uses_nightly_manifest_receipt_and_signature_domain(self):
        self.enterContext(patch.object(beta, "PUBLIC_KEY", release.PUBLIC_KEY))
        self.args.channel = "nightly"
        release.package(self.args)
        out = self.args.output
        self.assertTrue((out / "nightly.json").is_file())
        self.assertFalse((out / "beta.json").exists())
        manifest = json.loads((out / "nightly.json").read_bytes())
        self.assertEqual(manifest["channel"], "nightly")
        self.assertEqual(len(beta.verify(out, VERSION, 7, channel="nightly")), 11)
        with self.assertRaises(FileNotFoundError):
            beta.verify(out, VERSION, 7, channel="beta")
        with self.assertRaises(InvalidSignature):
            beta.verify_target(out / "teams.AppImage", manifest["release"]["targets"]["linux-x64-appimage"],
                               VERSION, 7, "linux-x64-appimage", channel="beta")
        with unpack(out / f"Teams-{VERSION}-linux-x64.tar.zst") as linux:
            receipt = json.load(linux.extractfile("teams/install.json"))
            self.assertEqual(receipt["channel"], "nightly")
