"""Run via scripts/rune-snap-all.sh --sweep or --smoke in the offline build image."""

import json
import math
import os
import shlex
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from itertools import product
from pathlib import Path

BINARY = Path("ui-rune/target/release/teams")
SMOKE = {"chat", "thread", "suggested-draft", "gif-picker", "new-event", "search",
         "forward-list", "field-menu", "settings-general", "video-over", "meeting-chat", "meeting-prejoin"}
FIXED_ROLES = {"dialog", "alertdialog", "menu", "toolbar"}
FIXED_CONTROLS = {"wc-close", "call-leave", "prejoin-join", "sidebar-toggle",
                  "palette-keys", "forward-send", "forward-cancel", "video-actions"}
# Minimum and default window sizes from spec_with and meeting_spec_with.
# At 720x562 a draft with pictures once crashed during layout.
WINDOWS = [
    ([], [(720, 480), (1100, 760), (720, 562)]),
    (["--window", "meeting"], [(640, 440), (1000, 680), (720, 562)]),
]


def fits(rect, bounds):
    x, y, w, h = rect
    left, top, width, height = bounds
    return (w > 0 and h > 0 and x >= left - 0.5 and y >= top - 0.5
            and x + w <= left + width + 0.5 and y + h <= top + height + 0.5)


def check(tree, size, scale, theme):
    if (tree["viewport"] != list(size) or tree["scale"] != scale
            or tree["dark_system"] != (theme == "dark")):
        raise ValueError("Rune rendered a different viewport, scale or theme")
    if tree["warnings"]:
        raise ValueError(f'Rune warnings: {tree["warnings"]}')
    viewport = [0, 0, *size]
    elements = tree["elements"]
    if not elements or elements[0]["rect"] != viewport:
        raise ValueError("the root does not fill the window")
    by_path = {e["path"]: e for e in elements}
    if not any(e.get("key") == "wc-close" for e in elements):
        raise ValueError("the window has no Close button")
    for e in elements:
        path, rect = e["path"], e["rect"]
        if len(rect) != 4 or not all(map(math.isfinite, rect)) or min(rect[2:]) < 0:
            raise ValueError(f"{path} has invalid geometry {rect}")
        # Scroll content can legitimately extend beyond the screen. Check
        # fixed surfaces and actionable controls on the active layer only.
        if e["inert"]:
            continue
        if (e.get("role") in FIXED_ROLES or e.get("key") in FIXED_CONTROLS
                or path.endswith("/video-panel/video-controls")):
            if not fits(rect, viewport):
                raise ValueError(f"{path} {rect} is outside the window")
        # A growing title in a Kit ListRow can collapse its text column
        # and draw the name a half-line below the icons.
        if e.get("key") == "content" and rect[3] == 0:
            parent = by_path.get(path.rsplit("/", 1)[0])
            if parent and parent["role"] == "listitem" and parent["rect"][3] > 0:
                raise ValueError(f"{path} has a zero-height list row title")
        if e.get("key") == "composer":
            pane = by_path[path.rsplit("/", 1)[0]]["rect"]
            if not fits(rect, pane) or not fits(rect, viewport):
                raise ValueError(f"{path} {rect} is outside its pane {pane} or window")
        if path.endswith("/composer-text-area/scroll"):
            box = by_path[path.split("/composer/", 1)[0] + "/composer"]["rect"]
            if not fits(rect, box):
                raise ValueError(f"{path} {rect} is outside its composer {box}")


def run(args, home):
    env = {"HOME": home, "PATH": os.environ["PATH"], "TEAMS_OFFLINE": "1",
           "TEAMS_NO_PERSIST": "1", "TEAMS_OBSERVER": "1"}
    result = subprocess.run([BINARY, *args], env=env, capture_output=True, text=True, timeout=30)
    if result.returncode or "panicked at" in result.stderr:
        raise ValueError(f"teams exited {result.returncode}: {result.stderr.strip()}")
    return result.stdout


def inspect(case):
    window, scene, size, scale, theme = case
    args = [*window, "--scene", scene, "--size", f"{size[0]}x{size[1]}",
            "--scale", str(scale), "--theme", theme]
    # Match rune-snap-all. The compact form needs a layout pass for its
    # calendar slot before the fixture's already-open menu can anchor to it.
    if scene in {"showcase-unread", "showcase-top", "reactions", "new-event-times"}:
        args.extend(["--at", "1"])
    with tempfile.TemporaryDirectory() as home:
        tree = Path(home) / "tree.json"
        try:
            run([*args, "--tree", str(tree)], home)
            check(json.loads(tree.read_text()), size, scale, theme)
        except (ValueError, KeyError, TypeError, OSError, subprocess.TimeoutExpired) as error:
            return shlex.join(args), str(error)
    return None


def sweep(mode, themes, *requested):
    release = BINARY.stat()
    smoke = mode == "--smoke"
    if smoke and requested:
        sys.exit("Use --sweep SCENE... to select scenes.")
    selected = SMOKE if smoke else set(requested)
    themes = themes.split()
    if not themes or set(themes) - {"dark", "light"}:
        sys.exit("RUNE_THEMES must contain dark, light or both.")
    available = set()
    cases = []
    scales = (1, 1.25) if smoke else (1, 1.25, 2)
    for window, sizes in WINDOWS:
        with tempfile.TemporaryDirectory() as home:
            scenes = run([*window, "--list-scenes"], home).split()
        if not scenes:
            sys.exit(f"No scenes listed for {window or 'main'}.")
        available.update(scenes)
        if selected:
            scenes = [scene for scene in scenes if scene in selected]
        cases.extend(product([window], scenes, sizes[:2] if smoke else sizes, scales, themes))
    if selected - available:
        sys.exit(f"Unknown scene(s): {', '.join(sorted(selected - available))}")
    print(f"Checking {len(cases)} layouts in {len(selected or available)} scenes.")
    failures = 0
    with ThreadPoolExecutor(max_workers=4) as workers:
        for i, failure in enumerate(workers.map(inspect, cases), 1):
            if failure:
                args, error = failure
                failures += 1
                print(f"FAIL ({i}/{len(cases)}) {args}: {error}")
                print(f"  scripts/rune-snap.sh --remote /tmp/rune-{i}.png {args}")
            if i % 100 == 0:
                print(f"{i}/{len(cases)} checked, {failures} failed")
    current = BINARY.stat()
    if not os.path.samestat(current, release) or current.st_mtime_ns != release.st_mtime_ns:
        sys.exit("The release changed during this sweep. Rerun it after the build finishes.")
    print(f"{len(cases) - failures}/{len(cases)} layouts passed, {failures} failed")
    return int(failures > 0)


if __name__ == "__main__":
    if len(sys.argv) < 3 or sys.argv[1] not in ("--smoke", "--sweep"):
        sys.exit("Run scripts/rune-snap-all.sh --smoke or --sweep [SCENE...] instead.")
    if not BINARY.is_file():
        sys.exit(f"Missing {BINARY}. Run scripts/remote-build.sh --rune --release first.")
    try:
        sys.exit(sweep(*sys.argv[1:]))
    except (OSError, ValueError, subprocess.TimeoutExpired) as error:
        sys.exit(f"Sweep failed: {error}")
