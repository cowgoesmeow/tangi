#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

# Both pages consume the same web bindings. Never publish a stale compiler
# just because a previous build left assets in the site directory.
target=wasm32-unknown-unknown
cargo build --locked --release --target "$target" -p tangi-wasm
out=$(cargo metadata --locked --no-deps --format-version 1 | bun -e 'console.log((await Bun.stdin.json()).target_directory)')
wasm-bindgen --target web --no-typescript --out-dir playground/pkg "$out/$target/release/tangi_wasm.wasm"
site=docs/site/public/playground/pkg
mkdir -p "$site"
cp playground/pkg/tangi_wasm{.js,_bg.wasm} "$site/"
