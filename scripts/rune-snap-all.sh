#!/usr/bin/env bash
# Every scene of the rune app as a still, in both appearances, rendered on
# the build machine (scripts/remote-build.sh's container, lavapipe, its
# pinned fonts, no cache, HOME=/tmp, offline, nothing persisted) from the
# release binary `scripts/remote-build.sh --rune --release` last built
# there, and fetched into ui-rune/snaps/LABEL/ (git-ignored):
#   ui-rune/snaps/LABEL/{dark,light}/NAME.png     main window, 1100x760
#   ui-rune/snaps/LABEL/{dark,light}/w-NAME.png   meeting window, 1000x680
# each with NAME.json (the element tree) and NAME.err (its stderr).
#   scripts/rune-snap-all.sh base                 # every scene, dark and light
#   scripts/rune-snap-all.sh base chat palette    # only these scenes
#   scripts/rune-snap-all.sh --prefs ui-rune/tests/fixtures/themes/t3-chat.json t3 chat
#                                                 # drawn under a prefs.json
#   scripts/rune-snap-all.sh --compare base bump  # which stills differ, and where
#   scripts/rune-snap-all.sh --smoke              # quick headless layout checks
#   scripts/rune-snap-all.sh --sweep              # every scene across sizes and scales
#   scripts/rune-snap-all.sh --sweep thread meeting-chat  # only these scenes
# Sweeps test the current sources in Rune's headless runtime. Failures include snapshot arguments.
# `--prefs FILE` (a path in the repo) is the fixtures' prefs.json for every
# scene (TEAMS_SCENE_PREFS), so a theme, imported themes included, can be
# chosen for the whole set; a scene that sets its own palette keeps it.
# `--compare A B` reads two sets already fetched and lists every still that
# differs (pixels changed, the largest channel change and the box they sit
# in) and every still only one set has. Env: RUNE_THEMES (default
# "dark light").
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SNAPS="$ROOT/ui-rune/snaps"

