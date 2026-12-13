#!/usr/bin/env python3
"""Exercise the packaged Windows app offline on Windows or under Wine and Xvfb."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import zipfile


def check_package(archive: Path, output: Path, scratch: Path):
    checksum = archive.with_suffix(".zip.sha256")
    expected = checksum.read_text(encoding="ascii").partition(" ")[0]
    with archive.open("rb") as source:
        if hashlib.file_digest(source, "sha256").hexdigest() != expected:
            raise SystemExit(f"Checksum mismatch for {archive}. Rebuild the ZIP and its checksum together.")
    with zipfile.ZipFile(archive) as package:
        package.extractall(scratch)
    app = scratch / "Teams Rune"
    fixtures = Path("ui-rune/tests/fixtures")
    shutil.copytree(Path(__file__).resolve().parents[1] / fixtures, app / fixtures)
    env = dict(os.environ, TEAMS_OFFLINE="1", TEAMS_NO_PERSIST="1", TEAMS_OBSERVER="1")
    runner = []
    if os.name != "nt":
        for key in ("DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET"):
            env.pop(key, None)
        env.update(WINEPREFIX=str(scratch / "wine"), WINEDLLOVERRIDES="mscoree,mshtml=", WINEDEBUG="-all")
        # Keep Xvfb alive until Wine's background processes have exited.
        runner = ["xvfb-run", "-a", "sh", "-c", 'wine "$@"; status=$?; wineserver -w; exit "$status"', "wine"]

    command = [*runner, str(app / "teams-rune.exe")]
    receipt = app / "teams-rune-beta.json"
    if receipt.exists():
        # The helper runs outside the install folder and must load before
        # the old version exits. Keep its working directory separate too.
        updates = scratch / "updates"
        updates.mkdir()
        helper = updates / "rune-update-helper-1.exe"
        shutil.copyfile(app / "teams-rune.exe", helper)
        for name in json.loads(receipt.read_bytes()):
            if name.endswith(".dll"):
                shutil.copyfile(app / name, updates / name)
        version = subprocess.check_output([*runner, str(helper), "--version"], cwd=updates, env=env, timeout=120)
        if not version.strip().startswith(b"teams-rune ") or not version.strip().endswith(b" (beta)"):
            raise SystemExit(f"Unexpected update helper banner: {version!r}")
        result = subprocess.run(
            [*runner, str(helper), "--apply-update", "--root", "wrong", "--staged", "wrong", "--exe", "teams-rune.exe"],
            cwd=updates, env=env, timeout=120,
        )
        if result.returncode != 2:
            raise SystemExit(f"Unexpected status for an invalid update handoff: {result.returncode}")
        print("Passed portable helper startup and invalid handoff rejection.")

    output.mkdir(parents=True, exist_ok=False)

    def render(name, scene, *args):
        png, tree = f"{name}.png", f"{name}.json"
        subprocess.run(
            [*command, "--scene", scene, "--size", "1100x760", "--snap", png, "--tree", tree, *args],
            cwd=app, env=env, timeout=120, check=True,
        )
        for file in (png, tree):
            shutil.copyfile(app / file, output / file)
        if not (output / png).read_bytes().startswith(b"\x89PNG\r\n\x1a\n"):
            raise SystemExit(f"{name} produced no PNG. Check {output / tree} for the window state.")
        return json.loads((output / tree).read_text(encoding="utf-8"))["elements"]

    def require(elements, key):
        for element in elements:
            if element.get("key") == key:
                return element
        raise SystemExit(f"Missing {key}. Inspect the snapshots and element trees in {output}.")

    chat = render("chat", "chat")
    require(chat, "messages")
    require(chat, "composer-input")
    require(render("call-video", "call-video"), "call-tile-video-8:orgid:fx-me")
    script = ["--script", "ui-rune/tests/fixtures/scripts/composer.json", "--fps", "10"]
    draft = render("draft", "compose", *script, "--at", "mark:draft")
    require(draft, "staged-img-0")
    require(draft, "staged-file-0")
    text = require(draft, "composer-input").get("text", "")
    if "@Clara Whitmore" not in text or "a draft" not in text:
        raise SystemExit(f"Missing mention or pasted text. Inspect {output / 'draft.json'}.")
    pending = render("pending", "compose", *script, "--at", "mark:end")
    has_pending = any(e.get("key", "").startswith("m-pending-") for e in pending)
    if require(pending, "composer-input").get("text") or not has_pending:
        raise SystemExit(f"Expected an empty composer and a pending message. Inspect {output / 'pending.json'}.")
    print(f"Passed chat, video grid, staged attachments and offline send. Snapshots in {output}.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path, help="trusted ZIP from bundle-windows.py with its .sha256 file")
    parser.add_argument("output", type=Path, help="new directory for the snapshots and element trees")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="teams-windows-") as directory:
        check_package(args.archive, args.output, Path(directory))
