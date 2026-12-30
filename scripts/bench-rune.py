#!/usr/bin/env python3
"""Time verified offline interactions through Rune's inspector. Includes IPC, excludes display and network."""

import argparse
import json
from pathlib import Path
from statistics import median, quantiles
from time import perf_counter_ns

from rune_inspector import fixture


def exercise(ui):
    def elapsed(start):
        return (perf_counter_ns() - start) / 1_000_000

    def switch(chat, title, newest):
        start = perf_counter_ns()
        ui.input("tap", key=f"c-19:fx-{chat}@thread.v2")
        duration = elapsed(start)
        ui.expect("chat-title", text=title)
        _, y, _, h = ui.expect(f"m-{newest}")["rect"]
        top = ui.expect("transcript")["rect"][1]
        bottom = ui.expect("composer-input")["rect"][1]
        if not (top <= y < y + h <= bottom):
            raise AssertionError(f"{title} did not open with its newest message visible")
        ui.call("clock", advance=0.35)
        return duration

    def type_one():
        ui.input("tap", key="composer-input")
        start = perf_counter_ns()
        ui.input("type", text="x")
        typing = elapsed(start)
        ui.expect("composer-input", text="x")
        ui.input("key", name="Backspace")
        ui.expect("composer-input", text="")
        ui.call("clock", advance=0.35)
        return typing

    short = switch("release-train", "Release train", "1793263080003")
    long = switch("design-review", "Design review", "1793185380031")
    typing = type_one()
    wheel = ui.check_glide()
    scrolled = type_one()
    return dict(short=short, long=long, typing=typing, wheel=wheel, scrolled=scrolled)


def measure_launch(binary):
    with fixture(binary, "chat") as ui:
        ui.expect("composer-input")
        return (perf_counter_ns() - ui.started_ns) / 1_000_000


def measure(binary, count):
    with fixture(binary, "default") as ui:
        for _ in range(3):
            exercise(ui)
        return [exercise(ui) for _ in range(count)]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binaries", nargs="+", type=Path, help="release binaries to interleave")
    parser.add_argument("--rounds", type=int, default=4)
    parser.add_argument("--samples", type=int, default=20, help="samples per interaction per round")
    parser.add_argument("--launch-rounds", type=int, default=5, help="interleaved offline warm launches per binary")
    args = parser.parse_args()
    if args.rounds < 1 or args.samples < 2 or args.launch_rounds < 2:
        parser.error("Use at least one round, two samples and two launch rounds")
    binaries = [path.resolve(strict=True) for path in args.binaries]
    if len(set(binaries)) != len(binaries):
        parser.error("Give each binary only once")
    for path in binaries:
        measure_launch(path)
    launches = {str(path): [] for path in binaries}
    for _ in range(args.launch_rounds):
        for path in binaries:
            launches[str(path)].append(measure_launch(path))
        binaries.reverse()
    runs = {str(path): [] for path in binaries}
    for _ in range(args.rounds):
        for path in binaries:
            runs[str(path)].append(measure(path, args.samples))
        binaries.reverse()
    report = {}
    for path, rounds in runs.items():
        launch_values = launches[path]
        summary = {
            "launch": dict(
                p50=median(launch_values),
                p95=quantiles(launch_values, n=20, method="inclusive")[18],
            )
        }
        for key in rounds[0][0]:
            values = [sample[key] for batch in rounds for sample in batch]
            summary[key] = dict(p50=median(values), p95=quantiles(values, n=20, method="inclusive")[18])
        report[path] = dict(ms=summary, launch_ms=launch_values, rounds_ms=rounds)
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
