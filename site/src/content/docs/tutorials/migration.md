---
title: Migrate one TypeScript boundary
description: Run TypeScript and Floe side by side, retain a strict TypeScript caller and roll back without rebuilding.
---

Move one pure decision, not your whole application. Keep TypeScript responsible for framework code, effects and deployment. This exercise runs the old and new implementations against the same cases before changing the caller.

## Keep the TypeScript implementation

Follow the [pinned installation](/start/), run `floe init migration-demo`, then `cd migration-demo` and `bun install`. Keep the generated package mappings and build script. Put `pricing.fl` in `src/` and keep the original `pricing.ts` at the project root:

```floe title="pricing.fl"
export fn total(price: number, quantity: number): number {
    if quantity > 0 { price * quantity } else { 0 }
}

export fn preserveLabel(value: string | null): Option<string | null> {
    Some(value)
}

export fn optionalLabel(value: string | null): Option<string> {
    Option.fromNullable(value)
}

export fn nullableLabel(value: Option<string>): string | null {
    Option.toNullable(value)
}
```

```ts title="pricing.ts"
export function total(price: number, quantity: number): number {
  return quantity > 0 ? price * quantity : 0;
}

export function preserveLabel(value: string | null): string | null | undefined {
  return value;
}
export function optionalLabel(value: string | null): string | undefined {
  return value ?? undefined;
}
export function nullableLabel(value: string | undefined): string | null {
  return value ?? null;
}
```

The boundary accepts already-validated numbers. Neither a TypeScript signature nor a Floe signature validates incoming JSON; parse and validate requests before calling it.

## Retain a strict TypeScript caller

Create a separate strict configuration so you don't weaken the application's existing checks. Install TypeScript with `bun add --dev --exact typescript@5.9.3` and commit the updated lockfile.

```json title="tsconfig.migration.json"
{
  "compilerOptions": {
    "target": "ES2022",
    "module": "ESNext",
    "moduleResolution": "bundler",
    "strict": true,
    "exactOptionalPropertyTypes": true,
    "noUncheckedIndexedAccess": true,
    "noEmit": true,
    "skipLibCheck": false
  },
  "files": ["main.ts", "pricing.ts", "src/boundary.ts"]
}
```

Keep both implementations reachable from a real TypeScript consumer:

```ts title="main.ts"
import { total as original } from "./pricing";
import { total as migrated, preserveLabel, optionalLabel, nullableLabel } from "#floe/pricing";
import { clearRequired, sendOptional } from "./src/boundary";

const implementations: ReadonlyArray<(price: number, quantity: number) => number> = [
  original,
  migrated,
];
const cases: ReadonlyArray<readonly [number, number, number]> = [
  [12, 3, 36],
  [12, 0, 0],
  [12, -1, 0],
  [0, 3, 0],
];
for (const total of implementations) {
  for (const [price, quantity, expected] of cases) {
    if (total(price, quantity) !== expected) throw new Error("Pricing mismatch");
  }
}
if (clearRequired() !== true || sendOptional() !== false) {
  throw new Error("Property presence changed");
}
if (
  preserveLabel(null) !== null ||
  optionalLabel(null) !== undefined ||
  optionalLabel("") !== "" ||
  nullableLabel(undefined) !== null
) {
  throw new Error("Nullable boundary changed");
}
console.log("Both implementations agree; boundary presence preserved");
```

## Do not confuse omission with undefined

Save the adapter below as `src/boundary.ts`.

At an interop boundary, `note?: string` permits omission. With `exactOptionalPropertyTypes`, it does **not** permit `{ note: undefined }`; explicitly declare `note?: string | undefined` if that is the API's contract. A required `required: undefined` property is different again: the property must exist, even though its value is undefined.

Keep a typed TypeScript wrapper for that last contract instead of constructing a Floe record with `None` and expecting the property to survive optional-field conversion:

