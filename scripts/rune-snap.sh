#!/usr/bin/env bash
# Render the rune app headless: one frame to a PNG and its element tree
# beside it (OUT.json), with no window. Arguments after OUT go to
# teams-rune and win over the defaults (1100x760 at scale 1):
#   scripts/rune-snap.sh /tmp/rune/demo.png --scene demo
#   scripts/rune-snap.sh /tmp/rune/s.png --script s.json --at mark:end
# Locally it reads the real cache (read-only) and briefly uses this
# desktop's GPU. `--remote` first renders on the build machine instead, in
# scripts/remote-build.sh's container on lavapipe with its pinned fonts and
# no cache (the place for scenes and goldens), from the binary
# `remote-build.sh --rune` last built there; paths among the arguments are
# then relative to the repo root as that build synced it:
#   scripts/rune-snap.sh --remote /tmp/rune/demo.png --scene demo
# Env: RUNE_PROFILE=release|debug (default release).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PROFILE="${RUNE_PROFILE:-release}"
REMOTE=0
if [ "${1:-}" = --remote ]; then REMOTE=1; shift; fi
if [ $# -lt 1 ]; then
  echo "usage: scripts/rune-snap.sh [--remote] OUT.png [teams-rune args...]" >&2
  exit 2
fi
OUT="$1"
shift
TREE="${OUT%.png}.json"
mkdir -p "$(dirname "$OUT")"
DEFAULTS=(--size 1100x760 --scale 1)

if [ "$REMOTE" = 0 ]; then
  BIN="$ROOT/ui-rune/target/$PROFILE/teams-rune"
  [ -x "$BIN" ] || { echo "rune-snap: no $BIN; build it with scripts/remote-build.sh --rune" >&2; exit 1; }
  # No Wayland or X connection: rune's GPU pick would otherwise ask the
  # user's compositor for its device. TEAMS_NO_PERSIST keeps the shared
  # cache untouched whatever the app grows to do.
  env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET -u DISPLAY TEAMS_OFFLINE=1 TEAMS_NO_PERSIST=1 TEAMS_OBSERVER=1 \
    "$BIN" --snap "$OUT" --tree "$TREE" "${DEFAULTS[@]}" "$@"
else
  [ -f "$ROOT/.remote-build.env" ] && . "$ROOT/.remote-build.env"
  HOST="${TEAMS_BUILD_HOST:-}"
  DIR="${TEAMS_BUILD_DIR:-}"
  if [ -z "$HOST" ] || [ -z "$DIR" ]; then
    echo "rune-snap: set TEAMS_BUILD_HOST and TEAMS_BUILD_DIR (in the environment or .remote-build.env)" >&2
    exit 2
  fi
  IMAGE="teams-build:$(sha256sum "$ROOT/scripts/remote-build.Dockerfile" | cut -c1-12)"
  # Under ui-rune/target, which the build's sync leaves alone.
  SNAPS="ui-rune/target/rune-snap"
  NAME="$(basename "$OUT")"
  QUOTED=""
  if [ $# -gt 0 ]; then QUOTED="$(printf ' %q' "$@")"; fi
  # HOME in the container's own /tmp: no cache to read, nothing written to
  # a volume.
  ssh "$HOST" "mkdir -p '$DIR/$SNAPS' && rm -f '$DIR/$SNAPS/$NAME' '$DIR/$SNAPS/${NAME%.png}.json' \
    && docker run --rm -v '$DIR':/work -e HOME=/tmp -e TEAMS_OFFLINE=1 -e TEAMS_NO_PERSIST=1 -e TEAMS_OBSERVER=1 $IMAGE \
    ui-rune/target/$PROFILE/teams-rune --snap '$SNAPS/$NAME' --tree '$SNAPS/${NAME%.png}.json' ${DEFAULTS[*]}$QUOTED"
  rsync -az "$HOST:$DIR/$SNAPS/$NAME" "$OUT"
  rsync -az "$HOST:$DIR/$SNAPS/${NAME%.png}.json" "$TREE"
fi
[ -s "$OUT" ] && echo "wrote $OUT and $TREE" || { echo "rune-snap: no picture written" >&2; exit 1; }
