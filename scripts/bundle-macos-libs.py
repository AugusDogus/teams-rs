#!/usr/bin/env python3
"""Copy non-system Mach-O dependencies into a local app bundle."""

from pathlib import Path
import shutil
import subprocess
import sys


def dependencies(binary: Path) -> list[Path]:
    output = subprocess.check_output(["otool", "-L", str(binary)], text=True)
    return [Path(line.strip().split(" (compatibility version", 1)[0])
            for line in output.splitlines()[1:]]


def bundle(app: Path) -> None:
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


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("Usage: bundle-macos-libs.py <app-bundle>")
    bundle(Path(sys.argv[1]))
