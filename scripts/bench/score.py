"""Compare the two native builds in one lab run. Lower is better for every budget."""

from math import ceil, isfinite
from statistics import median

MIB = 2**20
RESOURCE_LIMITS = {
    # relative and absolute tolerance, in the published units
    "pss_bytes": (0.05, 8 * MIB),
    "cpu_percent": (0.15, 0.1),
    "gpu_percent": (0.15, 2.5),
    "vram_mib": (0.10, 5),
    "switches_per_second": (0.20, 10),
}
# Live warm launch includes Microsoft Teams server round-trips, so it is
# validated for the cross-client chart but excluded from native regression
# and stability gates (startup is gated offline in offline_ms.launch).
CHAT_LIMITS = {
    "switch_ms": (0.15, 4),
    "typing_ms": (0.15, 3),
    "wheel_ms": (0.15, 4),
    "gaps_ms": (0.15, 4),
}
# Fixed 60 Hz lab on g2-standard-4 (2.2 GHz vCPU). Flag a missed refresh at
# p95 or runaway scrolling CPU even if the previous release was equally slow.
SCROLL_CEILINGS = {"gaps_ms": 25, "scrolling.cpu_percent": 60}


def positive(values, count):
    if len(values) != count or any(type(v) not in (int, float) or not isfinite(v) or v < 0 for v in values):
        raise ValueError(f"Expected {count} finite nonnegative readings")
    return values


def gap(bursts):
    if len(bursts) != 24:
        raise ValueError("Missing scroll bursts")
    gaps = []
    for burst in bursts:
        events = positive(burst["input_ms"], 6)
        if any(abs(t - 50 * i) >= 25 for i, t in enumerate(events)):
            raise ValueError("Late wheel input")
        changes = burst["update_ms"]
        positive(changes, len(changes))
        if not changes or sorted(set(changes)) != changes or not 0 < changes[0] < 150:
            raise ValueError("No verified scroll motion")
        edges = [0] + [t for t in changes if t < 150] + [150]
        gaps.extend(edges[i] - edges[i - 1] for i in range(1, len(edges)))
    return sorted(gaps)[ceil(0.95 * len(gaps)) - 1]


def readings(row):
    values = {}
    for workload in ("idle", "scrolling", "video_call"):
        for counter in RESOURCE_LIMITS:
            series = positive([sample[counter] for sample in row[workload]], 3)
            if counter == "pss_bytes" and min(series) == 0:
                raise ValueError("Empty process")
            values[f"{workload}.{counter}"] = median(series)
    values["launch_ms"] = median(positive(row["launch_ms"], 5))
    for metric in CHAT_LIMITS:
        if metric == "gaps_ms":
            values[metric] = gap(row["scroll_bursts"])
        else:
            values[metric] = median(positive(row[metric], 15))
    if "switch_rechecks_ms" in row:
        trials = row["switch_ms"] + [v for batch in row["switch_rechecks_ms"] for v in batch]
        values["switch_p95_ms"] = sorted(positive(trials, 45))[ceil(.95 * 45) - 1]
    growth = positive(row["growth_pss_bytes"], 121)
    values["after_bytes"] = growth[-1]
    values["change_bytes"] = growth[-1] - growth[0]
    return values


def regressions(before, after):
    limits = {**CHAT_LIMITS, "after_bytes": (0.05, 8 * MIB), "change_bytes": (0.1, 12 * MIB)}
    for workload in ("idle", "scrolling", "video_call"):
        limits.update({f"{workload}.{counter}": budget for counter, budget in RESOURCE_LIMITS.items()})
    limits["switch_p95_ms"] = (0.25, 5)
    findings = {}
    for metric, (fraction, floor) in limits.items():
        previous, current = before[metric], after[metric]
        over_budget = metric in SCROLL_CEILINGS and current > SCROLL_CEILINGS[metric]
        if over_budget or current - previous > max(floor, abs(previous) * fraction):
            findings[metric] = [previous, current]
    return findings


def unstable(row):
    """Flag a median unsupported by either neighbor. Retain all observations."""
    flags = []
    for workload in ("idle", "scrolling", "video_call"):
        for metric, (_, floor) in RESOURCE_LIMITS.items():
            low, center, high = sorted(sample[metric] for sample in row[workload])
            if min(center - low, high - center) > max(2 * floor, center * 0.3):
                flags.append(f"{workload}.{metric}")
    for metric, (_, floor) in CHAT_LIMITS.items():
        if metric == "gaps_ms":
            continue
        series = row[metric]
        center = median(series)
        if median(abs(n - center) for n in series) > max(2 * floor, center * 0.3):
            flags.append(metric)
    return flags
