#!/usr/bin/env bash
# Phase 0 semantic fixtures and the independent legacy TypeScript ratchet.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$PWD/node_modules/.bin:$PATH"
export RUSTFLAGS='-D warnings'
export CARGO_TARGET_DIR="$PWD/target"
# The recursive alias reproducer deliberately runs a crashing child process.
ulimit -c 0

verify() {
  node --version
  for tool in tsrs tsc; do
    if [[ ! -x node_modules/.bin/$tool ]]; then
      echo "Missing local $tool. Run bun install --frozen-lockfile first." >&2
      return 2
    fi
    "node_modules/.bin/$tool" --version
  done

  echo 'Fixtures: known_* must reproduce their recorded defects (floe-roadmap/TASKS.md, 01d).'
  # Select each required suite independently: an empty suite cannot be hidden
  # by a successful test from another binary.
  local tests=(cargo nextest run --locked --cargo-profile ci --no-tests fail
               --run-ignored all --retries 0 --status-level pass --no-fail-fast)
  "${tests[@]}" -p floe --test build_interop
  "${tests[@]}" -p floe -E 'not binary(=build_interop)'
  for suite in snapshot_errors parse_runtime npm_exports_resolution; do
    "${tests[@]}" -p floe-core --test "$suite"
  done

  echo 'Legacy examples: compare per-code counts, independently of strict fixtures.'
  cargo build --locked --profile ci -p floe
  scripts/typecheck-emitted.sh "$CARGO_TARGET_DIR/ci/floe"
}

mkdir -p target
log=target/verify.log
echo "Local verification log: $log"
verify 2>&1 | tee "$log"
