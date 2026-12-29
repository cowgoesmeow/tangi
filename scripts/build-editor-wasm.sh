#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --locked --release --target wasm32-unknown-unknown -p tangi-wasm
wasm-bindgen --target nodejs --no-typescript --out-dir target/editor-wasm \
  "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/release/tangi_wasm.wasm"
