#!/usr/bin/env bash
# Opt-in disposable rehearsal. Omit the candidate CLI for a previous-only baseline.
set -euo pipefail
script_root=$(cd "$(dirname "$0")" && pwd)
source_root=$(realpath -e "${1:?pass the wavelength-floe workspace}")
[[ $source_root == "$(realpath -e "$HOME/hobby/wavelength-floe")" ]]
previous=$(realpath -e "${2:?pass the previous compiler}")
[[ $("$previous" --version) == "tangi 0.50.0" ]] || {
  echo 'The control must be the published Tangi 0.50.0 compiler' >&2
  exit 1
}
stages=(install)
candidate=
if [[ -n ${3:-} ]]; then
  candidate=$(realpath -e "$3")
  previous_version=$("$previous" --version)
  candidate_version=$("$candidate" --version)
  if [[ $candidate_version != "tangi 0.51.0" ]]; then
    echo 'Pass the Tangi 0.51.0 candidate for the upgrade rehearsal' >&2
    exit 1
  fi
  stages+=(upgrade mixed rollback)
fi
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir -p "$work/bin" "$work/packages" "$work/apps/backend/src/app/presentation"
cd "$work"
# Copy only the packages under test and the backend adapter exercised by their tests.
for name in core testcore; do
  mkdir "packages/$name"
  (cd "$source_root/packages/$name" && tar --exclude=node_modules --exclude=dist --exclude=.floe --exclude=.tangi \
    --exclude='.env*' --exclude=mise.toml -cf - .) | tar -xf - -C "packages/$name"
done
# Preserve the original language sources separately from generated build outputs.
mkdir "$work/original-sources"
cp -R packages/core/src/tangi "$work/original-sources/core"
cp -R packages/testcore/src "$work/original-sources/testcore"
# Compare the verified three-switch model with the actual staged request adapter.
if [[ -n $candidate ]]; then
  mkdir visibility
  cp "$script_root/../examples/visibility/visibility.tg" visibility/
  cp packages/testcore/src/privacy.tg visibility/
  (
    cd visibility
    "$candidate" verify visibility.tg
    "$candidate" test visibility.tg --seed 73
    "$candidate" build .
    "$candidate" build . --no-optimize --out-dir plain
    bun --eval '
      import assert from "node:assert/strict";
      import { planVisibility } from "./.tangi/privacy.ts";
      import { Visibility, updateVisibility } from "./.tangi/visibility.ts";
      import { Visibility as Plain, updateVisibility as plainUpdate } from "./plain/visibility.ts";
      import { planVisibility as plainPlan } from "./plain/privacy.ts";
      const records = values => values.flatMap(showEmail => values.flatMap(showPhone =>
        values.map(showLocation => ({ showEmail, showPhone, showLocation }))));
      for (const current of records([false, true])) for (const patch of records([undefined, false, true])) {
        const settings = Object.fromEntries(Object.entries(patch).map(([field, value]) =>
          [field, value === undefined ? {} : { org: value }]));
        const response = planVisibility(current, settings, "org", false);
        assert.equal(response.ok, true);
        assert.deepEqual(response.value, updateVisibility(current, patch));
        assert.deepEqual(plainPlan(current, settings, "org", false), response);
        assert.deepEqual(plainUpdate(current, patch), response.value);
        for (const model of [Visibility, Plain]) {
          const before = model(current);
          const delta = model.diff(before, response.value);
          const after = model.patch(before, delta);
          assert.deepEqual(after, response.value);
          assert.equal(model.eq(before, after), before === after);
          assert.equal(model.patch(after, delta), after);
          assert.deepEqual(before, current);
        }
        assert.equal(planVisibility(current, settings, "org", true).ok, patch.showEmail !== false);
      }
      console.log("Wavelength: all 216 visibility pairs agree; volunteer restriction checked separately");'
  )
