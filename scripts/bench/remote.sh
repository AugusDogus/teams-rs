#!/bin/bash
# Invoked inside the private, per-run directory by controller.py.
set -euo pipefail
umask 077
export TEAMS_NO_PERSIST=1 TEAMS_OBSERVER=1
export PIN="$PWD/../pinned-meeting.sha256"
for tool in strobe teams-for-linux chrome tools; do ln -s "../$tool" "$tool"; done
sha256sum -c <<'SUMS'
295007db5891e27ff2a0050ef822960d29472dc9beff9235fda3f0c6d1f83847  strobe
e357836ae85a62af3f1c6fcbfaed34d3542b337119ed9d98f8ea060ae14c8636  chrome/chrome
eb65e8c7a05cbbb5504e5c93e402a84a8f86d8ca3044a4a02c670da8cc6909ed  teams-for-linux/teams-for-linux
SUMS
test "$(uname -r)" = 7.0.0-1021-gcp
test "$(nvidia-smi --query-gpu=name,driver_version --format=csv,noheader | head -n1)" = "NVIDIA L4, 580.196.07"
test "$(docker image inspect teams-bench-nvidia:2 --format '{{.Id}}')" = sha256:3d3cee8d45bb3a6d0ebd1b84909139218d3c346821d6ca618791556b6e125c8c
sha256sum --status -c "$PIN"
test -d tools && test -f tools/voice.wav && test -x tools/agent-browser
test -f /var/lib/teams-bench/state/native/coderabbit/config/teams-client/session.json
if [[ ${1:-} = --check ]]; then exit 0; fi
for name in previous current; do
    mkdir "$name"
    tar --no-same-owner -xf "$name.tar.zst" -C "$name" teams/bin
done
exec bash scripts/lab.sh
