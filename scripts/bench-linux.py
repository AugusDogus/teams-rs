#!/usr/bin/env python3
"""Measure three signed-in Linux clients with Strobe 0.44.1.

Use the same test account, visible group chat and viewport in each app.
Launch the teams.rs release with TEAMS_NO_PERSIST=1 TEAMS_OBSERVER=1.
Run Teams on the web in a dedicated Chrome process with only that tab.
Wait at least 90 seconds after the last input, then leave the windows idle.
Pass the main process IDs, not a launcher, shell or renderer. No sign-in
data or window contents are collected by this script.

    python3 scripts/bench-linux.py --teams-rs PID --teams-for-linux PID --chrome PID

For a video call, pass just the PID of the client in the meeting. Wait
for the other participant's video to be playing before sampling. Use
only the dedicated accounts described in scripts/callharness/README.md.

Install @hona/strobe or pass --strobe /path/to/strobe. Run on the host so
Strobe can see all three process trees. Keep its recordings private. Only
the resource measurements on stdout are intended for publication.

RAM is proportional set size (PSS) across the process tree. Linux divides
shared resident pages between mappings. Keep Strobe's anonymous memory for
comparison with earlier runs. With --growth, leave all three clients alone
for two hours and sample both counters directly every minute.
"""

from __future__ import annotations

import argparse
import ctypes
import json
from math import isfinite
from pathlib import Path
from statistics import median
import subprocess
import sys
import threading
import time


SECONDS = 30
CLIENTS = ("teams", "teams-for-linux", "chrome")
# Strobe counter, published name, decimal places in the median.
OPTIONAL_COUNTERS = (
    ("cpu.wakes", "switches_per_second", 1),
    ("gpu.process.3d", "gpu_percent", 3),
    ("gpu.vram", "vram_mib", 1),
)


def check_tree(pid: int, name: str, children: dict[int, list[int]]) -> None:
    pending = [pid]
    while pending:
        current = pending.pop()
        try:
            command = Path(f"/proc/{current}/comm").read_text().strip()
        except (FileNotFoundError, ProcessLookupError):
            if current == pid:
                sys.exit(f"Process {pid} exited during measurement.")
            continue
        if current == pid and command != name:
            sys.exit(f"PID {pid} is not {name}. Pass the application's main process ID.")
        if command in {"weston", "Xwayland", "Xvfb", "Xorg"}:
            sys.exit(f"{name} owns {command}. Start the display separately before measuring the client.")
        pending.extend(children.get(current, []))


NVML_SUCCESS = 0
NVML_ERROR_INSUFFICIENT_SIZE = 7
NVML_ERROR_NOT_FOUND = 6
NVML_VALUE_NOT_AVAILABLE = 0xFFFFFFFFFFFFFFFF


class _NvmlProcessInfoV2(ctypes.Structure):
    _fields_ = [
        ("pid", ctypes.c_uint),
        ("usedGpuMemory", ctypes.c_ulonglong),
        ("gpuInstanceId", ctypes.c_uint),
        ("computeInstanceId", ctypes.c_uint),
    ]


class _NvmlProcessUtilSample(ctypes.Structure):
    _fields_ = [
        ("pid", ctypes.c_uint),
        ("timeStamp", ctypes.c_ulonglong),
        ("smUtil", ctypes.c_uint),
        ("memUtil", ctypes.c_uint),
        ("encUtil", ctypes.c_uint),
        ("decUtil", ctypes.c_uint),
    ]