fi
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
# Compile consumer-only probes against built package exports, not source declarations.
mkdir -p node_modules-probe/@wavelength
ln -s "$work/packages/core" node_modules-probe/@wavelength/core
ln -s "$work/packages/testcore" node_modules-probe/@wavelength/testcore
mkdir consumer
printf '{"type":"module"}\n' > consumer/package.json
ln -s "$work/node_modules-probe" consumer/node_modules
cat > consumer/contracts.ts <<'TS'
import { getStateNameFromCode, getStateCodeFromName, toTitleCase } from '@wavelength/core';
import { greet, type Greeting } from '@wavelength/testcore';
import { compareExperience } from '../internal/experience.js';
type Equal<A, B> = (<T>() => T extends A ? 1 : 2) extends (<T>() => T extends B ? 1 : 2) ? true : false;
type Assert<T extends true> = T;
type Contracts = [
  Assert<Equal<typeof getStateNameFromCode, (code: string | null) => string | null>>,
  Assert<Equal<typeof getStateCodeFromName, (name: string) => string | null>>,
  Assert<Equal<typeof greet, (name: string) => Greeting>>,
  Assert<Equal<Greeting['message'], string>>
];
interface Month { ordinal: number }
interface Experience<T> {
  isCurrent: boolean | null | undefined;
  startYear: number | null | undefined;
  endYear: number | null | undefined;
  startMonth: T;
  endMonth: T;
}
type MonthContract = Assert<Equal<typeof compareExperience<Month>,
  (a: Experience<Month>, b: Experience<Month>, position: boolean,
   compareMonths: (a: Month, b: Month) => number) => number>>;
