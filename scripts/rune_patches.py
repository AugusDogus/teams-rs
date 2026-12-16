"""Patch private copies of locked Rune crates without modifying Cargo’s Git cache."""
import hashlib
import json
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


def prepare(rev, source, target, names, patches):
    # Include this script in the key so manifest rewrites invalidate the cache.
    digest = hashlib.sha256(Path(__file__).read_bytes())
    for patch in patches:
        digest.update(patch.read_bytes())
    tree = target / f"rune-{rev[:8]}-{digest.hexdigest()[:12]}"
    if tree.is_dir():
        return tree
    target.mkdir(parents=True, exist_ok=True)
    crates = [f"crates/{name}" for name in names]
    with tempfile.TemporaryDirectory(dir=target) as tmp:
        work = Path(tmp) / "rune"
        work.mkdir()
        archive = Path(tmp) / "rune.tar"
        subprocess.run(["git", "archive", "-o", archive, rev, "Cargo.toml", "LICENSE", *crates], cwd=source, check=True)
        subprocess.run(["tar", "-xf", archive], cwd=work, check=True)
        for patch in patches:
            subprocess.run(["git", "-c", "core.autocrlf=false", "apply", "--directory", work.relative_to(ROOT).as_posix(), patch], cwd=ROOT, check=True)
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


def patched_config(packages, platform):
    if platform == "linux":
        names = ("rune", "rune-window", "rune-render", "rune-gpu")
        patches = [PATCHES / name for name in ("alpha.patch", "pipeline.patch", "viewport.patch", "x11-state.patch")]
    elif platform == "macos":
        names = ("rune-gpu",)
        patches = [PATCHES / "metal.patch"]
    elif platform == "windows":
        names = ("rune-render",)
        patches = [PATCHES / "pipeline.patch"]
    else:
        raise ValueError(f"No Rune patches for {platform}")
    rev = tomllib.loads((APP / "Cargo.toml").read_text())["dependencies"]["rune"]["rev"]
    source = f"git+{URL}?rev={rev}#{rev}"
    rune = next(p for p in packages if p["name"] == "rune" and p["source"] == source)
    target = APP / "target" / platform
    tree = prepare(rev, Path(rune["manifest_path"]).parents[2], target, names, patches)
    lock = (APP / "Cargo.lock").read_text()
    for name in names:
        prefix = f'name = "{name}"\nversion = '
        before, sep, after = lock.partition(prefix)
        if not sep or after.splitlines()[1] != f'source = "{source}"':
            sys.exit(f"Expected {name} from Rune {rev} in ui-rune/Cargo.lock")
        lock = before + sep + after.replace(f'source = "{source}"\n', "", 1)
    config = target / "config.toml"
    (target / "Cargo.lock").write_text(lock)
    entries = "".join(
        f'{name} = {{ path = {json.dumps(str(tree / "crates" / name))} }}\n'
        for name in names
    )
    config.write_text(
        f'[resolver]\nlockfile-path = {json.dumps(str(target / "Cargo.lock"))}\n'
        f'[patch."{URL}"]\n{entries}')
    return config
