#!/usr/bin/env bash
# Use the two local mise installs from verify-compatibility, never a global CLI.
set -euo pipefail
cd "$(dirname "$0")/.."
script_root=$PWD/scripts
previous=$1 candidate=$2
select_cli() {
  local name=tangi
  if [[ $1 == "$previous" ]]; then name=floe; fi
  cli=$(cd "$HOME" && mise which --tool "http:$name@$1" "$name")
  [[ $("$cli" --version) == "$name $1" ]]
}
select_cli "$previous"
old=$cli
select_cli "$candidate"
node scripts/verify-contracts.mjs "$cli" "$old"

work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cd "$work"
"$old" init app
cd app
bun install --ignore-scripts
cp bun.lock ../original.lock
cat > src/greet.test.fl <<'TANGI'
import { greet } from "./index"
test "greeting" { assert greet("Ada").message == "Hello, Ada!" }
TANGI
cp -R src ../original-src
cp -R src ../candidate-src
node "$script_root/compatibility-copy.mjs" "$work/candidate-src"
for stage in install upgrade; do
  if [[ $stage == install ]]; then
    select_cli "$previous"
  else
    select_cli "$candidate"
    rm -rf dist
    node "$script_root/compatibility-copy.mjs" "$work/app"
    printf '%s\n' 'import { greet } from "#tangi/index"; console.log(greet("Ada").message);' > main.mjs
  fi
  "$cli" test src --filter greeting
  "$cli" build
  if [[ $stage == install ]]; then
    diff -r ../original-src src
  else
    diff -r ../candidate-src src
  fi
  bun run tsc --noEmit
  mkdir "../$stage"
  cp -R package.json main.mjs dist "../$stage/"
done
printf '%s\n' 'export fn invalid(): number { "invalid" }' > src/rejected.tg
if "$cli" build >../rejected.log 2>&1; then
  echo 'The candidate accepted a broken release' >&2
  exit 1
fi
grep -q 'rejected.tg' ../rejected.log
diff -rq dist ../upgrade/dist
cmp bun.lock ../original.lock
cd ..
# Switch back to the saved artifact before attempting to compile any old source.
for stage in install upgrade install; do
  ln -s "$stage" next
  mv -T next live
  expected='Hello, Floe!'
  if [[ $stage == upgrade ]]; then expected='Hello, Ada!'; fi
  for runtime in node bun; do
    actual=$(env -i PATH= "$(command -v "$runtime")" live/main.mjs)
    [[ $actual == "$expected" ]]
    echo "PASS: $runtime $stage without sources, dependencies or compiler: $actual"
  done
done
select_cli "$previous"
cp install/{package.json,main.mjs} app/
cd app
rm -rf src
cp -R ../original-src src
rm -rf dist .floe .tangi node_modules
bun install --frozen-lockfile --ignore-scripts
"$cli" build
diff -rq dist ../install/dist
echo 'PASS: restored compiler pin and lockfile reproduced the original deployment'
