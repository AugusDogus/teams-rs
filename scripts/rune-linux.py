#!/usr/bin/env python3
"""Build with the Linux window patches against the exact locked Rune sources.

Cargo's git checkouts stay read-only. Only the two patched packages become
path dependencies. All their dependencies keep their original sources.
"""
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import tomllib


ROOT = Path(__file__).resolve().parents[1]
APP = ROOT / "ui-rune"
PATCHES = ROOT / "build/rune"
URL = "https://github.com/anomalyco/rune"
CRATES = ("rune", "rune-window")


def prepare(rev, source, target):
    # Include this script in the key so manifest rewrites invalidate the cache.
    patches = sorted(PATCHES.glob("*.patch"))
    digest = hashlib.sha256(Path(__file__).read_bytes())
    for patch in patches:
        digest.update(patch.read_bytes())
    tree = target / f"rune-{rev[:8]}-{digest.hexdigest()[:12]}"
    if tree.is_dir():
        return tree
    target.mkdir(parents=True, exist_ok=True)
    crates = [f"crates/{name}" for name in CRATES]
    with tempfile.TemporaryDirectory(dir=target) as tmp:
        work = Path(tmp) / "rune"
        work.mkdir()
        archive = Path(tmp) / "rune.tar"
        subprocess.run(["git", "archive", "-o", archive, rev, "Cargo.toml", "LICENSE", *crates], cwd=source, check=True)
        subprocess.run(["tar", "-xf", archive], cwd=work, check=True)
        for patch in patches:
            subprocess.run(["patch", "--batch", "--fuzz=0", "-p1", "-i", patch], cwd=work, check=True)
        # A path dependency no longer resolves its siblings in the git checkout.
        # Point workspace-inherited crates back to the same pin.
        pin = f'git = "{URL}", rev = "{rev}"'
        for path in [work / "Cargo.toml", *(work / crate / "Cargo.toml" for crate in crates)]:
            manifest = path.read_text()
            if path.parent == work:
                manifest = re.sub(r'(?ms)^members = \[.*?^\]', f"members = {json.dumps(crates)}", manifest)
            else:
                manifest = manifest.replace("[package]\n", '[package]\nworkspace = "../.."\n', 1)
            path.write_text(re.sub(r'path = "(?:crates/|themes/)[^"]+"', pin, manifest))
        work.rename(tree)
    return tree


def main():
    os.chdir(ROOT)
    subprocess.run(["bash", "scripts/prepare-anomaly.sh"], check=True)
    args = sys.argv[1:]
    # Resolve the normal manifest first. This also fetches an uncached pin
    # and checks the real lockfile before deriving the Linux one.
    host = subprocess.check_output(["rustc", "-vV"], text=True).split("host: ")[1].splitlines()[0]
    metadata = ["cargo", "metadata", "--manifest-path", "ui-rune/Cargo.toml",
                "--format-version=1", f"--filter-platform={host}"]
    metadata.extend(arg for arg in args if arg in ("--locked", "--offline", "--frozen"))
    packages = json.loads(subprocess.check_output(metadata))["packages"]
    rev = tomllib.loads((APP / "Cargo.toml").read_text())["dependencies"]["rune"]["rev"]
    source = f"git+{URL}?rev={rev}#{rev}"
    rune = next(p for p in packages if p["name"] == "rune" and p["source"] == source)
    target = APP / "target/linux"
    tree = prepare(rev, Path(rune["manifest_path"]).parents[2], target)
    lock = (APP / "Cargo.lock").read_text()
    for name in CRATES:
        prefix = f'name = "{name}"\nversion = '
        before, sep, after = lock.partition(prefix)
        if not sep or after.splitlines()[1] != f'source = "{source}"':
            sys.exit(f"Expected {name} from Rune {rev} in ui-rune/Cargo.lock")
        lock = before + sep + after.replace(f'source = "{source}"\n', "", 1)
    config = target / "config.toml"
    (target / "Cargo.lock").write_text(lock)
    config.write_text(
        f'[resolver]\nlockfile-path = {json.dumps(str(target / "Cargo.lock"))}\n'
        f'[patch."{URL}"]\nrune = {{ path = {json.dumps(str(tree / "crates/rune"))} }}\n'
        f'rune-window = {{ path = {json.dumps(str(tree / "crates/rune-window"))} }}\n')
    os.execvp("cargo", ["cargo", "--config", str(config), *args])


if __name__ == "__main__":
    main()
