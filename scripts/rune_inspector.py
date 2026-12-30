"""Isolated fixture process and Rune inspect v2 client for the desktop checks."""

from contextlib import contextmanager
import json
import os
import select
import subprocess
import tempfile
from time import perf_counter_ns


class Inspector:
    def __init__(self, app, started_ns=None):
        self.app = app
        self.started_ns = started_ns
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

    def check_glide(self):
        """Check one wheel notch and return ms through the first movement frame."""
        # Track one visible message. Rune's scripted wheel has no tick count,
        # so a 40-point delta requests one notch (120 points of motion).
        anchor = "m-1793184720027"
        start = self.expect(anchor)["rect"][1]
        before = perf_counter_ns()
        self.input("wheel", key="transcript", dy=40, precise=False, notch=True)
        self.call("clock", advance=1 / 60)
        elapsed_ms = (perf_counter_ns() - before) / 1_000_000
        first = self.expect(anchor)["rect"][1] - start
        self.call("clock", advance=0.25)
        total = self.expect(anchor)["rect"][1] - start
        if not (0 < first < total and abs(total - 120) < 0.5):
            raise AssertionError(f"One notch should glide 120 points, moved {first:g} after 1/60 s and {total:g} overall")
        return elapsed_ms


@contextmanager
def fixture(binary, scene):
    # Rune's stdin transport keeps the socket private to this child. Start
    # without a display, session bus, ambient Teams settings or user cache.
    with tempfile.TemporaryDirectory(prefix="teams-inspect-") as home:
        env = dict(HOME=home, XDG_RUNTIME_DIR=home, PATH=os.defpath, TEAMS_OFFLINE="1",
                   TEAMS_NO_PERSIST="1", TEAMS_OBSERVER="1", TEAMS_NO_NOTIFY="1")
        command = [binary, "--scene", scene, "--realtime", "--inspect-socket", "stdin", "--max-duration", "60"]
        started_ns = perf_counter_ns()
        with subprocess.Popen(command, cwd=home, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as app:
            try:
                ui = Inspector(app, started_ns=started_ns)
                hello = ui.call("hello")
                if hello["protocol"] != "rune-inspect" or hello["version"] != 2:
                    raise RuntimeError(f"Expected rune-inspect v2, received {hello}")
                ui.call("clock", mode="virtual")
                yield ui
                ui.call("quit", confirm=True)
                if app.wait(timeout=10):
                    raise RuntimeError(f"Rune exited with status {app.returncode} after {scene}")
            finally:
                if app.poll() is None:
                    app.kill()
