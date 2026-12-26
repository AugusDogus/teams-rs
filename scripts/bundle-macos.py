#!/usr/bin/env python3
"""Build and verify a native macOS app and optional DMG without Apple credentials."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import sys
import tempfile
import time


APP_NAME = "Teams"
MINIMUM_OS = "14.0"
ROOT = Path(__file__).resolve().parents[1]
SCRIPTS = Path(__file__).resolve().parent
if str(SCRIPTS) not in sys.path:
    sys.path.insert(0, str(SCRIPTS))
import rune_patches


def run(*args, **kwargs):
    return subprocess.run(args, check=True, **kwargs)


def build_image(contents: Path, image: Path) -> None:
    # Hosted Macs can report contention during creation or for several
    # seconds after it returns. Retry each operation independently.
    create = ("create", "-volname", APP_NAME, "-srcfolder", str(contents), "-format", "UDZO")
    for command in (create, ("verify",)):
        for delay in (1, 2, 4, 8, 15, 30, 0):
            try:
                run("hdiutil", *command, str(image), stderr=subprocess.PIPE, text=True)
                break
            except subprocess.CalledProcessError as error:
                print(error.stderr, file=sys.stderr, end="")
                busy = ("Resource busy", "Resource temporarily unavailable")
                if not delay or not error.stderr.rstrip().endswith(busy):
                    raise
                print(f"Retrying hdiutil {command[0]} in {delay}s", file=sys.stderr)
                time.sleep(delay)
                if command == create:
                    # Only the private staging path can contain a partial DMG.
                    image.unlink(missing_ok=True)


def source_revision() -> str:
    """Source archives may lack Git metadata; provenance is optional."""
    try:
        return run("git", "describe", "--always", "--dirty", cwd=ROOT, capture_output=True, text=True).stdout.strip()
    except (OSError, subprocess.CalledProcessError):
        return "unknown"


def binary_architecture(binary: Path) -> str:
    """CARGO_BUILD_TARGET can select a different architecture from the build host."""
    arch = run("lipo", "-archs", str(binary), capture_output=True, text=True).stdout.strip()
    if arch not in ("arm64", "x86_64"):
        raise RuntimeError(f"Expected one arm64 or x86_64 slice in {binary}, got {arch!r}")
    return arch


def build(profile: str, package_id: str, core_package_id: str, config: Path | None = None) -> tuple[Path, Path]:
    """Read actual artifact paths, including cached build-script output."""
    binary = helper = dawn = None
    command = [
        "cargo", "build", "--locked", "--message-format=json-render-diagnostics",
        "--manifest-path", "ui-rune/Cargo.toml", "--bin", "teams", "--features", "desktop-launch",
    ]
    if config is not None:
        command.extend(["--config", str(config)])
    if profile == "release":
        command.append("--release")
    with subprocess.Popen(command, stdout=subprocess.PIPE, text=True) as process:
        if process.stdout is None:
            raise RuntimeError("Cargo did not provide its build output stream")
        for line in process.stdout:
            message = json.loads(line)
            if message["reason"] == "build-script-executed" and "#ort-sys@" in message["package_id"]:
                # Cargo may run our build script before ort-sys on a clean build.
                # Use the exact bundle that supplied the linked static library.
                for path in message["linked_paths"]:
                    candidate = Path(path.removeprefix("native=")) / "libwebgpu_dawn.dylib"
                    if candidate.is_file():
                        dawn = candidate
            if message.get("package_id") == package_id and message["reason"] == "compiler-artifact" and message.get("executable"):
                binary = Path(message["executable"])
            elif message.get("package_id") == core_package_id and message["reason"] == "build-script-executed":
                helper = Path(message["out_dir"]) / "teams-macos"
        if process.wait() != 0:
            raise RuntimeError("Cargo build failed; the previous app bundle is preserved")
    if binary is None or helper is None or not binary.is_file() or not helper.is_file():
        raise RuntimeError("Cargo did not report the app and Swift helper artifacts; rebuild the macOS target")
    if dawn is not None:
        shutil.copy2(dawn, binary.parent / dawn.name)
    return binary, helper


def complete_plist(app: Path) -> None:
    path = app / "Contents/Info.plist"
    with path.open("rb") as source:
        info = plistlib.load(source)
    with (ROOT / "macos/PrivacyInfo.plist").open("rb") as source:
        info.update(plistlib.load(source))
    with path.open("wb") as output:
        plistlib.dump(info, output)


def publish(artifacts: list[tuple[Path, Path]], stage: Path) -> None:
    """Rename completed artifacts into place, restoring previous ones on failure."""
    backups = []
    installed = []
    try:
        for index, (source, destination) in enumerate(artifacts):
            if destination.exists():
                backup = stage / f"previous-{index}"
                destination.rename(backup)
                backups.append((backup, destination))
            source.rename(destination)
            installed.append(destination)
    except OSError:
        for destination in reversed(installed):
            if destination.is_dir():
                shutil.rmtree(destination)
            else:
                destination.unlink()
        for backup, destination in reversed(backups):
            backup.rename(destination)
        raise


def rune_bundle(app: Path, binary: Path, version: str) -> None:
    contents = app / "Contents"
    resources = contents / "Resources"
    resources.mkdir(parents=True)
    (contents / "MacOS").mkdir()
    shutil.copy2(binary, contents / "MacOS/teams")
    shutil.copy2(ROOT / "assets/branding/teams-macos.icns", resources / "Teams.icns")
    shutil.copy2(ROOT / "LICENSE", resources)
    info = {
        "CFBundleIdentifier": "gg.augie.teams-rune",
        "CFBundleName": APP_NAME,
        "CFBundleExecutable": "teams",
        "CFBundleIconFile": "Teams.icns",
        "CFBundlePackageType": "APPL",
        "CFBundleVersion": version,
        "CFBundleShortVersionString": version,
        "LSMinimumSystemVersion": MINIMUM_OS,
        "LSApplicationCategoryType": "public.app-category.business",
        "NSHighResolutionCapable": True,
        "CFBundleURLTypes": [{"CFBundleURLName": "Teams links", "CFBundleURLSchemes": ["msteams"]}],
    }
    (contents / "Info.plist").write_bytes(plistlib.dumps(info))


def package(profile: str, dmg: bool) -> None:
    os.environ.setdefault("MACOSX_DEPLOYMENT_TARGET", MINIMUM_OS)

    target = os.environ.get("CARGO_BUILD_TARGET") or run("rustc", "--print", "host-tuple", capture_output=True, text=True).stdout.strip()
    metadata = json.loads(run("cargo", "metadata", "--manifest-path", "ui-rune/Cargo.toml",
                              "--locked", "--format-version", "1", "--filter-platform", target,
                              capture_output=True, text=True).stdout)
    packages = {p["name"]: p for p in metadata["packages"]}
    package = packages["teams-rune"]
    config = rune_patches.paint_fix_config(metadata["packages"])
    binary, helper = build(profile, package["id"], packages["teams-core"]["id"], config=config)
    arch = binary_architecture(binary)
    output = binary.parent
    app_name = APP_NAME + ".app"

    # Publish only after the staged app and optional image have passed verification.
    stage = Path(tempfile.mkdtemp(prefix="teams-bundle-", dir=output))
    try:
        app = stage / app_name
        rune_bundle(app, binary, package["version"])
        shutil.copy2(helper, app / "Contents/MacOS/teams-macos")
        complete_plist(app)
        provenance = {
            "version": package["version"],
            "revision": source_revision(),
            "architecture": arch,
            "profile": profile,
            "frontend": "rune",
        }
        (app / "Contents/Resources/build.json").write_text(json.dumps(provenance, indent=2) + "\n")
        run("python3", "scripts/bundle-macos-libs.py", str(app), arch, MINIMUM_OS, str(output))
        # Sign nested executables first; signing the app seals its main binary.
        run("codesign", "--force", "--sign", "-", str(app / "Contents/MacOS/teams-macos"))
        run("codesign", "--force", "--sign", "-", str(app))
        run("codesign", "--verify", "--deep", "--strict", str(app))

        artifacts = [(app, output / app_name)]
        if dmg:
            suffix = "-debug" if profile == "debug" else ""
            name = f"Teams-{package['version']}-macos-{arch}{suffix}.dmg"
            image = stage / name
            contents = stage / "dmg"
            contents.mkdir()
            # Move within staging; avoid copying a large debug app twice.
            app = app.rename(contents / app_name)
            artifacts[0] = (app, output / app_name)
            (contents / "Applications").symlink_to("/Applications")
            build_image(contents, image)
            checksum = stage / (name + ".sha256")
            digest = hashlib.sha256()
            with image.open("rb") as source:
                for chunk in iter(lambda: source.read(1024 * 1024), b""):
                    digest.update(chunk)
            checksum.write_text(f"{digest.hexdigest()}  {name}\n")
            artifacts.extend([(image, output / name), (checksum, output / checksum.name)])
        publish(artifacts, stage)
        # Backups are no longer needed once every artifact has been installed.
        for backup in stage.glob("previous-*"):
            if backup.is_dir():
                shutil.rmtree(backup)
            else:
                backup.unlink()
        for _, destination in artifacts:
            print(f"Built {destination}")
    finally:
        # If restoring an old artifact itself failed, retain its backup.
        if list(stage.glob("previous-*")):
            print(f"Previous build backups retained at {stage}", file=sys.stderr)
        else:
            shutil.rmtree(stage)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("profile", choices=["debug", "release"], default="debug", nargs="?")
    parser.add_argument("--dmg", action="store_true", help="also create a DMG for a debug build (always enabled for release)")
    parser.add_argument("--rune", action="store_true", help=argparse.SUPPRESS)  # Accepted by older build commands
    args = parser.parse_args()
    if sys.platform != "darwin":
        parser.error("Run this script on macOS")
    os.chdir(ROOT)
    package(args.profile, args.dmg or args.profile == "release")


if __name__ == "__main__":
    try:
        main()
    except (OSError, RuntimeError, subprocess.CalledProcessError) as error:
        sys.exit(f"macOS packaging failed: {error}")
