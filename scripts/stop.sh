#!/usr/bin/env bash
# Stop the headless session started by scripts/session.sh.
pkill -9 -f "target/debug/teams-client" 2>/dev/null || true
echo "session app stopped (Xvfb left running)"
