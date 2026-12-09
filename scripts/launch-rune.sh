#!/usr/bin/env bash
# Keep the native window, notifications and badge on teams-client.desktop.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
export TEAMS_RUNE_LIVE=1 TEAMS_RUNE_DESKTOP_ID=teams-client
exec "$root/ui-rune/target/release/teams-rune" "$@"
