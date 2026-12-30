"""Export only numeric samples. Never export profiles, reference pixels, URLs or logs."""

import hashlib
import json
from datetime import datetime
from pathlib import Path

from score import RESOURCE_LIMITS, positive, readings, regressions

CLIENTS = {"rs": "teams", "prior-rs": "previous", "tfl": "teams-for-linux", "web": "chrome"}


def rows(path):
    return [json.loads(line) for line in Path(path).read_text().splitlines()]


def numbers(data, keys):
    return {k: positive([data[k]], 1)[0] for k in keys}


def resources(data, key):
    samples = [
        numbers(row["sample"], [*RESOURCE_LIMITS, "private_bytes", "processes"]) for row in data if row["client"] == key
    ]
    if len(samples) != 3 or any(s["processes"] < (1 if key.endswith("rs") else 2) for s in samples):
        raise ValueError("Expected three complete process-tree recordings")
    return samples


def client(key, growth):
    path = Path("a-" + key)
    video = Path("v-" + key)
    launches = rows(path / "launch.jsonl")
    scroll = numbers(json.loads((path / "motion.json").read_text()), ["bursts", "max_lateness_ms"])
    if scroll["bursts"] < 92 or scroll["max_lateness_ms"] >= 25:
        raise ValueError("Scroll workload interrupted")
    motion = [numbers(row, ["changes", "width", "height"]) for row in rows(video / "motion.jsonl")]
    if len(motion) != 2 or any(sample["changes"] < 20 for sample in motion):
        raise ValueError("Video motion missing before or after sampling")
    fps = positive([float(v) for v in (video / "fps").read_text().splitlines()], 2)
    if any(not 16 <= rate <= 24 for rate in fps):
        raise ValueError("Unexpected test stream rate")
    row = {
        "idle": resources(rows("idle.jsonl"), key),
        "scrolling": resources(rows(path / "scrolling.jsonl"), key),
        "scroll_input": scroll,
        "bursts_repeated": (path / "bursts-repeated").exists(),
        "video_repeated": (video / "repeated").exists(),
        "video_call": resources(rows(video / "call.jsonl"), key),
        "video_checks": motion,
        "sender_fps": fps,
        "growth_pss_bytes": [sample[key]["pss_bytes"] for sample in growth],
        "growth_private_bytes": positive([sample[key]["private_bytes"] for sample in growth], 121),
        "launch_ms": [launch["ready_ms"] for launch in launches],
        "chat_clicks_ms": [positive(v["chat_clicks_ms"], len(v["chat_clicks_ms"])) for v in launches],
        "sidebar_ms": positive([launch["sidebar_ms"] for launch in launches], 5),
        "scroll_bursts": [
            {name: burst[name] for name in ("input_ms", "update_ms")}
            for burst in json.loads((path / "bursts.json").read_text())
        ],
    }
    for task in ("switch", "typing", "wheel"):
        row[task + "_ms"] = json.loads((path / (task + ".json")).read_text())
    if key.endswith("rs"):
        row["switch_rechecks_ms"] = [positive(trial, 15) for trial in rows(path / "recheck.jsonl")]
    readings(row)
    return row


def offline():
    report = json.loads(Path("offline.json").read_text())
    metrics = ("launch", "short", "long", "typing", "wheel", "scrolled")
    return {
        key: {name: numbers(report[path]["ms"][name], ("p50", "p95")) for name in metrics}
        for key, path in (("teams", "/new/teams"), ("previous", "/old/teams"))
    }


def collect():
    growth = rows("growth.jsonl")
    elapsed = positive([v["elapsed_seconds"] for v in growth], 121)
    if any(row["minute"] != i or abs(elapsed[i] - i * 60) >= 1 for i, row in enumerate(growth)):
        raise ValueError("Expected per-minute memory samples covering two hours")
    clients = {name: client(key, growth) for key, name in CLIENTS.items()}
    changes = regressions(readings(clients["previous"]), readings(clients["teams"]))
    date = datetime.strptime(Path("growth.started").read_text().strip(), "%Y-%m-%dT%H:%M:%SZ")
    return {
        "date_utc": date.date().isoformat(),
        "binary_sha256": {
            key: hashlib.sha256(Path(path, "teams/bin/teams").read_bytes()).hexdigest()
            for key, path in (("teams", "current"), ("previous", "previous"))
        },
        "elapsed_seconds": elapsed,
        "seconds_per_sample": 30,
        "idle_repeated": Path("idle-repeated").exists(),
        "clients": clients,
        "offline_ms": offline(),
        "review": changes,
    }


if __name__ == "__main__":
    print(json.dumps(collect(), allow_nan=False))
