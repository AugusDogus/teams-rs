#!/usr/bin/env bash
# Build on another machine over ssh instead of this one: sync the tree
# there, build in an Arch container (scripts/remote-build.Dockerfile, the
# same package set as an Arch-based desktop, so the binary loads here),
# bring the result back to target/<profile>/. The remote target directory
# persists, so a second build is incremental. Captures, sessions and
# secrets are never synced.
#   scripts/remote-build.sh                  # release probes and NVIDIA helper
#   scripts/remote-build.sh --bin api-probe  # debug build of one binary
#   scripts/remote-build.sh --rune           # the rune app (ui-rune/), release
#   scripts/remote-build.sh --rune test      # its tests
#   scripts/remote-build.sh --rune clippy --workspace --all-targets --locked -- -D warnings
#   scripts/remote-build.sh --rune test --no-default-features   # without calls
#   scripts/remote-build.sh --rune update -p ort --precise 2.0.0-rc.13
#                                            # cargo update there; the
#                                            # lockfile comes back
# `--rune` (anywhere among the arguments) builds ui-rune/, a workspace of
# its own, instead of the root one: its target/ is ui-rune/target on both
# sides, and the Cargo.lock cargo writes there comes back with it.
# Where to build is yours to say, in the environment or in
# .remote-build.env at the repo root (git-ignored):
#   TEAMS_BUILD_HOST=user@host      ssh target with docker (required)
#   TEAMS_BUILD_DIR=/path/on/host   where the tree goes (required)
#   TEAMS_BUILD_JOBS=28             cargo jobs (default: all cores there)
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
[ -f "$ROOT/.remote-build.env" ] && . "$ROOT/.remote-build.env"
HOST="${TEAMS_BUILD_HOST:-}"
DIR="${TEAMS_BUILD_DIR:-}"
if [ -z "$HOST" ] || [ -z "$DIR" ]; then
  echo "remote-build: set TEAMS_BUILD_HOST and TEAMS_BUILD_DIR (in the environment or .remote-build.env)" >&2
  exit 2
fi
JOBS="${TEAMS_BUILD_JOBS:-$(ssh "$HOST" nproc)}"
# Named for its Dockerfile, so checkouts with different ones don't retag
# each other's image.
IMAGE="teams-build:$(sha256sum "$ROOT/scripts/remote-build.Dockerfile" | cut -c1-12)"
RUNE=0
ARGS=()
for a in "$@"; do
  if [ "$a" = --rune ]; then RUNE=1; else ARGS+=("$a"); fi