const experience: Experience<Month> = {
  isCurrent: null, startYear: 2020, endYear: 2021,
  startMonth: { ordinal: 1 }, endMonth: { ordinal: 2 }
};
const order: number = compareExperience(experience, experience, false, (left, right) => {
  type CallbackInput = Assert<Equal<typeof left, Month>>;
  return right.ordinal - left.ordinal;
});
// @ts-expect-error Generic month callback result must remain numeric.
compareExperience(experience, experience, false, (left, right) => 'wrong');
compareExperience(experience, experience, false, (left, right) => {
  // @ts-expect-error Inferred month input has no invented field.
  return left.missing;
});
// @ts-expect-error Explicit numeric month instantiation rejects object months.
compareExperience<number>(experience, experience, false, (left, right) => right - left);
const title: string = toTitleCase('tangi');
const greeting: string = greet(title).message;
// @ts-expect-error State input is not numeric.
getStateNameFromCode(7);
// @ts-expect-error State result remains nullable.
const state: string = getStateNameFromCode('zz');
// @ts-expect-error The unknown overload must not promise a string for numeric input.
const numericTitle: string = toTitleCase(7);
// @ts-expect-error Greeting input is textual.
greet(7);
// @ts-expect-error Greeting output does not leak any.
const message: number = greet('tangi').message;
// @ts-expect-error Greeting has no invented field.
greet('tangi').missing;
TS
cat > consumer/tsconfig.json <<'JSON'
{"compilerOptions":{"strict":true,"exactOptionalPropertyTypes":true,"noUncheckedIndexedAccess":true,"skipLibCheck":true,"target":"ES2022","module":"NodeNext","moduleResolution":"NodeNext","noEmit":true,"types":[]},"files":["contracts.ts"]}
JSON
export PATH="$work/bin:$PATH"
for stage in "${stages[@]}"; do
  cli=$previous
  language=tangi
  if [[ $stage == upgrade || $stage == mixed ]]; then cli=$candidate; fi
  ln -sfn "$cli" "bin/$language"
  echo "$stage: $("$cli" --version)"
  # Never let a successful prior stage's outputs satisfy the next compiler.
  rm -rf internal packages/core/dist packages/core/.floe packages/core/.tangi packages/testcore/dist packages/testcore/.floe packages/testcore/.tangi
  (
    cd packages/core
    "$cli" check "src/$language"
    if [[ $stage == mixed ]]; then
      # Exercise the one-command layout without the hand-maintained file list.
      mv src/generated "$work/legacy"
      "$cli" build "src/$language" --root-dir "src/$language" --emit ts --out-dir src/generated
      for module in "$work"/legacy/*.ts; do
        test -f "src/generated/$(basename "$module")"
      done
      bun run tsdown
    else
      bun run build
    fi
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
  # tsdown publishes the public entry declarations, not the private month helper.
  # Emit its contract separately so consumer probes never resolve the source .ts.
  "$source_root/packages/testcore/node_modules/.bin/tsc" --strict --skipLibCheck \
    --module NodeNext --target ES2022 --declaration --emitDeclarationOnly \
    --outDir internal packages/core/src/generated/experience.ts
  sha256sum internal/experience.d.ts >> "$work/$stage.types"
  # Private structs used in exported signatures acquire non-exported constructor
  # declarations. Compare every other declaration byte for byte.
  for file in packages/core/dist/generated/confirmation.d.ts internal/experience.d.ts; do
    if [[ $stage == install ]]; then
      cp "$file" "$work/$(basename "$file")"
    else
      node --input-type=module - "$file" "$work/$(basename "$file")" <<'JS'
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
const [file, original] = process.argv.slice(2);
const owner = file.endsWith('experience.d.ts') ? 'Experience' : 'Request';
import { createRequire } from 'node:module';
const ts = createRequire(`${process.cwd()}/packages/testcore/package.json`)('typescript');
const text = readFileSync(file, 'utf8');
const source = ts.createSourceFile(file, text, ts.ScriptTarget.Latest);
let remaining = text;
for (const node of [...source.statements].reverse()) {
  if ((ts.isFunctionDeclaration(node) || ts.isModuleDeclaration(node)) &&
      node.name?.text === owner && !node.modifiers?.some(m => m.kind === ts.SyntaxKind.ExportKeyword)) {
    remaining = remaining.slice(0, node.pos) + remaining.slice(node.end);
  }
}
assert.equal(remaining, readFileSync(original, 'utf8'));
JS
    fi
  done
  (cd packages/testcore && bun run test)
  # Resolve the built TypeScript surface explicitly: the package also advertises Tangi source.
  if [[ -n $candidate ]]; then
    (
      cd packages/testcore
      api=(--entry .=dist/index.d.ts)
      if [[ $stage == install ]]; then
        "$previous" api snapshot "${api[@]}" --output "$work/installed.json"
      else
        "$candidate" api check "$work/installed.json" "${api[@]}" --json
        if [[ $stage == rollback ]]; then
          "$candidate" api check "$work/installed.json" "${api[@]}" --rollback --json
        else
          # 0.49 has the Greeting type, but no callable Greeting or Greeting.Input.
          report="$work/$stage.rollback.json"
          if "$candidate" api check "$work/installed.json" "${api[@]}" --rollback --json > "$report"; then
            echo 'Expected the new Greeting constructor to require a coordinated rollback' >&2
            exit 1
          fi
          node --input-type=module - "$report" <<'JS'
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
const report = JSON.parse(readFileSync(process.argv[2], 'utf8'));
assert.equal(report.compatible, false);
assert.deepEqual(report.changes.map(c => [c.direction, c.path, c.export, c.reason]), [
  ['rollback', '.', 'Greeting', 'value is not compatible'],
  ['rollback', '.', 'Greeting', 'namespace is not compatible'],
]);
assert.equal(report.changes[0].after, '<removed>');
assert.match(report.changes[1].before, /type Input =/);
console.log('Rollback requires removing uses of Greeting(input) and Greeting.Input.');
JS
        fi
      fi
    )
  fi
  "$source_root/packages/testcore/node_modules/.bin/tsc" -p consumer/tsconfig.json
  for runtime in node bun; do
    "$runtime" --input-type=module -e '
      import { greet } from "./packages/testcore/dist/index.js";
      import { compareExperience } from "./packages/core/dist/generated/experience.js";
      if (greet("Ada").message !== "Hello, Ada!") process.exit(1);
      const a = { isCurrent: null, startYear: 2020, endYear: 2021,
        startMonth: { ordinal: 1 }, endMonth: { ordinal: 2 } };
      const b = { ...a, endMonth: { ordinal: 3 } };
      if (compareExperience(a, b, false, (left, right) => right.ordinal - left.ordinal) !== 1)
        process.exit(1);'
  done
  find packages/testcore/dist -type f -name '*.d.ts' -print0 | sort -z | xargs -0r sha256sum >> "$work/$stage.types"
  if [[ $stage == install ]]; then
    cp -R packages/core/src/generated original
  else
    if [[ $stage == rollback ]]; then
      diff -u install.types rollback.types
      diff -r original packages/core/src/generated
    else
      stable='packages/testcore/dist/| dist/generated/confirmation\.d\.ts$| internal/experience\.d\.ts$'
      diff -u <(grep -Ev "$stable" install.types) <(grep -Ev "$stable" "$stage.types")
      if [[ $stage == mixed ]]; then
        diff -u <(grep 'packages/testcore/dist/' upgrade.types) <(grep 'packages/testcore/dist/' mixed.types)
      fi
    fi
  fi
  if [[ $stage == mixed ]]; then
    mv packages/core/src/generated "$work/mixed-output"
    mv "$work/legacy" packages/core/src/generated
  fi
  diff -r "$work/original-sources/core" "packages/core/src/$language"
  diff -r "$work/original-sources/testcore" packages/testcore/src
  echo "PASS Wavelength $stage"
done
