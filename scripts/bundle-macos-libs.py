#!/usr/bin/env python3
"""Copy non-system Mach-O dependencies into a local app bundle."""

from pathlib import Path
import re
import shutil
import subprocess
import sys


def dependencies(binary: Path) -> list[Path]:
    output = subprocess.check_output(["otool", "-L", str(binary)], text=True)
    return [Path(line.strip().split(" (compatibility version", 1)[0])
            for line in output.splitlines()[1:]]


def bundle(app: Path, profile: Path) -> None:
    frameworks = app / "Contents/Frameworks"
    frameworks.mkdir(exist_ok=True)
    pending = [(binary, binary) for binary in (app / "Contents/MacOS").iterdir()]
    copied: dict[str, Path] = {}
    while pending:
        original, binary = pending.pop()
        for dependency in dependencies(original):
            reference = str(dependency)
            if reference.startswith(("@rpath/", "@loader_path/")):
                # Homebrew dylibs refer to sibling libraries through @rpath.
                # Resolve against the original library before copying it.
                dependency = original.parent / reference.split("/", 1)[1]
                if reference == "@rpath/libwebgpu_dawn.dylib" and binary.parent == app / "Contents/MacOS":
                    dependency = profile / "libwebgpu_dawn.dylib"
                if not dependency.exists():
                    if reference.startswith("@rpath/libswift"):
                        continue  # Supplied by macOS's Swift runtime.
                    raise RuntimeError(f"Cannot resolve {reference} from {original}")
            source = str(dependency)
            if not dependency.is_absolute() or source.startswith(("/usr/lib/", "/System/Library/")):
                continue
            if dependency.resolve() == original.resolve():
                continue  # A dylib's own install name is also in otool -L.
            name = dependency.name
            if name in copied and copied[name] != dependency.resolve():
                raise RuntimeError(f"Two different libraries share the name {name}")
            if name not in copied:
                destination = frameworks / name
                shutil.copy2(dependency, destination)
                destination.chmod(0o755)
                copied[name] = dependency.resolve()
                subprocess.run(["install_name_tool", "-id", f"@rpath/{name}", str(destination)], check=True)
                pending.append((dependency, destination))
            prefix = "@loader_path" if binary.parent == frameworks else "@loader_path/../Frameworks"
            subprocess.run(["install_name_tool", "-change", reference, f"{prefix}/{name}", str(binary)], check=True)
    for library in frameworks.iterdir():
        subprocess.run(["codesign", "--force", "--sign", "-", str(library)], check=True)


def verify(app: Path, arch: str, minimum_os: str) -> None:
    """Reject host-specific load paths and binaries incompatible with the bundle."""
    root = app.resolve()
    binaries = list((app / "Contents/MacOS").iterdir()) + list((app / "Contents/Frameworks").iterdir())
    supported = tuple(int(part) for part in minimum_os.split("."))
    supported = supported + (0,) * (3 - len(supported))
    for binary in binaries:
        subprocess.run(["lipo", str(binary), "-verify_arch", arch], check=True)
        build = subprocess.check_output(["xcrun", "vtool", "-show-build", str(binary)], text=True)
        match = re.search(r"^\s*(?:minos|version) (\d+(?:\.\d+)*)$", build, re.MULTILINE)
        if match is None:
            raise RuntimeError(f"Cannot determine the minimum macOS version for {binary}")
        required = tuple(int(part) for part in match[1].split("."))
        required = required + (0,) * (3 - len(required))
        if required > supported:
            raise RuntimeError(f"{binary.name} requires macOS {match[1]}, but the app advertises {minimum_os}; rebuild this dependency for {minimum_os}")
        for index, dependency in enumerate(dependencies(binary)):
            reference = str(dependency)
            # otool lists a dylib's own install name before its dependencies.
            if index == 0 and binary.suffix == ".dylib" and reference == f"@rpath/{binary.name}":
                continue
            if reference.startswith(("/usr/lib/", "/System/Library/", "@rpath/libswift")):
                continue
            if reference.startswith("@loader_path/"):
                resolved = (binary.parent / reference.split("/", 1)[1]).resolve()
                if resolved.is_relative_to(root) and resolved.is_file():
                    continue
            raise RuntimeError(f"{binary.name} still depends on {reference}; bundle this library before distributing the app")


if __name__ == "__main__":
    if len(sys.argv) != 5:
        sys.exit("Usage: bundle-macos-libs.py <app-bundle> <architecture> <minimum-macos> <cargo-profile-dir>")
    app = Path(sys.argv[1])
    try:
        bundle(app, Path(sys.argv[4]))
        verify(app, sys.argv[2], sys.argv[3])
    except (OSError, RuntimeError, subprocess.CalledProcessError) as error:
        sys.exit(f"macOS library packaging failed: {error}")
