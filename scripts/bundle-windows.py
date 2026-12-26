#!/usr/bin/env python3
"""Build a portable Teams x64 ZIP. Never install or register it."""

import argparse
import hashlib
import json
import os
import re
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
SCRIPTS = Path(__file__).resolve().parent
if str(SCRIPTS) not in sys.path:
    sys.path.insert(0, str(SCRIPTS))
import rune_patches
MSVC = "x86_64-pc-windows-msvc"
GNU = "x86_64-pc-windows-gnu"
MANIFEST = ["--manifest-path", "ui-rune/Cargo.toml", "--locked"]
DXC = ("dxcompiler.dll", "dxil.dll")


def write_package(archive: Path, files: list[Path], *, updates: bool) -> None:
    """Only a complete release may opt its dedicated folder into whole-folder updates."""
    with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as package:
        inventory = {}
        for file in [*files, ROOT / "LICENSE"]:
            package.write(file, f"Teams/{file.name}")
            if updates:
                with file.open("rb") as source:
                    inventory[file.name] = hashlib.file_digest(source, "sha256").hexdigest()
        if updates:
            package.writestr("Teams/teams-beta.json", json.dumps(inventory, sort_keys=True))


def resources(stage: Path, target: str, version: str) -> Path:
    """Build an ICO from the same PNGs as the Linux launcher."""
    sizes = (16, 32, 48, 64, 128, 256)
    entries = bytearray(struct.pack("<HHH", 0, 1, len(sizes)))
    data = bytearray()
    for size in sizes:
        png = (ROOT / f"assets/branding/icons/{size}.png").read_bytes()
        offset = 6 + len(sizes) * 16 + len(data)
        entries.extend(struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(png), offset))
        data.extend(png)
    (stage / "teams.ico").write_bytes(entries + data)
    shutil.copy2(ROOT / "windows/teams-rune.manifest", stage / "teams.manifest")
    (stage / "teams.rc").write_text(f'''1 ICON "teams.ico"
1 24 "teams.manifest"
1 VERSIONINFO
 FILEVERSION {version.replace(".", ",")},0
 PRODUCTVERSION {version.replace(".", ",")},0
 FILEOS 0x40004
 FILETYPE 1
BEGIN
 BLOCK "StringFileInfo"
 BEGIN
  BLOCK "040904B0"
  BEGIN
   VALUE "FileDescription", "Teams"
   VALUE "FileVersion", "{version}"
   VALUE "ProductName", "Teams"
   VALUE "ProductVersion", "{version}"
   VALUE "OriginalFilename", "teams.exe"
  END
 END
 BLOCK "VarFileInfo"
 BEGIN
  VALUE "Translation", 0x409, 1200
 END
END
''', encoding="ascii")
    if target == MSVC:
        subprocess.run(["rc.exe", "/nologo", "/fo", "teams.res", "teams.rc"], cwd=stage, check=True)
        return stage / "teams.res"
    subprocess.run(["x86_64-w64-mingw32-windres", "teams.rc", "-O", "coff", "-o", "teams.o"], cwd=stage, check=True)
    return stage / "teams.o"


def verify_pe(path: Path, *, gui: bool = False) -> None:
    with path.open("rb") as file:
        if file.read(2) != b"MZ":
            raise ValueError(f"{path} is not a Windows executable")
        file.seek(60)
        offset, = struct.unpack("<I", file.read(4))
        file.seek(offset)
        if file.read(6) != b"PE\0\0\x64\x86":
            raise ValueError(f"{path} is not an x64 PE file")
        file.seek(offset + 24)
        if file.read(2) != b"\x0b\x02":
            raise ValueError(f"{path} has no PE32+ header")
        file.seek(offset + 24 + 68)
        if gui and file.read(2) != b"\x02\x00":
            raise ValueError(f"{path} is not a Windows GUI app")


def mingw_runtime(binary: Path) -> list[Path]:
    """Follow non-system runtime imports into the compiler's own bin directory."""
    gcc = "x86_64-w64-mingw32-gcc"
    archive = Path(subprocess.check_output([gcc, "-print-file-name=libstdc++.a"], text=True).strip())
    directory = archive.resolve().parent.parent / "bin"
    paths = [binary]
    for path in paths:
        output = subprocess.check_output(["x86_64-w64-mingw32-objdump", "-p", path], text=True, errors="replace")
        for name in re.findall(r"DLL Name:\s+(lib[\w+.-]+\.dll)", output, re.IGNORECASE):
            dll = directory / name
            if not archive.is_absolute() or not dll.is_file():
                raise RuntimeError(f"Could not locate {name} in the MinGW runtime at {directory}")
            if dll not in paths:
                paths.append(dll)
    return paths[1:]