class _NvmlSampler:
    """Fallback per-process GPU 3D % and VRAM sampler via libnvidia-ml.so.1.

    Used only when Strobe omits DRM fdinfo GPU counters (proprietary NVIDIA
    driver). Samples smUtil (3D/shader, excluding video dec/enc engines) over
    the recording window and reads graphics process VRAM at the endpoint.
    """

    def __init__(self, root_pid: int) -> None:
        self.root_pid = root_pid
        self._lib = None
        self._handles: list[ctypes.c_void_p] = []
        self._stop = threading.Event()
        self._thread: threading.Thread | None = None
        self._samples: list[float] = []
        self._vram_mib: float | None = None
        self._last_ts: dict[int, int] = {}
        self._last_record_wall: float = 0.0

    def start(self) -> bool:
        try:
            lib = ctypes.CDLL("libnvidia-ml.so.1")
        except OSError:
            return False
        if lib.nvmlInit_v2() != NVML_SUCCESS:
            return False
        count = ctypes.c_uint(0)
        if lib.nvmlDeviceGetCount_v2(ctypes.byref(count)) != NVML_SUCCESS or count.value == 0:
            lib.nvmlShutdown()
            return False
        handles: list[ctypes.c_void_p] = []
        for idx in range(count.value):
            handle = ctypes.c_void_p()
            if lib.nvmlDeviceGetHandleByIndex_v2(idx, ctypes.byref(handle)) == NVML_SUCCESS:
                handles.append(handle)
        if not handles:
            lib.nvmlShutdown()
            return False
        self._lib = lib
        self._handles = handles
        self._last_ts = {idx: self._prime_ts(handle) for idx, handle in enumerate(handles)}
        self._last_record_wall = time.monotonic()
        self._thread = threading.Thread(target=self._run, daemon=True)
        self._thread.start()
        return True

    def _prime_ts(self, handle: ctypes.c_void_p) -> int:
        fallback = int(time.time() * 1_000_000)
        fn = getattr(self._lib, "nvmlDeviceGetProcessUtilization", None)
        if fn is None:
            return fallback
        count = ctypes.c_uint(128)
        buf = (_NvmlProcessUtilSample * count.value)()
        rc = fn(handle, buf, ctypes.byref(count), ctypes.c_ulonglong(0))
        if rc == NVML_ERROR_INSUFFICIENT_SIZE and count.value > 0:
            buf = (_NvmlProcessUtilSample * count.value)()
            rc = fn(handle, buf, ctypes.byref(count), ctypes.c_ulonglong(0))
        if rc != NVML_SUCCESS or count.value == 0:
            return fallback
        return max(int(buf[i].timeStamp) for i in range(count.value))

    def stop(self) -> dict[str, float]:
        if self._lib is None:
            return {}
        self._stop.set()
        if self._thread is not None:
            self._thread.join(timeout=5.0)
        self._sample_util(final=True)
        vram = self._sample_vram()
        if vram is not None:
            self._vram_mib = vram
        try:
            self._lib.nvmlShutdown()
        except Exception:
            pass
        self._lib = None
        out: dict[str, float] = {}
        if self._samples:
            out["gpu_percent"] = round(sum(self._samples) / len(self._samples), 3)
        if self._vram_mib is not None:
            out["vram_mib"] = round(self._vram_mib, 1)
        return out

    def _run(self) -> None:
        while not self._stop.wait(0.5):
            self._sample_util()

    def _tree_pids(self) -> set[int]:
        children = process_tree()
        seen: set[int] = set()
        pending = [self.root_pid]
        while pending:
            cur = pending.pop()
            if cur in seen:
                continue
            seen.add(cur)
            pending.extend(children.get(cur, []))
        return seen

    def _sample_util(self, final: bool = False) -> None:
        if self._lib is None:
            return
        pids = self._tree_pids()
        fn = getattr(self._lib, "nvmlDeviceGetProcessUtilization", None)
        if fn is None:
            return
        now = time.monotonic()
        any_ts = False
        per_ts_total: dict[int, float] = {}
        all_ts_union: set[int] = set()
        for idx, handle in enumerate(self._handles):
            last_ts = self._last_ts.get(idx, 0)
            count = ctypes.c_uint(128)
            buf = (_NvmlProcessUtilSample * count.value)()
            rc = fn(handle, buf, ctypes.byref(count), ctypes.c_ulonglong(last_ts))
            if rc == NVML_ERROR_INSUFFICIENT_SIZE and count.value > 0:
                buf = (_NvmlProcessUtilSample * count.value)()
                rc = fn(handle, buf, ctypes.byref(count), ctypes.c_ulonglong(last_ts))
            if rc == NVML_ERROR_NOT_FOUND or rc != NVML_SUCCESS:
                continue
            per_ts: dict[int, int] = {}
            max_ts = last_ts
            for i in range(count.value):
                s = buf[i]
                ts = int(s.timeStamp)
                if ts <= last_ts:
                    continue
                if ts > max_ts:
                    max_ts = ts
                all_ts_union.add(ts)
                if s.pid in pids and s.smUtil <= 100:
                    per_ts[ts] = per_ts.get(ts, 0) + int(s.smUtil)
            if max_ts > last_ts:
                self._last_ts[idx] = max_ts
                any_ts = True
            for ts, val in per_ts.items():
                per_ts_total[ts] = min(100.0, per_ts_total.get(ts, 0.0) + min(100, val))
        if any_ts:
            for ts in sorted(all_ts_union):
                self._samples.append(per_ts_total.get(ts, 0.0))
            self._last_record_wall = now
        elif now - self._last_record_wall >= 1.0 or (final and not self._samples):
            ticks = max(1, int(now - self._last_record_wall))
            self._samples.extend([0.0] * ticks)
            self._last_record_wall = now

    def _sample_vram(self) -> float | None:
        if self._lib is None:
            return None
        pids = self._tree_pids()
        fn = (
            getattr(self._lib, "nvmlDeviceGetGraphicsRunningProcesses_v3", None)
            or getattr(self._lib, "nvmlDeviceGetGraphicsRunningProcesses_v2", None)
        )
        if fn is None:
            return None
        total_bytes = 0
        for handle in self._handles:
            count = ctypes.c_uint(64)
            buf = (_NvmlProcessInfoV2 * count.value)()
            rc = fn(handle, ctypes.byref(count), buf)
            if rc == NVML_ERROR_INSUFFICIENT_SIZE and count.value > 0:
                buf = (_NvmlProcessInfoV2 * count.value)()
                rc = fn(handle, ctypes.byref(count), buf)
            if rc != NVML_SUCCESS:
                return None
            for i in range(count.value):
                info = buf[i]
                if info.pid in pids and info.usedGpuMemory != NVML_VALUE_NOT_AVAILABLE:
                    total_bytes += int(info.usedGpuMemory)
        return total_bytes / (1024 * 1024)


