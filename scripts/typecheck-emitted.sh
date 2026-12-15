#!/usr/bin/env bash
# Check legacy examples only. New fixtures must pass strict tsc with no allowance.
# Usage: scripts/typecheck-emitted.sh [--update-baseline] [path-to-floe]
set -euo pipefail
export LC_ALL=C
root=$(cd "$(dirname "$0")/.." && pwd)
update=false
if [[ ${1:-} == --update-baseline ]]; then
  update=true
  shift
fi
floe=${1:-${FLOE:-$root/target/debug/floe}}
[[ $floe == /* ]] || floe="$PWD/$floe"
tsc="$root/node_modules/.bin/tsc"
baseline=${TYPECHECK_BASELINE:-$root/scripts/typecheck-emitted-baseline.txt}

fail() { echo "error: $*" >&2; exit 2; }
[[ -x $floe ]] || fail "no Floe binary at $floe"
[[ -x $tsc ]] || fail "missing $tsc; run bun install --frozen-lockfile"
[[ -f $baseline ]] || fail "missing baseline: $baseline"
work=$(mktemp -d)
out=''
trap 'rm -rf -- "$work"; if [[ -n $out ]]; then rm -rf -- "$out"; fi' EXIT

# An all-comment baseline is valid once every diagnostic has been retired.
awk '
  /^[[:space:]]*(#|$)/ { next }
  NF != 2 || $1 !~ /^TS[0-9]+$/ || $2 !~ /^[1-9][0-9]*$/ || seen[$1]++ { exit 1 }
  { print $1, $2 }
' "$baseline" | sort > "$work/allowed" || fail "malformed or duplicate row in $baseline"

: > "$work/diagnostics"
for example in store todo-app hono-api; do
  app="$root/examples/$example"
  mkdir -p "$app/.floe"
  out=$(mktemp -d "$app/.floe/typecheck.XXXXXXXX")
  (cd "$app" && "$floe" build src/ --out-dir "$out" --no-ts-nocheck)
  # A failed or partial build must never look like a reduction in diagnostics.
  find "$app/src" -type f -name '*.fl' > "$work/sources"
  [[ -s $work/sources ]] || fail "no Floe inputs in $example"
  while IFS= read -r source; do
    body="$out/${source#"$app/"}"
    body=${body%.fl}
    [[ -s $body.ts || -s $body.tsx ]] || fail "missing emitted body for $source"
  done < "$work/sources"
  cat > "$out/tsconfig.json" <<'JSON'
{
  "extends": "../../tsconfig.json",
  "include": ["src/**/*.ts", "src/**/*.tsx"]
}
JSON
  status=0
  "$tsc" --pretty false --noEmit -p "$out/tsconfig.json" > "$work/tsc" 2>&1 || status=$?
  # With --noEmit, pinned tsc reports source diagnostics with exit 2.
  # Never count a config error, crash or failed launch as an improvement.
  if (( status != 0 )); then
    if (( status != 2 )) || ! grep -Eq '\.tsx?\([0-9]+,[0-9]+\): error TS[0-9]+:' "$work/tsc"; then
      cat "$work/tsc" >&2
      fail "tsc failed for $example (exit $status)"
    fi
    cat "$work/tsc" >> "$work/diagnostics"
  elif [[ -s $work/tsc ]]; then
    cat "$work/tsc" >&2
    fail "unexpected tsc output for $example"
  fi
  rm -rf -- "$out"
  out=''
done

awk '
  /^[[:space:]]/ { next }
  !/\.tsx?\([0-9]+,[0-9]+\): error TS[0-9]+:/ { print $0 > "/dev/stderr"; exit 1 }
  { sub(/^.*\): error /, ""); sub(/:.*/, ""); counts[$0]++ }
  END { for (code in counts) print code, counts[code] }
' "$work/diagnostics" | sort > "$work/counts" || fail 'unrecognized TypeScript diagnostic'
join -a 1 -a 2 -e 0 -o '0,1.2,2.2' "$work/allowed" "$work/counts" > "$work/report"
awk 'BEGIN { print "code     allowed  actual  delta" }
  { printf "%-8s %7d %7d %+6d\n", $1, $2, $3, $3-$2; allowed += $2; actual += $3 }
  END { printf "total    %7d %7d %+6d\n", allowed, actual, actual-allowed }
' "$work/report"
if awk '$3 > $2 { grew=1 } END { exit !grew }' "$work/report"; then
  cat "$work/diagnostics" >&2
  echo 'FAIL: emitted diagnostics increased; refusing to raise the allowance.' >&2
  exit 1
fi
if cmp -s "$work/allowed" "$work/counts"; then
  echo 'PASS: emitted diagnostics match the baseline.'
elif [[ $update == true ]]; then
  { sed -n '/^#/p' "$baseline"; cat "$work/counts"; } > "$work/lowered"
  cat "$work/lowered" > "$baseline"
  echo "Lowered allowances in $baseline"
else
  echo "FAIL: retire reduced allowances with scripts/typecheck-emitted.sh --update-baseline $floe" >&2
  exit 1
fi
