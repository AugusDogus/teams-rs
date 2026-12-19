"""Host-side sampling. Strobe takes its own exclusive timing lock for each recording."""

import json
import os
import runpy
import subprocess
import sys
import time
from pathlib import Path

bench = runpy.run_path(str(Path(__file__).with_name("bench-linux.py")))
CLIENTS = {"rs": "teams", "prior-rs": "teams", "tfl": "teams-for-linux", "web": "chrome"}


def pid(container, name):
    table = subprocess.check_output(
        ["docker", "top", os.environ["T"] + "-" + container, "-eo", "pid,ppid,comm"], text=True
    )
    rows = [line.split(None, 2) for line in table.splitlines()[1:]]
    buses = {p for p, _, cmd in rows if cmd == "dbus-run-sessio"}
    (main,) = [int(p) for p, parent, cmd in rows if parent in buses and cmd == name]
    return main


def growth():
    pids = {key: pid(key, name) for key, name in CLIENTS.items()}
    start = time.monotonic()
    for minute in range(121):
        time.sleep(max(0, start + minute * 60 - time.monotonic()))
        elapsed = time.monotonic() - start
        if abs(elapsed - minute * 60) >= 1:
            sys.exit("Missed a memory sample")
        row = {"minute": minute, "elapsed_seconds": round(elapsed, 3)}
        for key, name in CLIENTS.items():
            row[key] = bench["memory_snapshot"](pids[key], name)
        print(json.dumps(row), flush=True)


def resources(keys, prefix=""):
    pids = {key: pid(prefix + key, CLIENTS[key]) for key in keys}
    for offset in range(3):
        for key in keys[offset:] + keys[:offset]:
            row = bench["record"](str(Path("strobe").absolute()), pids[key], CLIENTS[key])
            print(json.dumps({"client": key, "sample": row}), flush=True)


if __name__ == "__main__":
    if sys.argv[1:] == ["growth"]:
        growth()
    else:
        resources(sys.argv[1:] or list(CLIENTS), os.environ.get("PREFIX", ""))
