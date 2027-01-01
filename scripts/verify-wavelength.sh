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
# Compare the three-switch model with the actual staged request adapter.
if [[ -n $candidate ]]; then
  mkdir visibility
  cp "$script_root/../examples/visibility/visibility.tg" visibility/
  cp packages/testcore/src/privacy.tg visibility/
  (
    cd visibility
    "$candidate" check visibility.tg
    "$candidate" test visibility.tg --seed 73
    "$candidate" verify visibility.tg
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
          const history = model.diff(before, response.value);
          const delta = Object.fromEntries(Object.entries(history).map(([field, change]) => [field, change.after]));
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
cat > "$work/contracts.ts.in" <<'TS'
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
  # 0.50 required trusted imports for native calls. Change only the staged
  # source; rollback must restore the spelling as well as the executable.
  if [[ $stage == upgrade ]]; then
    sed -i 's/^import trusted /import /' packages/testcore/src/index.tg
    cp -R packages/testcore/src "$work/original-sources/upgraded"
  elif [[ $stage == rollback ]]; then
    cp "$work/original-sources/testcore/index.tg" packages/testcore/src/index.tg
  fi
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
  # 0.51 permits omission of Option fields on both records and constructor inputs.
  # Require that exact change and no others, including on the private helper.
  for file in packages/core/dist/generated/{confirmation,search-activity}.d.ts internal/experience.d.ts; do
    if [[ $stage == install ]]; then
      cp "$file" "$work/$(basename "$file")"
    elif [[ $stage == rollback ]]; then
      cmp "$work/$(basename "$file")" "$file"
    else
      sed -E 's/^([[:space:]]*)(active|userId|requestedEmail|isCurrent|startYear|endYear|searchLocation|volunteerRoleId|isBusinessProfile): /\1\2?: /' \
        "$work/$(basename "$file")" | diff -u - \
          <(sed -E 's/^([[:space:]]*)"([[:alnum:]_]+)"(\??: )/\1\2\3/' "$file")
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
        # API checking also resolves the package's source entry. On rollback
        # only the restored compiler understands the restored import syntax.
        "$cli" api check "$work/installed.json" "${api[@]}" --json
        "$cli" api check "$work/installed.json" "${api[@]}" --rollback --json
      fi
    )
  fi
  if [[ $stage == upgrade || $stage == mixed ]]; then
    sed -E '/^interface Experience<T> \{/,/^}/s/^  (isCurrent|startYear|endYear): /  \1?: /' "$work/contracts.ts.in" > consumer/contracts.ts
    cat >> consumer/contracts.ts <<'TS'
const monthsOnly = { startMonth: { ordinal: 1 }, endMonth: { ordinal: 2 } };
compareExperience(monthsOnly, experience, false, (left, right) => left.ordinal - right.ordinal);
TS
  else
    cp "$work/contracts.ts.in" consumer/contracts.ts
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
      stable='packages/testcore/dist/| dist/generated/(confirmation|search-activity)\.d\.ts$| internal/experience\.d\.ts$'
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
  expected=testcore
  if [[ $stage == upgrade || $stage == mixed ]]; then expected=upgraded; fi
  diff -r "$work/original-sources/$expected" packages/testcore/src
  echo "PASS Wavelength $stage"
done
