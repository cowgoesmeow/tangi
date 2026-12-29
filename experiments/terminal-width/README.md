# Incremental migration: terminal width

This private experiment ports the width calculations of [fast-string-truncated-width 3.0.3](https://github.com/fabiospampinato/fast-string-truncated-width/tree/e9196041e6f9d05ac5ba49a0611b5eb60e8288f0/src), an MIT-licensed TypeScript dependency used by `fast-string-width`. See [LICENSE](LICENSE). It does not replace either installed package.

From the repo root, after `bun install --frozen-lockfile`:

```sh
TANGI="$PWD/target/ci/tangi" bun run verify:migration
```

The check builds a separate copy of the package using its original export map. It checks compatibility in both directions with `tangi api` and strict TypeScript, then compares every result field with the locked release in Node. An unmodified copy of `fast-string-width` resolves the migrated dependency. Set `TANGI_MIGRATION_KEEP=1` to inspect the printed directory. No downloads occur during verification.

## Where the boundary landed

`tangi migrate src --analyze` on the three upstream modules with strict ES2022/bundler resolution validated **0 of 3** automatically. `types.ts` has optional properties; `utils.ts` and `index.ts` have initializers the converter cannot move safely. The original tsconfig also extends `tsex/tsconfig.json`; install the upstream development tools or supply a standalone config before interpreting analysis results.

The manual port keeps the public default export, optional parameters, sticky Unicode regular expressions and scanning loop in TypeScript. `src/width.tg` handles character classification, clipping, ellipsis reservation and result construction. Build the Tangi module first and place its declaration beside the TypeScript caller for NodeNext resolution. The caller must pass UTF-16 offsets, not code point counts. In particular, changing the order in which unmatched runs and recognized blocks are charged changes truncation indices.

The parity corpus covers ANSI, CJK, combining marks, surrogate pairs, malformed input, controls, zero widths, explicit ellipsis widths and the scanner’s 1,000-character block boundary. This checks compatibility, not throughput or a complete automatic conversion.

## 0.13 qualification and rerunning with the final CLI

```sh
# Use the final installed CLI or an absolute path to the release candidate.
TANGI="$(command -v tangi)" bun run experiments/terminal-width/qualify.ts
TANGI="$(command -v tangi)" bun run verify:migration
# Optional private workload: only selected files are copied; all commands run in /tmp.
WAVELENGTH_SOURCE=/path/to/wavelength TANGI="$(command -v tangi)" \
  bun run experiments/terminal-width/qualify.ts
```

The qualification script does not install dependencies, run package lifecycle hooks,
read application secrets, contact services, or invoke VCS. It copies selected core
utilities to a disposable directory before invoking TypeScript, migration analysis
or Node. The source checkout is strictly read-only. Successful runs remove the
fixture unless `TANGI_MIGRATION_KEEP=1`; failures retain it. Private source and
diagnostics stay in that directory, never in this repository. Do not upload retained
consumer fixtures as CI artifacts.
Private migration analysis, TypeScript and Node output is captured in fixture-local
logs on both success and failure. Failures surface only sanitized summaries, never
the subprocess error payload. Synthetic TypeScript/Node failures check that this
boundary retains diagnostic details without attaching them to thrown errors.

The additional published-package check uses the locked `dequal/lite` subpath,
retains a named import alias and migrates an exported callable reference. Both
directions of `tangi api` must pass; a strict NodeNext TypeScript downstream caller
must compile and Node compares equal/unequal arrays and ordering against the
unmodified TypeScript implementation. This is a callable pass-through boundary,
not conversion of dequal's implementation. A direct wrapper calling that foreign
function is **not** automatically ready: Tangi exposes a potentially throwing
foreign call as `Result<boolean, Error>`, incompatible with the original boolean
return. Keep that wrapper in TypeScript rather than discard errors or change its API.

The implementation check additionally migrates three real functions from
[`@thi.ng/math` 5.15.0's `step.ts`](https://github.com/thi-ng/umbrella/blob/e7a21b9d2a188fa04d4c893d8531c40fbc0f4c06/packages/math/src/step.ts):
`smoothStep01`, `smootherStep01` and `expStep`. The attributed
`polynomials.ts` fixture expands the upstream `FnN`/`FnN3` arrow declarations
into explicit function signatures; their polynomial and exponential expressions
are unchanged. This is a manually prepared migration boundary, not a claim that
the original type-alias-heavy package converts unchanged. Unlike the
dequal binding check, the emitted Tangi JavaScript executes those implementations
itself. API checks compare against the **published package's** exported types,
not only the adapted fixture. Strict TypeScript consumes its emitted declarations;
**2,070** Node comparisons check the migrated implementations against the published
JavaScript, including negative inputs, signed zero, subnormals, infinities, NaN,
fractional/negative exponents and a dense `[0,1]` sample.
The pinned dependency is installed with the repository's normal frozen Bun install;
qualification itself remains offline. See `POLYNOMIALS-LICENSE`.

The historical **0/3 upstream modules** number above is not a new whole-package
success claim. The new check extracts the actual published optional option
declarations, with their local `export type { ... }` list. Migration now folds
unaliased local type-only export lists into their structural declarations; the
result preserves omitted properties and passes API checks in both directions.
This enables a smaller safe migration boundary, not the scanner or complete
`types.ts`: its public `Result` name collides with Tangi's builtin. Keep that public
name in a TypeScript facade. Aliased exports, runtime/mixed export lists and
re-exports still fail closed. Regression checks cover aliases, mixed runtime lists,
unknown names, partially unknown lists, value-only symbols exported as types and
invalid aliases.

The representative private utility sample exercises callback-based collection
transforms, overloaded string formatting with non-string identity preservation,
null/undefined-preserving URL handling, and constrained/readonly generic inputs.
Its existing runtime behavior passes independent Node baseline assertions, but
automatic migration analysis correctly exits unsuccessfully. Overloads, callback
mutation/type assertions, distinct null and undefined states, optional chaining,
constraints and readonly inputs still require manual boundaries. Do not count
these baselines as migrated runtime parity. Keep these functions in TypeScript;
extract explicitly typed, total pure helpers into Tangi only after preserving the
facade's declarations and rerunning its consumer tests.
Analysis requires a `NOT READY` diagnostic for each copied file with its expected
construct-specific reason: distinct null/undefined states in the two nullable
utilities, and a foreign/indirect initializer call in the callback utility. A generic
header or unrelated converter failure does not satisfy this check.

For the particular `/home/arslan/hobby/wavelength` input inspected here, no existing
Tangi package was found in its `packages/` tree. This says nothing about separate
projects such as `wavelength-tangi` or their testcore packages. Instead, this
disposable interop check compiles an actual copied collection utility with
strict TypeScript and passes the emitted Tangi polynomial functions through its
callback interface. Node compares that result against the same copied utility
using the published package implementation. This tests real TS-to-Tangi-generated-JS
consumption without copying private implementations into this repository.

Observed on the 0.13 qualification baseline: the script passed the published
subpath migration/API/downstream/runtime checks, extracted terminal option API
checks and private workload baseline/fail-closed analysis. The separate terminal
port check passed **1,458 result comparisons and 54 downstream calls**. These are
bounded compatibility checks, not full Wavelength application validation,
throughput measurements or proof of arbitrary-input equivalence.
