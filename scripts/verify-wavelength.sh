#!/usr/bin/env bash
# Opt-in local rehearsal. Pass the prepared consumer workspace and two absolute CLI paths.
set -euo pipefail
source_root=$(realpath -e "${1:?pass the wavelength-floe workspace}")
[[ $source_root == "$HOME/hobby/wavelength-floe" ]]
previous=$(realpath -e "${2:?pass the previous compiler}")
candidate=$(realpath -e "${3:?pass the candidate compiler}")
previous_version=$("$previous" --version)
candidate_version=$("$candidate" --version)
if [[ $previous_version == "$candidate_version" ]]; then
  echo 'Pass distinct previous and candidate versions' >&2
  exit 1
fi
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir -p "$work/bin" "$work/packages" "$work/apps/backend/src/app/presentation"
cd "$work"
# Copy only the packages under test and the backend adapter exercised by their tests.
for name in core testcore; do
  mkdir "packages/$name"
  (cd "$source_root/packages/$name" && tar --exclude=node_modules --exclude=dist --exclude=.floe \
    --exclude='.env*' --exclude=mise.toml -cf - .) | tar -xf - -C "packages/$name"
done
adapter=apps/backend/src/app/presentation/location.ts
cp "$source_root/$adapter" "$adapter"
ln -s "$source_root/node_modules" node_modules
ln -s "$source_root/packages/core/node_modules" packages/core/node_modules
# Resolve @wavelength/core to the staged package, never the existing build in the workspace.
for path in packages/testcore apps/backend; do
  mkdir -p "$path/node_modules/@wavelength"
  ln -s "$work/packages/core" "$path/node_modules/@wavelength/core"
done
ln -s "$source_root/apps/backend/node_modules/@wavelength/contracts" apps/backend/node_modules/@wavelength/contracts
for name in .bin typescript tsrs; do
  ln -s "$source_root/packages/testcore/node_modules/$name" "packages/testcore/node_modules/$name"
done
export PATH="$work/bin:$PATH"
for stage in install upgrade rollback; do
  cli=$previous
  if [[ $stage == upgrade ]]; then cli=$candidate; fi
  ln -sfn "$cli" bin/floe
  echo "$stage: $(floe --version)"
  (
    cd packages/core
    floe check src/floe
    bun run build
    bun run typecheck
    bun run test:unit
    find dist -type f -name '*.d.ts' -print0 | sort -z | xargs -0r sha256sum > "$work/$stage.types"
    test -s "$work/$stage.types"
    for runtime in node bun; do
      "$runtime" --input-type=module -e '
        import { getStateNameFromCode, getStateCodeFromName } from "./dist/tools/states.js";
        if (getStateNameFromCode("ca") !== "California" || getStateNameFromCode(null) !== null ||
            getStateCodeFromName("California") !== "CA" || getStateCodeFromName("") !== null) process.exit(1);'
    done
  )
  (cd packages/testcore && bun run test)
  if [[ $stage == install ]]; then
    cp -R packages/core/src/generated original
  else
    diff -u install.types "$stage.types"
    if [[ $stage == rollback ]]; then diff -r original packages/core/src/generated; fi
  fi
  echo "PASS Wavelength $stage"
done
