#!/usr/bin/env bash
# Anomaly Paint borrows the window's Kit until the component is built.
# Keep the upstream revision and the local patch together, outside Cargo's cache.
set -euo pipefail
cd "$(dirname "$0")/.."
rev=ee0669a95ad3e6a4afae61934ee1aa3425783f72
patch="$PWD/build/anomaly-rune-ui.patch"
dest=ui-rune/target/anomaly-rune-ui
key="$rev-$(git hash-object "$patch")"
if [[ -f "$dest/.prepared" && $(cat "$dest/.prepared") == "$key" ]]; then exit 0; fi
mkdir -p ui-rune/target
stage=$(mktemp -d ui-rune/target/anomaly.XXXXXXXX)
trap 'rm -rf "$stage"' EXIT
git init -q "$stage"
git -C "$stage" fetch -q --depth=1 https://github.com/anomalyco/anomaly-rune-ui "$rev"
git -C "$stage" -c core.autocrlf=false checkout -q --detach "$rev"
git -C "$stage" apply "$patch"
rm -rf "$stage/.git"
echo "$key" >"$stage/.prepared"
rm -rf "$dest"
mv "$stage" "$dest"
