#!/usr/bin/env bash
# Unpack only the installers the build jobs exercised. Never run a downloaded app here.
set -euo pipefail
artifacts=$(realpath "$1")
version=$(python3 -c 'import tomllib; print(tomllib.load(open("ui-rune/Cargo.toml", "rb"))["package"]["version"])')
for target in linux-x64 macos-arm64 macos-x64 windows-x64 web; do
  (cd "$artifacts/teams-$target"; sha256sum --strict -c SHA256SUMS)
done
linux="$artifacts/teams-linux-x64"
tar --zstd -xf "$linux/teams-linux-x64.tar.zst" -C "$linux" teams/bin
for arch in arm64 x64; do
  (cd "$artifacts/teams-macos-$arch"
   bsdtar -xf app.zip Teams.app
   test -x Teams.app/Contents/MacOS/teams)
done
test -s "$artifacts/teams-web/teams-demo.js"
test -s "$artifacts/teams-web/teams-demo.wasm"
mkdir -p "$2"
cp "$artifacts/teams-web/teams-demo.js" "$artifacts/teams-web/teams-demo.wasm" "$2/"
channel="${5:-beta}"
python3 -B scripts/package-prerelease.py \
  --linux "$linux/teams/bin" --appimage "$linux/teams.AppImage" \
  --arm "$artifacts/teams-macos-arm64/Teams-$version-macos-arm64.dmg" \
  --intel "$artifacts/teams-macos-x64/Teams-$version-macos-x86_64.dmg" \
  --windows "$artifacts/teams-windows-x64/Teams-$version-windows-x64-release.zip" \
  --key "$3" --sequence "$4" --channel "$channel" --output "$2/release"
python3 -B scripts/beta.py verify --directory "$2/release" --sequence "$4" --channel "$channel"