if [ "${1:-}" = --compare ]; then
  [ $# -eq 3 ] || { echo "usage: scripts/rune-snap-all.sh --compare LABEL_A LABEL_B" >&2; exit 2; }
  exec python3 -I - "$SNAPS/$2" "$SNAPS/$3" <<'PY'
import sys
from pathlib import Path
import numpy as np
from PIL import Image
a, b = Path(sys.argv[1]), Path(sys.argv[2])
names = sorted({p.relative_to(a) for p in a.rglob("*.png")} | {p.relative_to(b) for p in b.rglob("*.png")})
same = 0
for n in names:
    pa, pb = a / n, b / n
    if not pa.exists() or not pb.exists():
        print(f"{n}: only in {a.name if pa.exists() else b.name}")
        continue
    ia = np.asarray(Image.open(pa).convert("RGBA"), dtype=np.int16)
    ib = np.asarray(Image.open(pb).convert("RGBA"), dtype=np.int16)
    if ia.shape != ib.shape:
        print(f"{n}: size {ia.shape[1]}x{ia.shape[0]} -> {ib.shape[1]}x{ib.shape[0]}")
        continue
    delta = np.abs(ia - ib).max(axis=2)
    ys, xs = np.nonzero(delta)
    if len(ys) == 0:
        same += 1
        continue
    box = (int(xs.min()), int(ys.min()), int(xs.max()) + 1, int(ys.max()) + 1)
    print(f"{n}: {len(ys)} px differ, at most {int(delta.max())}/255, in {box}")
print(f"{same} of {len(names)} stills identical")
PY
fi

PREFS=""
if [ "${1:-}" = --prefs ]; then
  [ $# -ge 3 ] || { echo "usage: scripts/rune-snap-all.sh --prefs FILE LABEL [SCENE...]" >&2; exit 2; }
  PREFS="$2"
  shift 2
  [ -f "$ROOT/$PREFS" ] || { echo "rune-snap-all: no $PREFS in the repo (the path is the repo's, as the build syncs it)" >&2; exit 2; }
fi
if [ $# -lt 1 ]; then
  echo "usage: scripts/rune-snap-all.sh [--prefs FILE] LABEL [SCENE...] | --compare LABEL_A LABEL_B | --smoke | --sweep [SCENE...]" >&2
  exit 2
fi
LABEL="$1"
shift
ONLY="$*"
THEMES="${RUNE_THEMES:-dark light}"
case "$LABEL" in */* | .* | '') echo "rune-snap-all: LABEL is one plain name" >&2; exit 2 ;; esac
if [ "$LABEL" = --sweep ] || [ "$LABEL" = --smoke ]; then
  [ -z "$PREFS" ] || { echo "rune-snap-all: sweeps use the fixture preferences" >&2; exit 2; }
  case "$THEMES" in
    dark|light) FILTER="layout_tests::$THEMES" ;;
    "dark light"|"light dark") FILTER="layout_tests::" ;;
    *) echo "RUNE_THEMES must contain dark, light or both." >&2; exit 2 ;;
  esac
  EXTRA=()
  unset TEAMS_TEST_SMOKE
  if [ "$LABEL" = --smoke ]; then
    [ $# = 0 ] || { echo "Use --sweep SCENE... to select scenes." >&2; exit 2; }
    ONLY="chat thread suggested-draft gif-picker new-event search forward-list field-menu settings-general video-over meeting-chat meeting-prejoin"
    export TEAMS_TEST_SMOKE=1
    EXTRA=(--skip hidpi)
  fi
  export TEAMS_TEST_SCENES="$ONLY"
  exec "$ROOT/scripts/remote-build.sh" --rune test --workspace --locked --lib "$FILTER" -- --show-output "${EXTRA[@]}"
fi

[ -f "$ROOT/.remote-build.env" ] && . "$ROOT/.remote-build.env"
HOST="${TEAMS_BUILD_HOST:-}"
DIR="${TEAMS_BUILD_DIR:-}"
if [ -z "$HOST" ] || [ -z "$DIR" ]; then
  echo "rune-snap-all: set TEAMS_BUILD_HOST and TEAMS_BUILD_DIR (in the environment or .remote-build.env)" >&2
  exit 2
fi
IMAGE="teams-build:$(sha256sum "$ROOT/scripts/remote-build.Dockerfile" | cut -c1-12)"
ENVS="-e HOME=/tmp -e TEAMS_OFFLINE=1 -e TEAMS_NO_PERSIST=1 -e TEAMS_OBSERVER=1"
# Under ui-rune/target, which the build's sync leaves alone. A prefs file
# goes there too, so a set can be drawn under one the build didn't sync.
OUT="ui-rune/target/rune-snap-all/$LABEL"
if [ -n "$PREFS" ]; then
  ssh "$HOST" "mkdir -p '$DIR/ui-rune/target/rune-snap-all'"
  rsync -az "$ROOT/$PREFS" "$HOST:$DIR/ui-rune/target/rune-snap-all/$LABEL.prefs.json"
  ENVS="$ENVS -e TEAMS_SCENE_PREFS=ui-rune/target/rune-snap-all/$LABEL.prefs.json"
fi

# One container for the whole set: a scene's start is the binary's, not
# docker's. Let the jump scenes land and the compact form measure its
# slot before capturing the menu anchored to that form.
LOOP='
set -u
B=ui-rune/target/release/teams
[ -x "$B" ] || { echo "no $B: build it with scripts/remote-build.sh --rune --release" >&2; exit 1; }
main=$("$B" --list-scenes) || exit 1
meeting=$("$B" --window meeting --list-scenes) || exit 1
[ -n "$main" ] && [ -n "$meeting" ] || { echo "no scenes listed by $B" >&2; exit 1; }
for s in $ONLY; do
  case " $(echo $main $meeting) " in *" $s "*) ;; *) echo "rune-snap-all: no scene $s; nothing was drawn" >&2; exit 1 ;; esac
done
if [ -n "$ONLY" ]; then
  pick() { for s in $1; do case " $ONLY " in *" $s "*) echo "$s" ;; esac; done; }
  main=$(pick "$main"); meeting=$(pick "$meeting")
fi
rm -rf "$OUT"
status=0
for theme in $THEMES; do
  mkdir -p "$OUT/$theme"
  for s in $main; do
    at=""
    case "$s" in showcase-unread|showcase-top|reactions|new-event-times) at="--at 1" ;; esac
    "$B" --snap "$OUT/$theme/$s.png" --tree "$OUT/$theme/$s.json" --size 1100x760 --scale 1 --theme "$theme" --scene "$s" $at 2>"$OUT/$theme/$s.err" \
      || { echo "$theme/$s failed (see $s.err)"; status=3; }
  done
  for s in $meeting; do
    "$B" --window meeting --snap "$OUT/$theme/w-$s.png" --tree "$OUT/$theme/w-$s.json" --size 1000x680 --scale 1 --theme "$theme" --scene "$s" 2>"$OUT/$theme/w-$s.err" \
      || { echo "$theme/w-$s failed (see w-$s.err)"; status=3; }
  done
  echo "$theme: $(ls "$OUT/$theme" | grep -c "\.png$") stills"
done
exit $status
'
STATUS=0
echo "== snapping $LABEL ($THEMES)${PREFS:+ under $PREFS}"
ssh "$HOST" "docker run --rm -v '$DIR':/work -w /work $ENVS -e OUT='$OUT' -e THEMES='$THEMES' -e ONLY='$ONLY' $IMAGE bash -c $(printf '%q' "$LOOP")" || STATUS=$?
# 3 is a scene that did not draw: the rest, and its .err, are still fetched.
case "$STATUS" in 0 | 3) ;; *) exit "$STATUS" ;; esac
mkdir -p "$SNAPS/$LABEL"
rsync -az --delete "$HOST:$DIR/$OUT/" "$SNAPS/$LABEL/"
echo "wrote $SNAPS/$LABEL"
exit "$STATUS"
