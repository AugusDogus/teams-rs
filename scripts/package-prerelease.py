#!/usr/bin/env python3
"""Package signed Rune beta updates and GitHub downloads from verified release builds."""

import argparse
import base64
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import tarfile
import tempfile
import tomllib
import zipfile

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.hazmat.primitives.serialization import load_pem_private_key

ROOT = Path(__file__).resolve().parents[1]
PUBLIC_KEY = ROOT / "ui-rune/src/updates/beta.pub"
RELEASES = "https://github.com/AugusDogus/teams-rs/releases/download"


def sha256(path: Path) -> str:
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def signing_key(path: Path) -> Ed25519PrivateKey:
    if path.stat().st_mode & 0o077:
        raise ValueError("The signing key must be private to its owner (chmod 600)")
    key = load_pem_private_key(path.read_bytes(), password=None)
    if not isinstance(key, Ed25519PrivateKey) or key.public_key().public_bytes_raw() != PUBLIC_KEY.read_bytes():
        raise ValueError("The signing key does not match the app's beta public key")
    return key


def archive(root: Path, output: Path, *, include_root: bool = True) -> None:
    """Rune accepts relative symlinks on macOS, no hardlinks and at most an 8 MiB window."""
    def normalize(entry: tarfile.TarInfo) -> tarfile.TarInfo:
        if entry.issym():
            link = root.parent / entry.name
            if Path(entry.linkname).is_absolute() or not link.resolve(strict=True).is_relative_to(root.resolve()):
                raise ValueError(f"Unsafe bundle symlink {entry.name}")
        elif not entry.isfile() and not entry.isdir():
            raise ValueError(f"Unsupported archive entry {entry.name}")
        entry.uid = entry.gid = entry.mtime = 0
        entry.uname = entry.gname = ""
        entry.mode = 0o755 if entry.isdir() or entry.mode & 0o111 else 0o644
        return entry

    command = ["zstd", "-q", "-19", "-T0", "--zstd=wlog=23", "-c"]
    with output.open("xb") as dest, subprocess.Popen(command, stdin=subprocess.PIPE, stdout=dest) as zstd:
        with zstd.stdin, tarfile.open(fileobj=zstd.stdin, mode="w|", format=tarfile.GNU_FORMAT) as tar:
            for path in [root] if include_root else sorted(root.iterdir()):
                tar.add(path, arcname=path.name, filter=normalize)
        if zstd.wait():
            raise RuntimeError(f"zstd failed for {output.name}")


def windows_bundle(source: Path, scratch: Path) -> Path:
    root = scratch / "Teams"
    with zipfile.ZipFile(source) as package:
        names = package.namelist()
        if len(set(name.lower() for name in names)) != len(names) or not all(
            re.fullmatch(r"Teams/(teams\.exe|LICENSE|teams-beta\.json|[\w+.\-]+\.dll)", name)
            for name in names
        ):
            raise ValueError("Unexpected or duplicate path in Windows ZIP")
        package.extractall(scratch)
    receipt = root / "teams-beta.json"
    inventory = {path.name: sha256(path) for path in root.iterdir() if path != receipt}
    if not {"teams.exe", "LICENSE"} <= inventory.keys() or json.loads(receipt.read_bytes()) != inventory:
        raise ValueError("Windows ZIP contents do not match the beta receipt")
    return root


def assets(args, version: str, scratch: Path, out: Path, *, channel: str = "beta") -> dict[str, Path]:
    prefix = f"Teams-{version}"
    paths = {}
    # The CI-tested AppImage is both the installer and the intact update.
    # Check the ELF class, byte order, Type 2 marker and e_machine without
    # executing a downloaded binary on the signing machine.
    image = out / "teams.AppImage"
    shutil.copyfile(args.appimage, image)
    with image.open("rb") as source:
        header = source.read(20)
    if header[:6] != b"\x7fELF\x02\x01" or header[8:11] != b"AI\x02" or header[18:20] != b"\x3e\x00":
        raise ValueError("Expected a Linux x64 Type 2 AppImage")
    image.chmod(0o755)
    paths["linux-x64-appimage"] = image

    linux = scratch / "teams"
    (linux / "bin").mkdir(parents=True)
    for name in ["teams", "libwebgpu_dawn.so"]:
        shutil.copyfile(args.linux / name, linux / "bin" / name)
    (linux / "bin/teams").chmod(0o755)
    shutil.copyfile(ROOT / "LICENSE", linux / "LICENSE")
    # Rune extracts directly into the new install root and carries the existing receipt forward.
    paths["linux-x64-zst"] = out / f"{prefix}-linux-x64-update.tar.zst"
    archive(linux, paths["linux-x64-zst"], include_root=False)
    # Both Production and Nightly share the beta Linux install family so
    # Rune's receipt check and --version probe allow in-place channel switches.
    receipt = dict(schema=1, channel="beta", installed_at=0, xdg_registered=False)
    (linux / "install.json").write_text(json.dumps(receipt) + "\n")
    paths["linux-x64-tar"] = out / f"{prefix}-linux-x64.tar.zst"
    archive(linux, paths["linux-x64-tar"])

    for dmg, arch, target in [(args.arm, "arm64", "macos-arm64"), (args.intel, "x86_64", "macos-x64")]:
        app = dmg.parent / "Teams.app"
        if app.is_symlink() or out.resolve().is_relative_to(app.resolve()) or args.key.resolve().is_relative_to(app.resolve()):
            raise ValueError(f"Use a real app bundle separate from signing inputs and output: {app}")
        build = json.loads((app / "Contents/Resources/build.json").read_bytes())
        if (build["architecture"], build["profile"], build["version"]) != (arch, "release", version):
            raise ValueError(f"Expected a {version} {arch} release bundle beside {dmg}")
        paths[target + "-dmg"] = shutil.copyfile(dmg, out / f"{prefix}-{target}.dmg")
        paths[target + "-zst"] = out / f"{prefix}-{target}.tar.zst"
        archive(app, paths[target + "-zst"])

    paths["windows-x64-zip"] = shutil.copyfile(args.windows, out / f"{prefix}-windows-x64.zip")
    paths["windows-x64-zst"] = out / f"{prefix}-windows-x64.tar.zst"
    archive(windows_bundle(paths["windows-x64-zip"], scratch), paths["windows-x64-zst"])
    return paths