def record(strobe: str, pid: int, name: str) -> dict[str, int | float]:
    check_tree(pid, name, process_tree())
    nvml = _NvmlSampler(pid)
    nvml.start()
    try:
        result = json.loads(subprocess.check_output([
            strobe, "record", f"pid:{pid}", "--for", f"{SECONDS}s", "--probes", "timing",
            "--pin", "none", "--power", "keep", "--json",
        ]))
    finally:
        nvml_metrics = nvml.stop()
    if (not result["valid"] or result["timing"] != "clean" or result["process"] != name
            or result["duration_ms"] != SECONDS * 1000):
        sys.exit(f"Invalid recording for {name}. Check 'strobe query {result['id']} summary' before retrying.")
    memory = json.loads(subprocess.check_output([
        strobe, "query", result["id"], "memory", "--by", "process", "--json",
    ]))
    reading = memory["reading"]
    processes = reading["processes"]
    if (reading["unreadable"] or not any(p["pid"] == pid for p in processes)
            or (name != "teams" and len(processes) < 2)):
        sys.exit(f"Incomplete process tree for {name}. Check the main process ID.")
    metrics = result["values"]
    refused = result.get("refused") or {}
    if "cpu.app.total" in refused:
        sys.exit(f"CPU recording incomplete for {name}: {refused['cpu.app.total']}")
    required = [metrics.get("cpu.app.total"), *(p.get("private_working_set") for p in processes)]
    if any(value is None or not isfinite(value) or value < 0 for value in required):
        sys.exit(f"Invalid CPU or memory reading for {name}.")
    sample = {
        "processes": len(processes),
        "pss_bytes": memory_snapshot(pid, name)["pss_bytes"],
        "private_bytes": sum(p["private_working_set"] for p in processes),
        "cpu_percent": metrics["cpu.app.total"],
    }
    # Some drivers expose no per-process DRM fdinfo counters. Fall back to NVML
    # on proprietary NVIDIA drivers; otherwise missing is distinct from idle.
    for key, field, _ in OPTIONAL_COUNTERS:
        if key not in refused and metrics.get(key) is not None and isfinite(metrics[key]) and metrics[key] >= 0:
            sample[field] = metrics[key]
        elif field in nvml_metrics and isfinite(nvml_metrics[field]) and nvml_metrics[field] >= 0:
            sample[field] = nvml_metrics[field]
        else:
            print(f"Strobe could not read {key} for {name}. Omitting this metric.", file=sys.stderr)
    return sample


