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
  for c in target/release/teams-client target/debug/teams-client; do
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
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t "$ICONS" 2>/dev/null || true
echo "installed $APPS/teams-client.desktop (Exec=$BIN) and the teams-client icon"