def release_notes(version: str) -> str:
    entries = json.loads((ROOT / "ui-rune/release-notes.json").read_text())
    lines = entries.get(version, [])
    if not isinstance(lines, list) or len(lines) > 6 or not all(
        isinstance(line, str) and line.strip() and line.isprintable() and len(line) <= 160 for line in lines
    ):
        raise ValueError(f"Expected up to six short, plain text release notes for {version}")
    return "\n".join(lines)


def package(args) -> None:
    version = tomllib.loads((ROOT / "ui-rune/Cargo.toml").read_text())["package"]["version"]
    channel = getattr(args, "channel", "beta")
    if channel not in ("beta", "nightly"):
        raise ValueError(f"Unsupported update channel {channel!r}")
    if not 0 < args.sequence < 2**64:
        raise ValueError("Use an increasing positive 64-bit sequence number")
    if args.output.exists() and any(args.output.iterdir()):
        raise ValueError("Use a new or empty output directory")
    key = signing_key(args.key)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=args.output.parent) as temp:
        out = Path(temp) / "release"
        out.mkdir()
        paths = assets(args, version, Path(temp), out, channel=channel)
        targets, sums = {}, {}
        for target, path in sorted(paths.items()):
            size = path.stat().st_size
            if not size:
                raise ValueError(f"Empty release artifact {path.name}")
            digest = sums[path.name] = sha256(path)
            # rune_update::trust::target_signing_message, including the final NUL.
            fields = ["rune-update-v1", "target", "teams-rune", "desktop", channel,
                      str(args.sequence), version, target, str(size), "sha256:" + digest, ""]
            signature = key.sign("\0".join(fields).encode())
            targets[target] = dict(url=f"{RELEASES}/v{version}/{path.name}", size=size, sha256=digest,
                                   signature=base64.b64encode(signature).decode("ascii"))
        feed = dict(schema=1, app="teams-rune", artifact="desktop", channel=channel, sequence=args.sequence,
                    release=dict(version=version, rollout_percent=100, targets=targets))
        if notes := release_notes(version):
            feed["release"]["notes"] = notes
        manifest_name = f"{channel}.json"
        (out / manifest_name).write_text(json.dumps(feed, indent=2) + "\n")
        sums[manifest_name] = sha256(out / manifest_name)
        (out / "SHA256SUMS").write_text("".join(f"{sums[name]}  {name}\n" for name in sorted(sums)))
        out.replace(args.output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--linux", required=True, type=Path, help="release directory with teams and libwebgpu_dawn.so")
    parser.add_argument("--appimage", required=True, type=Path, help="tested Linux x64 AppImage from the same build")
    parser.add_argument("--arm", required=True, type=Path, help="Apple silicon DMG beside its signed Teams.app")
    parser.add_argument("--intel", required=True, type=Path, help="Intel DMG beside its signed Teams.app")
    parser.add_argument("--windows", required=True, type=Path, help="x64 release ZIP")
    parser.add_argument("--key", required=True, type=Path, help="path to the private Ed25519 PEM outside the repository")
    parser.add_argument("--sequence", required=True, type=int)
    parser.add_argument("--channel", choices=("beta", "nightly"), default="beta")
    parser.add_argument("--output", required=True, type=Path)
    try:
        package(parser.parse_args())
    except (OSError, ValueError, RuntimeError, zipfile.BadZipFile) as error:
        parser.error(str(error))