def process_tree() -> dict[int, list[int]]:
    children: dict[int, list[int]] = {}
    for stat in Path("/proc").glob("[0-9]*/stat"):
        try:
            fields = stat.read_text(errors="replace").rsplit(")", 1)[1].split()
        except (FileNotFoundError, ProcessLookupError):
            continue
        if fields[0] != "Z":
            children.setdefault(int(fields[1]), []).append(int(stat.parent.name))
    return children


def read_memory(pid: int, name: str) -> dict[str, int]:
    children = process_tree()
    check_tree(pid, name, children)
    values = {"pss_bytes": 0, "private_bytes": 0}
    pending = [pid]
    while pending:
        current = pending.pop()
        lines = Path(f"/proc/{current}/smaps_rollup").read_text().splitlines()
        kib = {key: int(value) for key, value, *_ in map(str.split, lines)
               if key in ("Pss:", "Anonymous:")}
        values["pss_bytes"] += kib["Pss:"] * 1024
        values["private_bytes"] += kib["Anonymous:"] * 1024
        pending.extend(children.get(current, []))
    return values


def memory_snapshot(pid: int, name: str) -> dict[str, int]:
    try:
        return read_memory(pid, name)
    except (FileNotFoundError, ProcessLookupError):
        # A short-lived helper may exit mid-snapshot. Recheck the whole tree.
        return read_memory(pid, name)


def growth(pids: dict[str, int]) -> None:
    start = time.monotonic()
    for minute in range(121):
        time.sleep(max(0, start + minute * 60 - time.monotonic()))
        elapsed = time.monotonic() - start
        samples = {name: memory_snapshot(pid, name) for name, pid in pids.items()}
        print(json.dumps({
            "minute": minute,
            "elapsed_seconds": round(elapsed, 3),
            "pss_bytes": {name: row["pss_bytes"] for name, row in samples.items()},
            "private_bytes": {name: row["private_bytes"] for name, row in samples.items()},
        }), flush=True)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--strobe", default="strobe")
    parser.add_argument("--growth", action="store_true")
    parser.add_argument("--teams-rs", type=int)
    parser.add_argument("--teams-for-linux", type=int)
    parser.add_argument("--chrome", type=int)
    args = parser.parse_args()
    supplied = (args.teams_rs, args.teams_for_linux, args.chrome)
    pids = {name: pid for name, pid in zip(CLIENTS, supplied) if pid is not None}
    if not pids:
        parser.error("Pass at least one main process ID.")
    if args.growth:
        growth(pids)
        return
    clients = list(pids)
    samples = {client: [] for client in clients}
    for offset in range(3):
        shift = offset % len(clients)
        for client in clients[shift:] + clients[:shift]:
            row = record(args.strobe, pids[client], client)
            print(f"{client}: {row}", file=sys.stderr, flush=True)
            samples[client].append(row)

    results = {}
    for client, rows in samples.items():
        results[client] = {
            "samples": rows,
            "median_pss_mib": round(median(row["pss_bytes"] for row in rows) / 2**20, 1),
            "median_private_mib": round(median(row["private_bytes"] for row in rows) / 2**20, 1),
            "median_cpu_percent": round(median(row["cpu_percent"] for row in rows), 2),
        }
        for _, metric, digits in OPTIONAL_COUNTERS:
            if all(metric in row for row in rows):
                results[client][f"median_{metric}"] = round(median(row[metric] for row in rows), digits)
    print(json.dumps({"seconds_per_sample": SECONDS, "clients": results}, indent=2))


if __name__ == "__main__":
    main()