done
set -- "${ARGS[@]}"
# `scripts/remote-build.sh test <cargo test args>` runs the tests there
# instead (the image has ffprobe for the ones that want it); nothing is
# fetched back.
# `update <cargo update args>` changes the lockfile there (it comes back,
# as after any build); nothing is fetched back either.
CMD=build
case "${1:-}" in test|check|clippy|update) CMD="$1"; shift ;; esac
ARGS=("$@")
if [ "$CMD" = build ] && [ ${#ARGS[@]} -eq 0 ]; then ARGS=(--release); fi
PROFILE=debug
for a in "${ARGS[@]}"; do [ "$a" = --release ] && PROFILE=release; done

echo "== sync -> $HOST:$DIR"
ssh "$HOST" "mkdir -p '$DIR'"
rsync -az --delete --info=stats0 \
  --exclude /target --exclude /ui-rune/target --exclude /ui-rune/web/target --exclude /ui-rune/snaps --exclude /vendor --exclude /.git \
  --exclude '*.har' --exclude '*.session' --exclude /.env --exclude /secrets \
  --exclude 'session.json' --exclude '*.pcap' --exclude /.remote-build.env \
  "$ROOT/" "$HOST:$DIR/"

echo "== image"
ssh "$HOST" "cd '$DIR' && docker build -q -t $IMAGE -f scripts/remote-build.Dockerfile scripts >/dev/null && echo built $IMAGE"

CARGO="cargo $CMD"
if [ "$RUNE" = 1 ]; then
  if [ "$CMD" = update ]; then
    CARGO="bash scripts/prepare-anomaly.sh && cargo update"
  else
    CARGO="python3 scripts/rune-linux.py $CMD"
  fi
  CARGO="$CARGO --manifest-path ui-rune/Cargo.toml"
fi
echo "== $CARGO ${ARGS[*]} (-j $JOBS)"
# Registry, git and the ONNX Runtime download cache persist in volumes.
STATUS=0
TEST_ENV=""
if [ "$RUNE" = 1 ] && [ "$CMD" = test ]; then
  TEST_ENV="-e TEAMS_OFFLINE=1 -e TEAMS_NO_PERSIST=1 -e TEAMS_OBSERVER=1"
  for name in TEAMS_TEST_SCENES TEAMS_TEST_SMOKE; do
    if [[ -v "$name" ]]; then TEST_ENV+=" -e $(printf '%q' "$name=${!name}")"; fi
  done
fi
# Cargo's lines without the ones that only say it is busy. (grep fails when
# nothing is left to print, which is no failure of cargo's.)
QUIETLY="2>&1 | { grep -v '^\s*Compiling\|^\s*Downloaded\|^\s*Downloading' || true; }"
# Prune stale incremental caches and superseded per-crate build hashes (>3 days
# old beyond the 4 newest per package) so long-lived remote targets stay bounded.
PRUNE='python3 -c "
import shutil, time
from pathlib import Path
now, age = time.time(), 3 * 86400
for t in (\"target\", \"ui-rune/target\", \"ui-rune/web/target\"):
    root = Path(t)
    if not root.is_dir():
        continue
    for prof in root.iterdir():
        if not prof.is_dir():
            continue
        inc = prof / \"incremental\"
        if inc.is_dir():
            for d in inc.iterdir():
                if d.is_dir() and now - d.stat().st_mtime > age:
                    shutil.rmtree(d, ignore_errors=True)
        bld = prof / \"build\"
        if bld.is_dir():
            for pkg in bld.iterdir():
                if not pkg.is_dir():
                    continue
                hashes = sorted((h for h in pkg.iterdir() if h.is_dir()), key=lambda p: p.stat().st_mtime, reverse=True)
                for h in hashes[4:]:
                    if now - h.stat().st_mtime > age:
                        shutil.rmtree(h, ignore_errors=True)
linux = Path(\"ui-rune/target/linux\")
if linux.is_dir():
    revs = sorted((d for d in linux.iterdir() if d.is_dir() and d.name.startswith(\"rune-\")), key=lambda p: p.stat().st_mtime, reverse=True)
    for d in revs[2:]:
        if now - d.stat().st_mtime > age:
            shutil.rmtree(d, ignore_errors=True)
" 2>/dev/null || true'
INNER="set -o pipefail; $CARGO ${ARGS[*]@Q} $QUIETLY; rc=\$?; if [ \$rc -eq 0 ]; then $PRUNE; fi; exit \$rc"
ssh "$HOST" "docker run --rm -v '$DIR':/work \
  -v teams-cargo-registry:/root/.cargo/registry -v teams-cargo-git:/root/.cargo/git \
  -v teams-build-cache:/root/.cache \
  -e CARGO_BUILD_JOBS=$JOBS $TEST_ENV $IMAGE sh -c ${INNER@Q}" || STATUS=$?
# Build the NVIDIA matting helper separately so Cargo does not unify its
# TensorRT ONNX Runtime features with the app's WebGPU features.
if [ "$STATUS" = 0 ] && [ "$RUNE" = 0 ] && [ "$CMD" = build ] && [ "${ARGS[*]}" = --release ]; then
  echo "== cargo build --release -p teams-matting-nv"
  INNER="set -o pipefail; cargo build --release -p teams-matting-nv $QUIETLY"
  ssh "$HOST" "docker run --rm -v '$DIR':/work \
    -v teams-cargo-registry:/root/.cargo/registry -v teams-cargo-git:/root/.cargo/git \
    -v teams-build-cache:/root/.cache \
    -e CARGO_BUILD_JOBS=$JOBS $IMAGE sh -c ${INNER@Q}" || STATUS=$?
fi
# Cargo resolves new dependencies into the lockfile over there (ui-rune's
# own for --rune); bring it back, failed build or not, or the next sync
# puts the stale one in its place.
if [ "$RUNE" = 1 ]; then
  rsync -az --ignore-missing-args "$HOST:$DIR/ui-rune/Cargo.lock" "$ROOT/ui-rune/Cargo.lock"
else
  rsync -az --info=stats0 "$HOST:$DIR/Cargo.lock" "$ROOT/Cargo.lock"
fi
if [ "$STATUS" != 0 ]; then exit "$STATUS"; fi
if [ "$CMD" != build ]; then exit 0; fi

if [ "$RUNE" = 1 ]; then
  echo "== fetch ui-rune/target/$PROFILE"
  mkdir -p "$ROOT/ui-rune/target/$PROFILE"
  # The shared objects staged beside it come too (Dawn, with `calls`).
  rsync -az --info=stats0 --include='teams' --include='*.so' --exclude='*' \
    "$HOST:$DIR/ui-rune/target/$PROFILE/" "$ROOT/ui-rune/target/$PROFILE/"
  if [ -f "$ROOT/ui-rune/target/$PROFILE/teams" ]; then
    ls -l --time-style=+%H:%M "$ROOT/ui-rune/target/$PROFILE/teams" | awk '{print $5, $6, $7}'
  fi
  exit 0
fi

echo "== fetch target/$PROFILE"
mkdir -p "$ROOT/target/$PROFILE"
# The root workspace produces probes and the standalone NVIDIA helper.
# A targeted build may produce just one of them.
rsync -az --info=stats0 --include='teams-matting-nv' --include='api-probe' --include='calendar-probe' \
  --include='call-probe' --include='camera-probe' --include='reaction-probe' --include='transcribe-probe' --include='video-probe' \
  --include='probe' --include='audio-devices' --include='sendmsg' --include='*.so' --exclude='*' \
  "$HOST:$DIR/target/$PROFILE/" "$ROOT/target/$PROFILE/"
