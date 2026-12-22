#!/bin/bash
# Install trusted runner code separately from the publication checkout.
set -euo pipefail
umask 077
if [[ -z ${TEAMS_BENCH_GCP_PROJECT:-} && -z ${TEAMS_BUILD_HOST:-} ]]; then
    echo "Set TEAMS_BENCH_GCP_PROJECT (ephemeral Spot L4 lab) or TEAMS_BUILD_HOST" >&2
    exit 1
fi
root=$HOME/.local/share/teams-bench
units=$HOME/.config/systemd/user
mkdir -p "$root" "$units"
if ! test -d "$root/public/.git"; then
    git clone --filter=blob:none --sparse --single-branch --no-tags --branch main \
        git@github.com:AugusDogus/teams-rs.git "$root/public"
    git -C "$root/public" sparse-checkout set --no-cone '/site/' '/ui-rune/src/updates/beta.pub'
    git -C "$root/public" switch --detach origin/main
fi
mkdir -p "$root/runner/scripts/bench" "$root/runner/ui-rune/src/updates"
cp ui-rune/src/updates/beta.pub "$root/runner/ui-rune/src/updates/"
cp scripts/{bench-*.py,bench-site.mjs,beta.py,rune_inspector.py} "$root/runner/scripts/"
cp scripts/bench/*.{py,sh,json} "$root/runner/scripts/bench/"
mkdir -p "$root/runner/scripts/callharness"
cp scripts/callharness/native-session.sh "$root/runner/scripts/callharness/"
{
    if [[ -n ${TEAMS_BENCH_GCP_PROJECT:-} ]]; then
        printf 'TEAMS_BENCH_GCP_PROJECT=%s\n' "$TEAMS_BENCH_GCP_PROJECT"
        printf 'TEAMS_BENCH_GCP_SNAPSHOT=%s\n' "${TEAMS_BENCH_GCP_SNAPSHOT:-teams-bench-lab-v2}"
        printf 'TEAMS_BENCH_GCP_MACHINE=%s\n' "${TEAMS_BENCH_GCP_MACHINE:-g2-standard-4}"
        printf 'TEAMS_BENCH_GCP_USER=%s\n' "${TEAMS_BENCH_GCP_USER:-$USER}"
        printf 'TEAMS_BENCH_GCP_SSH_KEY=%s\n' "${TEAMS_BENCH_GCP_SSH_KEY:-$HOME/.ssh/google_compute_engine}"
        printf 'TEAMS_BENCH_GCLOUD=%s\n' "${TEAMS_BENCH_GCLOUD:-$HOME/.local/bin/gcloud}"
        if [[ -n ${TEAMS_BENCH_GCP_ZONES:-} ]]; then
            printf 'TEAMS_BENCH_GCP_ZONES=%s\n' "$TEAMS_BENCH_GCP_ZONES"
        fi
    else
        printf 'TEAMS_BUILD_HOST=%s\n' "$TEAMS_BUILD_HOST"
    fi
    awk '/^ +VERCEL_(ORG|PROJECT)_ID: / {sub(":","",$1); print $1 "=" $2}' .github/workflows/release.yml
} >"$root/lab.env"
python3 -B "$root/runner/scripts/bench/controller.py" --check
cp scripts/bench/teams-bench.{service,timer} "$units/"
systemctl --user daemon-reload
if [[ ${TEAMS_BENCH_ENABLE_TIMER:-1} = 1 ]]; then
    systemctl --user enable --now teams-bench.timer
fi
