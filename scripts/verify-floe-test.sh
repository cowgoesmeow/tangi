#!/usr/bin/env bash
# Exercise the candidate against a disposable copy of the current playground.
set -euo pipefail
source_root=$(realpath -e "${1:?pass the floe-test workspace}")
[[ $source_root == "$(realpath -e "$HOME/hobby/floe-test")" ]]
candidate=$(realpath -e "${2:?pass the candidate compiler}")
[[ $("$candidate" --version) == "floe 0.38.0-privfloe.1" ]] || {
  echo 'Pass the Floe 0.38 candidate compiler' >&2
  exit 1
}
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/app" "$work/bin"
# Copy only public project inputs. Do not copy credentials, caches or dependencies.
for file in package.json tsconfig.json bun.lock bun.lockb; do
  if [[ -f $source_root/$file ]]; then cp "$source_root/$file" "$work/app/$file"; fi
done
for dir in packages apps tests; do
  (cd "$source_root" && tar --exclude='.*' --exclude=node_modules --exclude=dist \
    --exclude=coverage --exclude='*.pem' --exclude='*.key' -cf - "$dir") |
    tar -xf - -C "$work/app"
done
ln -s "$candidate" "$work/bin/floe"
export PATH="$work/bin:$PATH"
cd "$work/app"
# Install into the copy: workspace package links must never resolve to the original.
bun install --frozen-lockfile --ignore-scripts
find apps packages -name '*.fl' -not -path '*/node_modules/*' -print0 | sort -z | xargs -0 sha256sum > "$work/sources"
# The real root test script builds all packages, checks TS/Floe contracts, then
# runs checkout's Floe tests and the cross-application integration tests.
bun run test
sha256sum --quiet -c "$work/sources"
echo 'PASS: disposable floe-test source compatibility and integration tests'
