#!/bin/bash
# Install trusted runner code separately from the publication checkout.
set -euo pipefail
umask 077
: "${TEAMS_BUILD_HOST:?Set TEAMS_BUILD_HOST to the prepared private lab}"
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
    printf 'TEAMS_BUILD_HOST=%s\n' "$TEAMS_BUILD_HOST"
    awk '/^ +VERCEL_(ORG|PROJECT)_ID: / {sub(":","",$1); print $1 "=" $2}' .github/workflows/release.yml
} >"$root/lab.env"
python3 -B "$root/runner/scripts/bench/controller.py" --check
cp scripts/bench/teams-bench.{service,timer} "$units/"
systemctl --user daemon-reload
systemctl --user enable --now teams-bench.timer