```ts title="boundary.ts"
type RequiredClear = { required: undefined };
type OptionalNote = { note?: string };

function receiveClear(value: RequiredClear): boolean {
  return Object.hasOwn(value, "required") && value.required === undefined;
}
function receiveOptional(value: OptionalNote): boolean {
  return Object.hasOwn(value, "note");
}
export function clearRequired(): boolean {
  return receiveClear({ required: undefined });
}
export function sendOptional(): boolean {
  return receiveOptional({});
}
```

This wrapper can also be imported from Floe when moving the calling code later. Do not paper over a missing required field with a cast. Keep separate cases for omitted, undefined and null; preserve `false`, `0` and `""` rather than using a truthiness fallback. `None`/`Option` conversion is not a lossless representation of every JavaScript property-presence contract. A nullable API needs its own explicit conversion, as described in [TypeScript interop](/projects/interop/#returning-null-to-typescript).

### Preserve or collapse null deliberately

The pricing example uses three different contracts for nullable labels.

The first function preserves present null, the second deliberately loses that
distinction, and the third adapts absence to a null-only destination. Neither
conversion recovers lost information. `Some(None)` remains invalid because its
payload erases to undefined. For patch operations use explicit `Settable`:
`Clear` writes null and `Unchanged` means no change. Do not turn every nullable
read into a patch or use truthiness to decide presence.

### Fixed tuples are not records

The 0.29 fix for [#496](https://github.com/cowgoesmeow/privfloe/issues/496) preserves fixed tuples during structural optional-field conversion. Keep tuple positions and length in the boundary type—for example `[number, string]`, not an object with `"0"` and `"1"` fields and not `(number | string)[]`. When importing React hooks, destructure their tuple result with `const (count, setCount) = useState(0)` in Floe. Test both strict TypeScript assignment and runtime `Array.isArray`, length and element values for your actual tuple-containing API. Do not use assertions to hide a tuple-to-object mismatch. This fix requires the matching 0.29 compiler; an installed 0.28 CLI does not acquire it by updating documentation or editor files.

## Run both before switching

```sh
floe check src
bun run build
bunx --no-install tsc -p tsconfig.migration.json
bun main.ts
```

Expected output:

```text
Both implementations agree; boundary presence preserved
```

Build before the TypeScript check so `#floe/pricing` has generated declarations. Do not edit the generated implementation or declarations. Keep the project's generated `imports` mappings: TypeScript resolution settings alone do not teach a runtime how to load `.fl` files.

In the application, switch only the selected boundary import from `./pricing` to `#floe/pricing`. Run the same consumer cases and your existing request/UI tests. Expand one boundary at a time; compare failures as well as successes. The [mixed playground application](https://github.com/cowgoesmeow/privfloe/tree/main/examples/mixed-playground) demonstrates a larger application consuming TypeScript from Floe and Floe from TypeScript. The [cookbook](/tutorials/cookbook/) covers throwing and asynchronous dependencies.

In a checkout of the 0.29 repository with its development dependencies installed and candidate compiler built, run `node examples/mixed-playground/verify.mjs` from the repository root. Set `FLOE_BIN=/absolute/path/to/floe` to select another candidate binary. This checks the TypeScript catalog → Floe checkout → TypeScript receipt chain with strict TypeScript, runs it in Node and verifies rejected boundary cases; it does not deploy anything.

## Roll back the boundary, not the toolchain accidentally

Before switching, retain the previous deployable artifact, package mappings, runtime version and dependency lockfile together. For a source-level rollback, restore the caller's `./pricing` import, run its tests and rebuild with the original pinned compiler. Leave the parallel test in place while investigating the difference.

For an already-deployed regression, redeploy that previous complete artifact first. Rebuilding old source with a newer compiler is not the same rollback. Do not delete the TypeScript implementation until the new boundary has passed your release checks and rollback window. See [version recovery](/start/#upgrade) and the [backend deployment tutorial](/tutorials/backend/#debug-and-deploy).
