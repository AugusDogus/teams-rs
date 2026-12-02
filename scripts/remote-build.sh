#!/usr/bin/env bash
# Build on another machine over ssh instead of this one: sync the tree
# there, build in an Arch container (scripts/remote-build.Dockerfile, the
# same package set as an Arch-based desktop, so the binary loads here),
# bring the result back to target/<profile>/. The remote target directory
# persists, so a second build is incremental. Captures, sessions and
# secrets are never synced.
#   scripts/remote-build.sh                  # cargo build --release
#   scripts/remote-build.sh --bin api-probe  # debug build of one binary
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
IMAGE=teams-build
# `scripts/remote-build.sh test <cargo test args>` runs the tests there
# instead (the image has ffprobe for the ones that want it); nothing is
# fetched back.
CMD=build
if [ "${1:-}" = test ]; then CMD=test; shift; fi
ARGS=("$@")
if [ "$CMD" = build ] && [ ${#ARGS[@]} -eq 0 ]; then ARGS=(--release); fi
PROFILE=debug
for a in "${ARGS[@]}"; do [ "$a" = --release ] && PROFILE=release; done

echo "== sync -> $HOST:$DIR"
ssh "$HOST" "mkdir -p '$DIR'"
rsync -az --delete --info=stats0 \
  --exclude /target --exclude 'vendor/*/target' --exclude 'vendor/*/.git' \
  --exclude '*.har' --exclude '*.session' --exclude /.env --exclude /secrets \
  --exclude 'session.json' --exclude '*.pcap' --exclude /.remote-build.env \
  "$ROOT/" "$HOST:$DIR/"

echo "== image"
ssh "$HOST" "cd '$DIR' && docker build -q -t $IMAGE -f scripts/remote-build.Dockerfile scripts >/dev/null && echo built $IMAGE"

echo "== cargo $CMD ${ARGS[*]} (-j $JOBS)"
# Registry, git and the ONNX Runtime download cache persist in volumes.
ssh "$HOST" "docker run --rm -v '$DIR':/work \
  -v teams-cargo-registry:/root/.cargo/registry -v teams-cargo-git:/root/.cargo/git \
  -v teams-build-cache:/root/.cache \
  -e CARGO_BUILD_JOBS=$JOBS $IMAGE sh -c 'set -o pipefail; cargo $CMD ${ARGS[*]} 2>&1 | grep -v \"^\s*Compiling\|^\s*Downloaded\|^\s*Downloading\"'"
# The app's release build has the NVIDIA matting helper built after it, in
# an invocation of its own (its ONNX Runtime bundle carries TensorRT for
# RTX where the app's carries WebGPU, and cargo would unify the two in
# one): without the helper beside it the app mattes on WebGPU, four times
# slower on an NVIDIA card, which is what a build fetched without it did
# from the first remote build until 2026-11-24.
if [ "$CMD" = build ] && [ "${ARGS[*]}" = --release ]; then
  echo "== cargo build --release -p teams-matting-nv"
  ssh "$HOST" "docker run --rm -v '$DIR':/work \
    -v teams-cargo-registry:/root/.cargo/registry -v teams-cargo-git:/root/.cargo/git \
    -v teams-build-cache:/root/.cache \
    -e CARGO_BUILD_JOBS=$JOBS $IMAGE sh -c 'set -o pipefail; cargo build --release -p teams-matting-nv 2>&1 | grep -v \"^\s*Compiling\|^\s*Downloaded\|^\s*Downloading\"'"
fi
# Cargo resolves new dependencies into the lockfile over there; bring it
# back, or the next sync puts the stale one in its place.
rsync -az --info=stats0 "$HOST:$DIR/Cargo.lock" "$ROOT/Cargo.lock"
if [ "$CMD" = test ]; then exit 0; fi

echo "== fetch target/$PROFILE"
mkdir -p "$ROOT/target/$PROFILE"
rsync -az --info=stats0 --include='teams' --include='teams-matting-nv' --include='api-probe' --include='call-probe' --include='video-probe' --include='transcribe-probe' --include='probe' --include='*.so' --exclude='*' \
  "$HOST:$DIR/target/$PROFILE/" "$ROOT/target/$PROFILE/"
ls -l --time-style=+%H:%M "$ROOT/target/$PROFILE/teams" | awk '{print $5, $6, $7}'
