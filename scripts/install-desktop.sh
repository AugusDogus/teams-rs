#!/bin/bash
# Install the launcher entry + app icon for the current user, so docks,
# alt-tab and the taskbar show the Microsoft Teams icon for our window
# (the compositor maps the window's app_id `teams-client` to
# `teams-client.desktop`, which names the icon).
#
# usage: scripts/install-desktop.sh [path-to-binary]
set -euo pipefail
cd "$(dirname "$0")/.."
BIN=${1:-}
if [ -z "$BIN" ]; then
  for c in target/release/teams target/debug/teams; do
    [ -x "$c" ] && BIN=$(realpath "$c") && break
  done
fi
[ -n "$BIN" ] || { echo "no built binary found; run cargo build --release (or pass the path)"; exit 1; }

APPS=${XDG_DATA_HOME:-$HOME/.local/share}/applications
ICONS=${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor
mkdir -p "$APPS"
sed "s|@EXEC@|$BIN|" assets/branding/teams-client.desktop > "$APPS/teams-client.desktop"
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
command -v xdg-mime >/dev/null && xdg-mime default teams-client.desktop x-scheme-handler/msteams || true
# A stale icon-theme.cache hides the new icon from launchers and the shell
# (a generic icon until something rescans). Regenerate it, and when that
# fails (unrelated broken icons in the theme make the builder bail), drop
# the outdated cache: with none present, lookups scan the directories.
if command -v gtk-update-icon-cache >/dev/null; then
  gtk-update-icon-cache -q -f -t "$ICONS" 2>/dev/null \
    || { [ "$ICONS/icon-theme.cache" -ot "$ICONS" ] && rm -f "$ICONS/icon-theme.cache"; } || true
fi
echo "installed $APPS/teams-client.desktop (Exec=$BIN) and the teams-client icon"
