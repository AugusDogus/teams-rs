#!/usr/bin/env bash
# Run on the build machine with wasm32-unknown-unknown and wasm-bindgen-cli
# 0.2.129 installed. Pass an output directory to package separately with Bun.
set -euo pipefail
cd "$(dirname "$0")"
../../scripts/prepare-anomaly.sh
export RUSTFLAGS="--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo"
python3 ../../scripts/rune-web.py build --release --target wasm32-unknown-unknown --locked
wasm-bindgen --target web --no-typescript --remove-name-section --out-name demo \
    --out-dir "${1:-target/web}" target/wasm32-unknown-unknown/release/teams_web_demo.wasm
if [ "$#" -eq 0 ]; then bun package.js target/web; fi
