#!/usr/bin/env bash
# Anomaly Paint borrows the window's Kit until the component is built.
# Keep the upstream revision and the local patch together, outside Cargo's cache.
set -euo pipefail
cd "$(dirname "$0")/.."
rev=766067fa8803830ee56dd3144e38022cc478b396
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
    sed "s/23ebebb2218e56fea9c26bad68ba08919e4ed3ee/$rune/g" "$stage/$file" > "$stage/$file.new"
    mv "$stage/$file.new" "$stage/$file"
done
rm -rf "$stage/.git"
echo "$key" >"$stage/.prepared"
rm -rf "$dest"
mv "$stage" "$dest"
