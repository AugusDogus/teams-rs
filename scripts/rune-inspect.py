#!/usr/bin/env python3
"""Drive offline Rune fixtures by element key over the v2 inspect socket."""

import argparse
import json
import os
from pathlib import Path
import select
import subprocess
import tempfile


class Inspector:
    def __init__(self, app):
        self.app = app
        self.request = 0

    def call(self, method, **params):
        self.request += 1
        request = dict(jsonrpc="2.0", id=self.request, method=method, params=params)
        print(json.dumps(request), file=self.app.stdin, flush=True)
        if not select.select([self.app.stdout], [], [], 20)[0]:
            raise TimeoutError(f"Rune did not answer {method} within 20 seconds")
        line = self.app.stdout.readline()
        if not line:
            raise RuntimeError(f"Rune closed the inspect socket during {method}")
        reply = json.loads(line)
        if reply.get("id") != self.request or "error" in reply:
            raise RuntimeError(f"{method} {params} failed with {reply}")
        return reply["result"]

    def input(self, kind, **fields):
        self.call("input", type=kind, **fields, awaitFrame=True)

    def expect(self, key, **fields):
        result = self.call("find", key=key)
        if result["total"] != 1:
            raise AssertionError(f"Expected one {key}, found {result['total']}")
        match = result["match"]
        for field, expected in fields.items():
            if match.get(field) != expected:
                raise AssertionError(f"{key}.{field} expected {expected!r}, got {match.get(field)!r}")
        return match


def compose(ui):
    ui.input("tap", key="composer-input")
    ui.input("paste", text="quoted words", html="<blockquote>quoted words</blockquote>")
    ui.expect("composer-input", text="> quoted words")
    ui.input("key", name="z", cmd=True)
    ui.expect("composer-input", text="")
    ui.input("type", text="@cl")
    ui.input("key", name="Enter")
    ui.expect("composer-input", text="@Clara Whitmore ", focused=True)


def stash(ui):
    ui.input("tap", key="pane-main-stash-tab")
    ui.expect("stash-menu", role="list")
    ui.input("key", name="Down")
    ui.input("key", name="Enter")
    ui.expect("composer-input", text="Could we review the empty states together after the design crit?", focused=True)
    if ui.call("find", key="stash-menu")["matched"]:
        raise AssertionError("Stash stayed open after restore")


def drafts(ui):
    ui.input("tap", key="suggestion-insert-to-lena")
    ui.expect("composer-input", text="Thanks, that matches what I see too.")
    ui.call("window.resize", width=640, height=547)
    ui.call("clock", advance=0.5)
    ui.input("tap", key="suggestion-insert-to-mira")
    ui.call("clock", advance=0.5)
    ui.expect("suggestion-in-box-to-mira")
    ui.expect("suggestion-insert-to-lena")
    ui.expect("composer-input", text="Yes: the time labels pass at 4.6:1 on both themes.")


def settings(ui):
    ui.input("tap", key="open-settings")
    ui.input("tap", key="settings-search")
    ui.input("type", text="monospace")
    ui.expect("settings-hit-0", label="Monospace font, Appearance")
    ui.input("key", name="Enter")
    ui.call("clock", advance=0.5)
    ui.expect("settings-title", text="Appearance")
    _, y, _, height = ui.expect("row-mono-font")["rect"]
    _, top, _, viewport = ui.expect("settings-scroll")["rect"]
    if y < top or y + height > top + viewport + 1:
        raise AssertionError("Search did not scroll the monospace font setting into view")


def switch_chats(ui):
    short = "c-19:fx-release-train@thread.v2"
    ui.input("tap", key=short)
    ui.expect("chat-title", text="Release train")
    ui.expect("m-1793263080003")
    ui.input("tap", key="composer-input")
    ui.input("type", text="release only")

    ui.input("tap", key="c-19:fx-design-review@thread.v2")
    ui.expect("chat-title", text="Design review")
    ui.expect("m-1793185380031")
    ui.expect("composer-input", text="")
    ui.call("clock", advance=0.35)
    # Track one visible message. Rune's scripted wheel has no tick count,
    # so a 40-point delta requests one notch (120 points of motion).
    anchor = "m-1793184720027"
    start = ui.expect(anchor)["rect"][1]
    ui.input("wheel", key="transcript", dy=40, precise=False, notch=True)
    ui.call("clock", advance=1 / 60)
    first = ui.expect(anchor)["rect"][1] - start
    ui.call("clock", advance=0.25)
    total = ui.expect(anchor)["rect"][1] - start
    if not (0 < first < total and abs(total - 120) < 0.5):
        raise AssertionError(f"One notch should glide 120 points, moved {first:g} after 1/60 s and {total:g} overall")

    ui.input("tap", key=short)
    ui.expect("chat-title", text="Release train")
    ui.expect("m-1793263080003")
    ui.expect("composer-input", text="release only")
    if ui.call("find", key=anchor)["matched"]:
        raise AssertionError("A Design review message remained in Release train")


CHECKS = {"compose": compose, "stash": stash, "suggested-several": drafts, "chat": settings, "default": switch_chats}


def run(binary, scene, snap_dir):
    # Rune's stdin transport keeps the socket private to this child. Start
    # without a display, session bus, ambient Teams settings or user cache.
    with tempfile.TemporaryDirectory(prefix="teams-inspect-") as home:
        env = dict(HOME=home, XDG_RUNTIME_DIR=home, PATH=os.defpath, TEAMS_OFFLINE="1",
                   TEAMS_NO_PERSIST="1", TEAMS_OBSERVER="1", TEAMS_NO_NOTIFY="1")
        command = [binary, "--scene", scene, "--realtime", "--inspect-socket", "stdin", "--max-duration", "60"]
        with subprocess.Popen(command, cwd=home, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as app:
            try:
                ui = Inspector(app)
                hello = ui.call("hello")
                if hello["protocol"] != "rune-inspect" or hello["version"] != 2:
                    raise RuntimeError(f"Expected rune-inspect v2, received {hello}")
                ui.call("clock", mode="virtual")
                CHECKS[scene](ui)
                if snap_dir:
                    ui.call("clock", advance=0.5)
                    ui.call("snap", path=str(snap_dir / f"{scene}.png"))
                ui.call("quit", confirm=True)
                if app.wait(timeout=10):
                    raise RuntimeError(f"Rune exited with status {app.returncode} after {scene}")
            finally:
                if app.poll() is None:
                    app.kill()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scene", choices=CHECKS, help="run only this fixture")
    parser.add_argument("--snap-dir", type=Path, help="save each final frame to a new PNG (no overwrites)")
    args = parser.parse_args()
    profile = os.environ.get("RUNE_PROFILE", "release")
    binary = Path(__file__).resolve().parents[1] / "ui-rune/target" / profile / "teams-rune"
    if not os.access(binary, os.X_OK):
        parser.error(f"Build teams-rune with scripts/remote-build.sh --rune first. Missing {binary}")
    if args.snap_dir:
        args.snap_dir = args.snap_dir.resolve()
        args.snap_dir.mkdir(parents=True, exist_ok=True)
    for scene in [args.scene] if args.scene else CHECKS:
        try:
            run(binary, scene, args.snap_dir)
        except (AssertionError, RuntimeError, OSError, subprocess.TimeoutExpired) as error:
            raise SystemExit(f"Rune inspection failed in {scene}. {error}") from error
        print(f"Passed {scene}")


if __name__ == "__main__":
    main()
