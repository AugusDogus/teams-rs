#!/bin/sh
# Keep the development entry point while Python handles Cargo's JSON output.
set -eu
cd "$(dirname "$0")/.."
exec python3 scripts/bundle-macos.py "$@"
