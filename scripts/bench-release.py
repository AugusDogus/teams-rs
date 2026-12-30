"""Check the Linux candidate against the signed archive in the current beta feed."""

import argparse
import json
import subprocess
import sys
import tempfile
from pathlib import Path

import beta


def fetch(feed, path):
    version = feed["release"]["version"]
    beta.version_tuple(version)
    sequence = feed["sequence"]
    if type(sequence) is not int or sequence < 1:
        raise ValueError("Invalid beta sequence")
    target = "linux-x64-tar"
    name = beta.TARGETS[target].format(version)
    if not path.exists():
        path.write_bytes(beta.download(f"{beta.REPO}/releases/download/v{version}/{name}"))
    beta.verify_target(path, feed["release"]["targets"][target], version, sequence, target)


INTERACTION_BUDGETS = (("p50", 0.5, 0.20), ("p95", 1.0, 0.35))
LAUNCH_BUDGETS = (("p50", 40.0, 0.20), ("p95", 80.0, 0.35))


def slower(previous, candidate):
    # Ignore sub-millisecond runner jitter. Require a second, independent
    # interleaved run before stopping a build on noisy shared hardware.
    flagged = {
        f"{key}.{stat}"
        for key in ("short", "long", "typing", "wheel", "scrolled")
        for stat, floor, ratio in INTERACTION_BUDGETS
        if candidate[key][stat] - previous[key][stat] > max(floor, ratio * previous[key][stat])
    }
    if "launch" in previous and "launch" in candidate:
        flagged |= {
            f"launch.{stat}"
            for stat, floor, ratio in LAUNCH_BUDGETS
            if candidate["launch"][stat] - previous["launch"][stat] > max(floor, ratio * previous["launch"][stat])
        }
    return flagged


def compare(old, new):
    command = [sys.executable, "-B", Path(__file__).with_name("bench-rune.py"), old, new]
    result = json.loads(subprocess.check_output(command))
    baseline = result[str(old.resolve())]["ms"]
    current = result[str(new.resolve())]["ms"]
    print(json.dumps({"previous_ms": baseline, "candidate_ms": current}, indent=2), flush=True)
    return slower(baseline, current)


def guard(old, new):
    first = compare(old, new)
    if first:
        print("Rechecking possible regressions in " + ", ".join(sorted(first)), flush=True)
        confirmed = first & compare(old, new)
        if confirmed:
            sys.exit("Repeated Linux fixture regression in " + ", ".join(sorted(confirmed)))


def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("candidate", type=Path)
    new = args.parse_args().candidate
    with tempfile.TemporaryDirectory() as tmp:
        archive = Path(tmp) / "previous.tar.zst"
        fetch(json.loads(beta.FEED.read_bytes()), archive)
        subprocess.run(["tar", "-xf", archive, "-C", tmp, "teams/bin"], check=True)
        guard(Path(tmp) / "teams/bin/teams", new)


if __name__ == "__main__":
    main()
