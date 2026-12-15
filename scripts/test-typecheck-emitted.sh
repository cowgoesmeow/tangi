#!/usr/bin/env bash
# Exercise the ratchet with the real compiler and tsc, never the tracked counts.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
floe="$root/target/ci/floe"
project=$(mktemp -d)
trap 'rm -rf -- "$project"' EXIT
cd "$project"
mkdir scripts
cp "$root/scripts/typecheck-emitted.sh" scripts/
ln -s "$root/node_modules" node_modules
export TYPECHECK_BASELINE="$project/counts"
for app in store todo-app hono-api; do
  mkdir -p "examples/$app/src"
  echo '{"compilerOptions":{"strict":true,"types":[],"skipLibCheck":true}}' > "examples/$app/tsconfig.json"
  echo 'export let value() -> number = { 1 }' > "examples/$app/src/main.fl"
done

expect_failure() {
  local status=0
  scripts/typecheck-emitted.sh "${@:2}" "$floe" > log 2>&1 || status=$?
  if (( status == 0 )) || ! grep -Fq "$1" log; then
    cat log >&2
    echo "Expected rejection: $1" >&2
    exit 1
  fi
}

# An unused allowance cannot survive the next check, even at zero errors.
echo 'TS2345 1' > counts
expect_failure 'retire reduced allowances'
scripts/typecheck-emitted.sh --update-baseline "$floe"
test ! -s counts
scripts/typecheck-emitted.sh "$floe"

# A new source diagnostic must fail even in update mode.
echo '{"compilerOptions":{"types":[],"skipLibCheck":true,"noUnusedParameters":true}}' > examples/store/tsconfig.json
echo 'export let value(unused: number) -> number = { 1 }' > examples/store/src/main.fl
expect_failure 'TS6133' --update-baseline
test ! -s counts

# A compiler error or configuration error cannot be interpreted as clean TS.
echo 'export let wrong() -> boolean = { 1 == "hello" }' > examples/store/src/main.fl
expect_failure 'E008' --update-baseline
echo 'export let value() -> number = { 1 }' > examples/store/src/main.fl
echo '{"compilerOptions":{"badOption":true}}' > examples/store/tsconfig.json
expect_failure 'TS5023' --update-baseline
test ! -s counts
echo 'PASS: ratchet reductions and build/setup failures'
