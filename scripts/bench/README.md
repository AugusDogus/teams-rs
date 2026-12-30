# Linux release measurements

Every new Linux candidate runs `scripts/bench-release.py` in Build Teams. It verifies the previous promoted Linux tar archive with the beta public key, then interleaves it with the candidate on the same runner using `scripts/bench-rune.py`. Each interaction must produce the expected UI state. Four rounds of 20 samples follow three warm-ups per round. A slowdown must exceed both a relative and absolute budget on the same statistic twice to fail the build.

| Offline statistic | Relative | Absolute |
| --- | ---: | ---: |
| Interaction median (`short`, `long`, `typing`, `wheel`, `scrolled`) | 20% | 0.5 ms |
| Interaction p95 | 35% | 1 ms |
| Launch median (`launch`) | 20% | 40 ms |
| Launch p95 | 35% | 80 ms |

These checks cover cold-process offline startup to a mounted composer, two chat switches, edits before and after a scroll, and the first wheel frame through Rune's inspector with no network. They include IPC. The signed-in Xwayland measurements run separately.

## Private lab

The operator's user timer checks the first-parent history of the beta feed every ten minutes, starting with v0.1.35. Each sequence must advance by one. The controller verifies the public release, tag, successful publish and deploy jobs, promoted manifest, and both Linux archive signatures. A private SSH job runs the installed, reviewed harness in a unique directory on the GPU host. The lab runs signed packages and receives no code from pull requests. GitHub runners receive no test profiles.

Use only the dedicated accounts and empty test meeting from [the call harness](../callharness/README.md). Keep the private copy of the meeting checksum beside the lab tools. Each window runs inside its own container, with private Weston, Xwayland, audio and D-Bus. Native chat tests are read-only. Only the windowed meeting receiver uses a disposable live profile. No chat message is sent. Recording is off. The other browser supplies a generated pattern and test audio.

The lab is a fixed installation. `remote.sh` checks its kernel, CPU, container image and tool hashes. The chart uses the same client versions and hardware described in [method.json](method.json). Review these together whenever the environment changes. Pin a new lab image only after validating the display, GPU counters and test targets. A changed Teams web UI can invalidate the pixel references. A failed check requires a new series.

Run `TEAMS_BENCH_GCP_PROJECT=... bash scripts/bench/install.sh` (or `TEAMS_BUILD_HOST=...` for a fixed SSH host) from a reviewed checkout to install or update the operator's timer. With `TEAMS_BENCH_GCP_PROJECT`, each run boots an ephemeral Spot `g2-standard-4` NVIDIA L4 VM from the pinned multi-region snapshot across US L4 zones and deletes the VM in `finally` on completion. It uses an independent sparse public checkout and a separate copy of the harness. The account needs authenticated `gcloud` or SSH access to the lab, GitHub CLI and Git access, Vercel project access, Bun and Python 3.11+ with cryptography. The operator's environment contains the private project/host and Vercel project identifiers. No sign-in, GCP project ID or release key belongs in this repository.

## Pre-release Production gate

Before tagging and publishing a new Production (`channel=beta`) release, run the L4 lab against the candidate `Build Teams` run ID so regressions block promotion and the live site chart stays locked to the published version:

```sh
python3 -B ~/.local/share/teams-bench/runner/scripts/bench/controller.py \
  --candidate-run "$BUILD_RUN_ID" --stage-site /path/to/teams
```

The gate downloads `teams-linux-x64` from that verified `Build Teams` push run on `main`, checks its `SHA256SUMS`, benchmarks it on the L4 VM against the currently live signed Production archive, and fails on any native regression or Teams/previous instability. When clean, `--stage-site` writes `site/stories/linux-VERSION.json`, regenerates `site/index.html` and `site/stories/measurements.js`, and runs `bun scripts/bench-site.mjs --check`.

## Results and failures

Run `python3 -B scripts/bench/controller.py --check` to verify the latest promotion without measuring or publishing. Inspect `journalctl --user -u teams-bench.service` for errors. Inspect `~/.local/share/teams-bench/reports/` for numeric samples and review flags. A service failure requests a desktop notification. The local service and the remote job both lock against overlapping runs. Strobe locks its own recordings.

Each complete report compares two adjacent signed packages in the same run. [score.py](score.py) holds separate relative and absolute tolerances for memory, CPU, GPU, VRAM, context switches, interaction latency, scroll gaps and two-hour memory change. Live warm launch (`launch_ms`) is recorded for the cross-client chart comparison, while native startup regressions are gated offline via `offline_ms.launch` so Microsoft Teams server latency does not block releases. Changes within these tolerances can still affect individual users. A median isolated from the other readings, a missing counter or a regression candidate prevents unattended publication. Preserve the samples when investigating a flag. Repeat the same workload under quiet conditions and correct confirmed regressions before releasing another build.

The 60 Hz lab also flags scrolling above 60% of one CPU core (on the 2.2 GHz `g2-standard-4` vCPU) or a 95th percentile gap above 25 ms (one and a half refresh intervals). These ceilings apply even if both signed builds have the same problem. Revisit them if the lab hardware or refresh rate changes.

The chart advances to the newest clean measurement, even if another release ships during the run. The measured release must still be in the promotion history. A newer chart always wins. A completed or flagged run is skipped on subsequent timer ticks. Publication uses a fast-forward push and deploys the tracked site only after rechecking the live version and current site tree. The signed feeds and demo stay untouched. Verify the checked-in chart with `bun scripts/bench-site.mjs --check`. Regenerate it from a reviewed report with `bun scripts/bench-site.mjs VERSION`.
