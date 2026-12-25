#!/usr/bin/env bash
# The Rune window under tear (github.com/anomalyco/tear): its host
# (ui-rune/examples/tear.rs) built on the build machine and run there by
# the tear command, which picks what a reader does next in seeded orders,
# checks what must hold after every step, and cuts a failure down to its
# shortest run of steps with a token that runs it again.
#   scripts/tear.sh                       # 300 runs of every test
#   scripts/tear.sh --runs 2000           # tear test's own arguments
#   scripts/tear.sh --time 10m --progress
#   scripts/tear.sh --test gif-search --runs 100
#   scripts/tear.sh --test draft-box --replay tpbt1_...
# Negative controls (expected to fail). Replay with the same --bug-name,
# then with --fixed to check the same sequence without the fault.
#   scripts/tear.sh --test draft-box --bug-name clip-box
#   scripts/tear.sh --test draft-box --bug-name drop-picture
#   scripts/tear.sh --test gif-search --bug-name skip-previews
#   scripts/tear.sh --test draft-feed --bug-name forget-etag
#   scripts/tear.sh --no-build ...        # the host as last built
# Exit codes are tear's: 0 pass, 1 a failure found, 2 inconclusive, 3 usage
# or infrastructure. The tear command is installed once into the build
# cache's volume, at the revision ui-rune/Cargo.toml pins tear-host to.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
if [ -f "$ROOT/.remote-build.env" ]; then set -a; . "$ROOT/.remote-build.env"; set +a; fi
HOST="${TEAMS_BUILD_HOST:?set TEAMS_BUILD_HOST (in the environment or .remote-build.env)}"
DIR="${TEAMS_BUILD_DIR:?set TEAMS_BUILD_DIR (in the environment or .remote-build.env)}"
IMAGE="teams-build:$(sha256sum "$ROOT/scripts/remote-build.Dockerfile" | cut -c1-12)"
REV="$(sed -n 's/^tear-host = .*rev = "\([0-9a-f]*\)".*/\1/p' "$ROOT/ui-rune/Cargo.toml")"
[ -n "$REV" ] || { echo "tear.sh: ui-rune/Cargo.toml pins no tear-host revision" >&2; exit 3; }
BUILD=1
ARGS=()
for a in "$@"; do
  if [ "$a" = --no-build ]; then BUILD=0; else ARGS+=("$a"); fi
done
[ ${#ARGS[@]} -gt 0 ] || ARGS=(--runs 300)
if [ "$BUILD" = 1 ]; then
  "$ROOT/scripts/remote-build.sh" --rune --example tear | grep -v '^== fetch\|teams$' >&2
fi
QUOTED="$(printf '%q ' "${ARGS[@]}")"
# The command, once, at the pinned revision (a stamp beside it says which).
INSTALL="test \"\$(cat /root/.cache/tear/rev 2>/dev/null)\" = $REV || { cargo install --locked --git https://github.com/anomalyco/tear --rev $REV tear-cli --root /root/.cache/tear >/tmp/tear-install.log 2>&1 && echo $REV > /root/.cache/tear/rev; } || { tail -20 /tmp/tear-install.log >&2; exit 3; }"
exec ssh "$HOST" "docker run --rm -v '$DIR':/work \
  -v teams-cargo-registry:/root/.cargo/registry -v teams-cargo-git:/root/.cargo/git \
  -v teams-build-cache:/root/.cache -w /work/ui-rune $IMAGE sh -c '$INSTALL; /root/.cache/tear/bin/tear test --host target/debug/examples/tear $QUOTED'"
