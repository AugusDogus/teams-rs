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


BUNDLER_VERSION = "0.11.0"
ROOT = Path(__file__).resolve().parents[1]


def run(*args, **kwargs):
    return subprocess.run(args, check=True, **kwargs)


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


def build(profile: str, package_id: str, core_package_id: str, env: dict[str, str] | None = None, *, rune: bool = False) -> tuple[Path, Path]:
    """Read actual artifact paths, including cached build-script output."""
    binary = helper = dawn = None
    command = ["cargo", "build", "--locked", "--message-format=json-render-diagnostics"]
    if rune:
        command.extend(["--manifest-path", "ui-rune/Cargo.toml", "--bin", "teams-rune", "--features", "desktop-launch"])
    else:
        command.extend(["--bin", "teams"])
    if profile == "release":
        command.append("--release")
    with subprocess.Popen(command, stdout=subprocess.PIPE, text=True, env=env) as process:
        if process.stdout is None:
            raise RuntimeError("Cargo did not provide its build output stream")
        for line in process.stdout:
            message = json.loads(line)
            if rune and message["reason"] == "build-script-executed" and "#ort-sys@" in message["package_id"]:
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
    shutil.copy2(binary, contents / "MacOS/teams-rune")
    shutil.copy2(ROOT / "assets/branding/teams-macos.icns", resources / "Teams.icns")
    shutil.copy2(ROOT / "LICENSE", resources)
    info = {
        "CFBundleIdentifier": "gg.augie.teams-rune",
        "CFBundleName": "Teams Rune",
        "CFBundleExecutable": "teams-rune",
        "CFBundleIconFile": "Teams.icns",
        "CFBundlePackageType": "APPL",
        "CFBundleVersion": version,
        "CFBundleShortVersionString": version,
        "LSMinimumSystemVersion": "14.0",
        "LSApplicationCategoryType": "public.app-category.business",
        "NSHighResolutionCapable": True,
        "CFBundleURLTypes": [{"CFBundleURLName": "Teams links", "CFBundleURLSchemes": ["msteams"]}],
    }
    (contents / "Info.plist").write_bytes(plistlib.dumps(info))


def package(profile: str, dmg: bool, rune: bool = False) -> None:
    if rune:
        os.environ.setdefault("MACOSX_DEPLOYMENT_TARGET", "14.0")
        metadata = json.loads(run("cargo", "metadata", "--manifest-path", "ui-rune/Cargo.toml",
                                  "--locked", "--format-version", "1", "--no-deps", capture_output=True, text=True).stdout)
        package = next(p for p in metadata["packages"] if p["name"] == "teams-rune")
        settings = {"name": "Teams Rune", "osx_minimum_system_version": "14.0"}
        core_id = run("cargo", "pkgid", "--manifest-path", "ui-rune/Cargo.toml", "--locked",
                      "-p", "teams-core", capture_output=True, text=True).stdout.strip()
    else:
        try:
            version = run("cargo", "bundle", "--version", capture_output=True, text=True).stdout.strip()
        except subprocess.CalledProcessError as error:
            raise RuntimeError(f"Install the bundler first: cargo install cargo-bundle --version {BUNDLER_VERSION} --locked") from error
        if version != f"cargo-bundle v{BUNDLER_VERSION}":
            raise RuntimeError(f"Expected cargo-bundle {BUNDLER_VERSION}, got {version}; run cargo install cargo-bundle --version {BUNDLER_VERSION} --locked")
        metadata = json.loads(run("cargo", "metadata", "--locked", "--no-deps", "--format-version", "1", capture_output=True, text=True).stdout)
        package = next(p for p in metadata["packages"] if Path(p["manifest_path"]) == ROOT / "Cargo.toml")
        settings = package["metadata"]["bundle"]["bin"]["teams"]
        core = next(p for p in metadata["packages"] if Path(p["manifest_path"]) == ROOT / "crates/core/Cargo.toml")
        core_id = core["id"]
    binary, helper = build(profile, package["id"], core_id, rune=rune)
    arch = binary_architecture(binary)
    output = binary.parent
    app_name = settings["name"] + ".app"

    # cargo-bundle replaces its output directory. Give it a private target dir
    # so it never writes into an app that the user may still have running.
    stage = Path(tempfile.mkdtemp(prefix="teams-bundle-", dir=output))
    try:
        if rune:
            app = stage / app_name
            rune_bundle(app, binary, package["version"])
        else:
            staged_target = stage / "target"
            staged_binary = staged_target / profile / "teams"
            staged_binary.parent.mkdir(parents=True)
            shutil.copy2(binary, staged_binary)
            environment = dict(os.environ, CARGO_TARGET_DIR=str(staged_target), CARGO_BUNDLE_SKIP_BUILD="1")
            run("cargo", "bundle", "--bin", "teams", "--format", "osx", "--profile",
                "dev" if profile == "debug" else profile, env=environment)
            app = staged_target / profile / "bundle/osx" / app_name
        shutil.copy2(helper, app / "Contents/MacOS/teams-macos")
        complete_plist(app)
        provenance = {
            "version": package["version"],
            "revision": source_revision(),
            "architecture": arch,
            "profile": profile,
            "frontend": "rune" if rune else "gpui",
            "cargo_bundle": None if rune else BUNDLER_VERSION,
        }
        (app / "Contents/Resources/build.json").write_text(json.dumps(provenance, indent=2) + "\n")
        run("python3", "scripts/bundle-macos-libs.py", str(app), arch, settings["osx_minimum_system_version"], str(output))
        # Sign nested executables first; signing the app seals its main binary.
        run("codesign", "--force", "--sign", "-", str(app / "Contents/MacOS/teams-macos"))
        run("codesign", "--force", "--sign", "-", str(app))
        run("codesign", "--verify", "--deep", "--strict", str(app))

        artifacts = [(app, output / app_name)]
        if dmg:
            suffix = "-debug" if profile == "debug" else ""
            prefix = "Teams-Rune" if rune else "Microsoft-Teams"
            name = f"{prefix}-{package['version']}-macos-{arch}{suffix}.dmg"
            image = stage / name
            contents = stage / "dmg"
            contents.mkdir()
            # Move within staging; avoid copying a large debug app twice.
            app = app.rename(contents / app_name)
            artifacts[0] = (app, output / app_name)
            (contents / "Applications").symlink_to("/Applications")
            run("hdiutil", "create", "-volname", settings["name"], "-srcfolder", str(contents), "-format", "UDZO", str(image))
            run("hdiutil", "verify", str(image))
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
    parser.add_argument("--rune", action="store_true", help="build the Rune app and its Swift helper")
    args = parser.parse_args()
    if sys.platform != "darwin":
        parser.error("Run this script on macOS")
    os.chdir(ROOT)
    package(args.profile, args.dmg or args.profile == "release", args.rune)


if __name__ == "__main__":
    try:
        main()
    except (OSError, RuntimeError, subprocess.CalledProcessError) as error:
        sys.exit(f"macOS packaging failed: {error}")
