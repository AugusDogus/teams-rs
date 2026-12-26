"""Patch private copies of locked Rune crates without modifying Cargo's Git cache."""
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib


ROOT = Path(__file__).resolve().parents[1]
APP = ROOT / "ui-rune"
PATCHES = ROOT / "build/rune"
URL = "https://github.com/anomalyco/rune"
VIRTUAL_LIST_PATCH = "virtual-list-order.patch"


def prepare(rev, source, target, names, patches):
    # Include this script in the key so manifest rewrites invalidate the cache.
    digest = hashlib.sha256(Path(__file__).read_bytes())
    for patch in patches:
        digest.update(patch.read_bytes())
    tree = target / f"rune-{rev[:8]}-{digest.hexdigest()[:12]}"
    crates = [f"crates/{name}" for name in names]
    if tree.is_dir() and all((tree / crate / "Cargo.toml").is_file() for crate in crates):
        return tree
    if tree.exists():
        shutil.rmtree(tree)
    target.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=target) as tmp:
        work = Path(tmp) / "rune"
        work.mkdir()
        archive = Path(tmp) / "rune.tar"
        subprocess.run(["git", "archive", "-o", archive, rev, "Cargo.toml", "LICENSE", *crates], cwd=source, check=True)
        with tarfile.open(archive) as tar:
            kwargs = {"filter": "data"} if hasattr(tarfile, "data_filter") else {}
            tar.extractall(work, **kwargs)
        for patch in patches:
            subprocess.run(["git", "-c", "core.autocrlf=false", "apply", "--directory", work.relative_to(ROOT).as_posix(), patch], cwd=ROOT, check=True)
        # A path dependency no longer resolves its siblings in the git checkout.
        # Point workspace-inherited crates back to the same pin.
        pin = f'git = "{URL}", rev = "{rev}"'
        for path in [work / "Cargo.toml", *(work / crate / "Cargo.toml" for crate in crates)]:
            manifest = path.read_text(encoding="utf-8")
            if path.parent == work:
                manifest = re.sub(r'(?ms)^members = \[.*?^\]', f"members = {json.dumps(crates)}", manifest)
            else:
                manifest = manifest.replace("[package]\n", '[package]\nworkspace = "../.."\n', 1)
            path.write_text(re.sub(r'path = "(?:crates/|themes/)[^"]+"', pin, manifest), encoding="utf-8", newline="\n")
        work.rename(tree)
    return tree


def _write_config(packages, manifest_dir, target_subdir, names, patches, env_lines=""):
    rev = tomllib.loads((manifest_dir / "Cargo.toml").read_text(encoding="utf-8"))["dependencies"]["rune"]["rev"]
    source = f"git+{URL}?rev={rev}#{rev}"
    rune = next(p for p in packages if p["name"] == "rune" and p["source"] == source)
    target = manifest_dir / "target" / target_subdir
    tree = prepare(rev, Path(rune["manifest_path"]).parents[2], target, names, patches)
    lock = (manifest_dir / "Cargo.lock").read_text(encoding="utf-8")
    for name in names:
        prefix = f'name = "{name}"\nversion = '
        before, sep, after = lock.partition(prefix)
        if not sep or after.splitlines()[1] != f'source = "{source}"':
            sys.exit(f"Expected {name} from Rune {rev} in {manifest_dir.relative_to(ROOT).as_posix()}/Cargo.lock")
        lock = before + sep + after.replace(f'source = "{source}"\n', "", 1)
    config = target / "config.toml"
    (target / "Cargo.lock").write_text(lock, encoding="utf-8", newline="\n")
    entries = "".join(
        f'{name} = {{ path = {json.dumps(str(tree / "crates" / name))} }}\n'
        for name in names
    )
    config.write_text(
        f'{env_lines}'
        f'[resolver]\nlockfile-path = {json.dumps(str(target / "Cargo.lock"))}\n'
        f'[patch."{URL}"]\n{entries}',
        encoding="utf-8",
        newline="\n",
    )
    return config


def patched_config(packages):
    names = ("rune-motion", "rune-host", "rune-window", "rune-gpu", "rune-runtime-paint", "rune-render-core", "rune-render-fx", "rune-runtime", "rune-kit-core")
    patches = [PATCHES / name for name in ("alpha.patch", "x11-state.patch", "x11-pace.patch", "linux-render.patch", "blur.patch", "relative.patch", VIRTUAL_LIST_PATCH)]
    return _write_config(packages, APP, "linux", names, patches, '[env]\nTEAMS_RUNE_RELATIVE_ANCHORS = "1"\n')


def paint_fix_config(packages, manifest_dir=APP, target_subdir="patched"):
    """Apply the cross-platform virtual-list ordering fix (anomalyco/rune#11867)."""
    return _write_config(packages, manifest_dir, target_subdir, ("rune-runtime-paint",), [PATCHES / VIRTUAL_LIST_PATCH])
