#!/usr/bin/env bash
# Check fresh generated bodies with the official TypeScript compiler.
# Usage: scripts/typecheck-emitted.sh [path-to-tangi]
set -euo pipefail
export LC_ALL=C
root=$(cd "$(dirname "$0")/.." && pwd)
tangi=${1:-${TANGI:-$root/target/debug/tangi}}
[[ $tangi == /* ]] || tangi="$PWD/$tangi"
tsc="$root/node_modules/.bin/tsc"

fail() { echo "error: $*" >&2; exit 2; }
[[ -x $tangi ]] || fail "no Tangi binary at $tangi"
[[ -x $tsc ]] || fail "missing $tsc; run bun install --frozen-lockfile"
work=$(mktemp -d)
out=''
trap 'rm -rf -- "$work"; if [[ -n $out ]]; then rm -rf -- "$out"; fi' EXIT

for example in store todo-app hono-api stream-chat; do
  app="$root/examples/$example"
  mkdir -p "$app/.tangi"
  out=$(mktemp -d "$app/.tangi/typecheck.XXXXXXXX")
  # A partial build must never look like a successful check.
  find "$app/src" -type f -name '*.tg' > "$work/sources"
  [[ -s $work/sources ]] || fail "no Tangi inputs in $example"
  (cd "$app" && "$tangi" build src/ --out-dir "$out")
  while IFS= read -r source; do
    body="$out/${source#"$app/"}"
    body=${body%.tg}
    if [[ ${source##*/} == *.test.* ]]; then
      [[ ! -e $body.ts && ! -e $body.tsx && ! -e $body.d.tg.ts ]] || fail "test module shipped: $source"
      continue
    fi
    if [[ -s $body.tsx ]]; then body+=.tsx; else body+=.ts; fi
    [[ -s $body ]] || fail "missing emitted body for $source"
    if grep -Eiq '^[[:space:]]*//+([[:space:]]*)@ts-(nocheck|ignore|expect-error)' "$body"; then
      fail "suppressed type checking in $body"
    fi
  done < "$work/sources"
  # Resolve handwritten consumers and module augmentations against this build only.
  bun "$root/scripts/strict-output.ts" "$app" "$out"
  "$tsc" --pretty false -p "$out/tsconfig.json"
  rm -rf -- "$out"
  out=''
done
echo 'PASS: all generated example bodies pass strict TypeScript.'
