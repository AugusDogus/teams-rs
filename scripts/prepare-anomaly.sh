#!/usr/bin/env bash
# Anomaly Paint borrows the window's Kit until the component is built.
# Keep the upstream revision and the local patch together, outside Cargo's cache.
set -euo pipefail
cd "$(dirname "$0")/.."
rev=9406330fe476c33294a066801e361bae9d7164dd
patch="$PWD/build/anomaly-rune-ui.patch"
dest=ui-rune/target/anomaly-rune-ui
rune=$(sed -n 's/^rune = .*rev = "\([0-9a-f]*\)".*/\1/p' ui-rune/Cargo.toml)
[[ "$rune" =~ ^[0-9a-f]{40}$ ]] || exit 1
key="$rev-$rune-$(git hash-object "$patch")"
if [[ -f "$dest/.prepared" && $(cat "$dest/.prepared") == "$key" ]]; then exit 0; fi
mkdir -p ui-rune/target
stage=$(mktemp -d ui-rune/target/anomaly.XXXXXXXX)
trap 'rm -rf "$stage"' EXIT
git init -q "$stage"
git -C "$stage" fetch -q --depth=1 https://github.com/anomalyco/anomaly-rune-ui "$rev"
git -C "$stage" -c core.autocrlf=false checkout -q --detach "$rev"
git -C "$stage" apply "$patch"
# The dependency and its showcase must use the same Rune types as Teams.
for file in Cargo.toml Cargo.lock; do
    sed "s/c7f3cc4ab5a883c19514f3d3515e34ef8b67c110/$rune/g" "$stage/$file" > "$stage/$file.new"
    mv "$stage/$file.new" "$stage/$file"
done
rm -rf "$stage/.git"
echo "$key" >"$stage/.prepared"
rm -rf "$dest"
mv "$stage" "$dest"
