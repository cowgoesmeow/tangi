#!/usr/bin/env bash
# Check fresh generated bodies with the official TypeScript compiler.
# Usage: scripts/typecheck-emitted.sh [path-to-floe]
set -euo pipefail
export LC_ALL=C
root=$(cd "$(dirname "$0")/.." && pwd)
floe=${1:-${FLOE:-$root/target/debug/floe}}
[[ $floe == /* ]] || floe="$PWD/$floe"
tsc="$root/node_modules/.bin/tsc"

fail() { echo "error: $*" >&2; exit 2; }
[[ -x $floe ]] || fail "no Floe binary at $floe"
[[ -x $tsc ]] || fail "missing $tsc; run bun install --frozen-lockfile"
work=$(mktemp -d)
out=''
trap 'rm -rf -- "$work"; if [[ -n $out ]]; then rm -rf -- "$out"; fi' EXIT

for example in store todo-app hono-api stream-chat; do
  app="$root/examples/$example"
  mkdir -p "$app/.floe"
  out=$(mktemp -d "$app/.floe/typecheck.XXXXXXXX")
  # A partial build must never look like a successful check.
  find "$app/src" -type f -name '*.fl' > "$work/sources"
  [[ -s $work/sources ]] || fail "no Floe inputs in $example"
  (cd "$app" && "$floe" build src/ --out-dir "$out")
  while IFS= read -r source; do
    body="$out/${source#"$app/"}"
    body=${body%.fl}
    if [[ -s $body.tsx ]]; then body+=.tsx; else body+=.ts; fi
    [[ -s $body ]] || fail "missing emitted body for $source"
    if grep -Eq '^[[:space:]]*//[[:space:]]*@ts-nocheck' "$body"; then
      fail "suppressed type checking in $body"
    fi
  done < "$work/sources"
  # Resolve handwritten consumers and module augmentations against this build only.
  cat > "$out/tsconfig.json" <<'JSON'
{
  "extends": "../../tsconfig.json",
  "compilerOptions": { "rootDirs": ["../../src", "src"] },
  "include": ["../../src/**/*.ts", "../../src/**/*.tsx", "src/**/*.ts", "src/**/*.tsx"]
}
JSON
  "$tsc" --pretty false --noEmit --strict --noCheck false -p "$out/tsconfig.json"
  rm -rf -- "$out"
  out=''
done
echo 'PASS: all generated example bodies pass strict TypeScript.'
