#!/bin/bash
# Install the launcher entry + app icon for the current user, so docks,
# alt-tab and the taskbar show the Microsoft Teams icon for our window
# (the compositor maps the window's app_id `teams-client` to
# `teams-client.desktop`, which names the icon).
#
# usage: scripts/install-desktop.sh [--rune] [path-to-binary]
set -euo pipefail
cd "$(dirname "$0")/.."
RUNE=0
if [ "${1:-}" = --rune ]; then
  RUNE=1
  shift
fi
BIN=${1:-}
APP_ID=teams-client
BUILD_HINT="scripts/remote-build.sh --release"
CANDIDATES=(target/release/teams target/debug/teams)
if [ "$RUNE" = 1 ]; then
  APP_ID=teams-rune
  BUILD_HINT="scripts/remote-build.sh --rune --release"
  CANDIDATES=(ui-rune/target/release/teams-rune ui-rune/target/debug/teams-rune)
fi
if [ -z "$BIN" ]; then
  for c in "${CANDIDATES[@]}"; do
    [ -x "$c" ] && BIN=$(realpath "$c") && break
  done
fi
[ -n "$BIN" ] && [ -x "$BIN" ] || { echo "no built binary found; run $BUILD_HINT (or pass the path)"; exit 1; }
BIN=$(realpath "$BIN")
EXEC=$BIN
if [ "$RUNE" = 1 ]; then
  EXEC="env TEAMS_RUNE_LIVE=1 $BIN"
fi

APPS=${XDG_DATA_HOME:-$HOME/.local/share}/applications
ICONS=${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor
mkdir -p "$APPS"
sed -e "s|@EXEC@|$EXEC|" -e "s|^StartupWMClass=.*|StartupWMClass=$APP_ID|" assets/branding/teams-client.desktop > "$APPS/$APP_ID.desktop"
for s in 16 32 48 64 128 256 512; do
  mkdir -p "$ICONS/${s}x${s}/apps"
  cp "assets/branding/icons/$s.png" "$ICONS/${s}x${s}/apps/teams-client.png"
done
mkdir -p "$ICONS/scalable/apps"
cp assets/branding/teams.svg "$ICONS/scalable/apps/teams-client.svg"
command -v update-desktop-database >/dev/null && update-desktop-database "$APPS" || true
# Teams links (`msteams:/l/chat/<id>/0`, a meeting's join link) open in
# this app: a click on one elsewhere starts the binary with the link,
# which hands it to the copy running (src/handoff.rs).
command -v xdg-mime >/dev/null && xdg-mime default "$APP_ID.desktop" x-scheme-handler/msteams || true
# A stale icon-theme.cache hides the new icon from launchers and the shell
# (a generic icon until something rescans). Regenerate it, and when that
# fails (unrelated broken icons in the theme make the builder bail), drop
# the outdated cache: with none present, lookups scan the directories.
if command -v gtk-update-icon-cache >/dev/null; then
  gtk-update-icon-cache -q -f -t "$ICONS" 2>/dev/null \
    || { [ "$ICONS/icon-theme.cache" -ot "$ICONS" ] && rm -f "$ICONS/icon-theme.cache"; } || true
fi
echo "installed $APPS/$APP_ID.desktop (Exec=$EXEC) and the teams-client icon"