def build(args, stage: Path, version: str, packages: dict, config: Path | None = None) -> list[Path]:
    obj = resources(stage, args.target, version)
    command = ["cargo", "rustc", *MANIFEST, "--bin", "teams", "--target", args.target,
               "--features", "desktop-launch", "--message-format=json-render-diagnostics"]
    if config is not None:
        command.extend(["--config", str(config)])
    if args.profile == "release":
        command.append("--release")
    if args.no_calls:
        command.append("--no-default-features")
    command.extend(["--", "-C", f"link-arg={obj}"])
    if args.target == MSVC:
        command.extend(["-C", "link-arg=/MANIFEST:NO"])
    binary = dawn = None
    with subprocess.Popen(command, cwd=ROOT, stdout=subprocess.PIPE, text=True, encoding="utf-8") as process:
        for line in process.stdout:
            message = json.loads(line)
            if message["reason"] == "compiler-artifact" and message["target"]["name"] == "teams" and message["executable"]:
                binary = Path(message["executable"])
            if message["reason"] == "build-script-executed" and "#ort-sys@" in message["package_id"]:
                for path in message["linked_paths"]:
                    directory = Path(path.removeprefix("native="))
                    if (directory / "webgpu_dawn.dll").is_file():
                        dawn = directory
        if process.wait() or binary is None:
            raise RuntimeError("Cargo did not produce teams.exe. The previous ZIP is unchanged.")
    files = [binary]
    if args.target == GNU:
        loader = Path(packages["webview2-com-sys"]["manifest_path"]).parent / "x64/WebView2Loader.dll"
        files.append(loader)
        files.extend(mingw_runtime(binary))
    elif not args.no_calls:
        if dawn is None:
            raise RuntimeError("No WebGPU runtime in the linked ort-sys bundle. Check the pinned ONNX Runtime distribution.")
        files.append(dawn / "webgpu_dawn.dll")
    # Take the pair from a single trusted SDK location or the hash-verified
    # ONNX bundle. Without it Rune uses the system shader compiler.
    compiler = args.dxc_dir or dawn
    if compiler:
        files.extend(compiler / name for name in DXC)
    for file in files:
        verify_pe(file, gui=file == binary)
    return files


def git_bash() -> Path:
    # System32's bash.exe launches WSL even on runners without a distribution.
    git = shutil.which("git")
    if git:
        root = Path(git).resolve().parent.parent
        for shell in (root / "bin/bash.exe", root / "usr/bin/bash.exe"):
            if shell.is_file():
                return shell
    raise RuntimeError("Cannot find Git Bash. Install Git for Windows and put its cmd directory on PATH.")


def package(args):
    shell = git_bash() if os.name == "nt" else "bash"
    subprocess.run([shell, "scripts/prepare-anomaly.sh"], cwd=ROOT, check=True)
    os.environ.setdefault("CMAKE_POLICY_VERSION_MINIMUM", "3.5")
    if args.target == GNU and not args.no_calls:
        fix = (ROOT / "windows/ggml-mingw.cmake").as_posix()
        extra = os.environ.get("TRANSCRIBE_CMAKE_ARGS", "")
        os.environ["TRANSCRIBE_CMAKE_ARGS"] = f'{extra} -DCMAKE_PROJECT_transcribe_INCLUDE="{fix}"'
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", *MANIFEST, "--format-version", "1", "--filter-platform", args.target], cwd=ROOT))
    packages = {p["name"]: p for p in metadata["packages"]}
    config = rune_patches.paint_fix_config(metadata["packages"])
    version = packages["teams-rune"]["version"]
    out = Path(metadata["target_directory"]) / args.target / args.profile
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=out, prefix="package-") as temp:
        stage = Path(temp)
        files = build(args, stage, version, packages, config=config)
        suffix = "-no-calls" if args.no_calls else ""
        archive = stage / f"Teams-{version}-windows-x64-{args.profile}{suffix}.zip"
        write_package(archive, files, updates=args.profile == "release" and not args.no_calls)
        with zipfile.ZipFile(archive) as package:
            bad = package.testzip()
            if bad:
                raise RuntimeError(f"ZIP verification failed for {bad}")
        checksum = stage / (archive.name + ".sha256")
        with archive.open("rb") as source:
            digest = hashlib.file_digest(source, "sha256").hexdigest()
        checksum.write_text(f"{digest}  {archive.name}\n", encoding="ascii")
        for item in [archive, checksum]:
            print("Built", item.replace(out / item.name))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("profile", nargs="?", choices=["debug", "release"], default="release")
    parser.add_argument("--target", choices=[MSVC, GNU], default=MSVC)
    parser.add_argument("--no-calls", action="store_true")
    parser.add_argument("--dxc-dir", type=Path, help="trusted x64 Windows SDK directory containing both DXC DLLs")
    package(parser.parse_args())
