# Floe stabilization tasks

**Current focus:** Phase 8 complete on `dev`. Private candidate `0.2.0-privfloe.1` verified locally. Promotion to `main`, publication and CI activation are separate decisions.

Use this file for progress, the [backlog](03-backlog.md) for scope, and the [release checklist](04-verification.md) for sign-off. Check a box only when its exit criteria pass. Append the revision and a link to the test run, report or decision beside the completed item. For blocked work, note the blocker and next action instead.

## Roadmap

- [x] **01 · Reproducible baseline and regression harness** — [local gate](#01e--enforce-the-baseline).
- [x] **02 · TSRS session and virtual projects** — [E1/E2 results and recommendation](../experiments/tsrs-interop/results/decision.md).
- [x] **03 · Checker decision** — [ADR-001 approved](../experiments/tsrs-interop/results/ADR-001.md). Floe owns native semantics; TSRS resolves foreign expressions.
- [x] **04 · Supported semantics and ABI** — [specification and fixtures](../docs/spec/semantics.md). Retain erased Option in ABI 1.
- [x] **05 · Resolved typed HIR** — checker-selected identities, calls and boundary plans on the typed program.
- [x] **06 · Semantic lowering** — proved evaluation order, single evaluation, capture and error propagation at runtime.
- [x] **07 · Oxc backend** — opt-in native slice with checked TypeScript, declaration comparison, runtime parity fixtures and mapped stack traces. Legacy remains the default.
- [x] **08 · Foreign interop and module graph** — [native calls and package evidence](#task-08--foreign-interop-and-module-graph). Compatibility remains for unmigrated forms.
- [x] **09 · Bidirectional ABI and deterministic builds** — [prebuilt ESM and consumer verification](#task-09--bidirectional-abi-and-deterministic-builds).
- [x] **10 · Shared project and editor state** — [incremental checks and editor baseline](#task-10--shared-project-and-editor-state).

### Beyond the first ten tasks

- [x] **Phase 6 · Distribution** — [Linux packages and integration gates](#phase-6--distribution).
- [x] **Phase 7 · Personal stable** — both services passed clean builds and rollback. See the [release gates](04-verification.md). This is not a general TypeScript compatibility claim.
- [x] **Phase 8 · Production readiness** — [architecture audit](#task-23--architecture-audit) and [exit criteria](#tasks-2430--exit-criteria).

## Task 01 · Baseline and regression harness

**Goal:** distinguish inherited failures from regressions before changing the checker or emitter. Deliver in three reviewable changes: environment and measurements (01a–b), semantic fixtures (01c–d), then local enforcement (01e). Do not fix compiler semantics or select a new engine in this task.

### 01a · Freeze the inputs

- [x] Record the Linux x86_64 inputs relative to the original fork (`4ed8bcebf69e31cfd26e61e10a063b27213c3cd7`). Use the checkout with Bun and TSRS, not the original toolchain. Record the exact run revision in 01b.
- [x] Pin the tools below. Rust 1.100.1 replaces 1.94.0 before the first measurement; do not compare subsequent results against runs made with the old toolchain.
- [x] Verify frozen dependency installation and the project-local TypeScript binaries. The [archived workflow](../.github/disabled-workflows/ci.yml) is a reference only. Run verification locally; do not enable hosted CI.

From the repository root in a clean checkout, with rustup and mise available:

```bash
rustup toolchain install 1.100.1 --profile minimal --component rustfmt,clippy
mise install node@22.23.5 bun@1.4.5 tree-sitter@0.26.8
export PATH="$(mise where node@22.23.5)/bin:$(mise where bun@1.4.5)/bin:$(mise where tree-sitter@0.26.8):$PATH"
cargo install cargo-nextest --version 0.9.152 --locked
bun install --frozen-lockfile
cargo fetch --locked
export PATH="$PWD/node_modules/.bin:$PATH"
tsc --version
tsrs --version
```

The [workspace](../package.json) uses Bun 1.4.5 for package management and `bun check --no-script` for fast consumer checks. Floe uses TSRS 7.1.0-rc.1 through its CLI and language server. In-process embedding remains an experiment in 02. Official TypeScript 6.0.3 independently checks emitted code.

Only the editor integration suite needs Python and pytest. Its [JSON-RPC client](../tests/lsp/conftest.py) starts `floe lsp`. Before running that suite:

```bash
uv venv --python 3.12.3 .venv
uv pip install --python .venv/bin/python pytest==8.4.2
source .venv/bin/activate
```

| Input | SHA-256 |
|---|---|
| `Cargo.lock` | `8db663a4a187a01a388833514299c0c022dfb844ebd64b23a1e1decb80394e04` |
| `bun.lock` | `0a8a6299df01080a98dd82e4f40ca754a8e20cd141d0f3c5a9717a47d96bf93d` |

**Handoff:** Task 02 can start once these inputs are reproducible. Keep any newer Rust or TypeScript requirement for TSRS isolated from this baseline.

### 01b · Measure the TSRS CLI baseline

Run the following on the pinned checkout. Record exact commands, exit codes, test counts, skips and failures by suite. Keep logs for failures. A missing tool or failed build blocks dependent checks; it is not a passing or empty suite.

| Surface | Run and record |
|---|---|
| Rust and CLI | With CI warning settings, run `cargo fmt -- --check`, `cargo nextest run --cargo-profile ci`, `cargo clippy --profile ci -- -D warnings`, `cargo build --profile ci` and the CI docs check. Use the resulting `target/ci/floe` throughout. |
| Editor | `python3 -m pytest tests/lsp/ --floe-bin=./target/ci/floe -v --tb=short` |
| Grammar | In `editors/tree-sitter-floe`, run `tree-sitter generate`, compare `src/` with the checkout including `parser.c`, then `tree-sitter test`. |
| Examples | For `todo-app`, `store` and `hono-api`, run `fmt --check`, then `check`, then `build src/` from each example directory using the absolute binary path. Run `bun check --no-script` in store and todo-app. |
| Emitted bodies | `./scripts/typecheck-emitted.sh ./target/ci/floe` — the original allowance was 25 diagnostics across six codes. Task 17 replaces the ratchet with a zero-diagnostic gate. |

- [x] Publish [commands, inputs and results](01b-baseline.md) for `e2c96a1f506a`. All 25 gates passed; official `tsc` still reports the 25 inherited diagnostics.
- [x] Repeat `e2c96a1f506a` from a [clean checkout](01b-baseline.md). Identical outcomes, test counts, per-code diagnostics, grammar and production bundles.

### 01c · Extend existing fixtures

Verified at local snapshot `89443daa8597` on top of the 01b baseline. After `bun install --frozen-lockfile`, run:

```bash
cargo nextest run --locked --cargo-profile ci -p floe -p floe-core \
  -E 'package(=floe) | binary(=snapshot_errors) | binary(=parse_runtime) | binary(=npm_exports_resolution)'
```

63 passed, none skipped. The [01a lock hash](#01a--freeze-the-inputs) is historical: 01c pins the existing `dequal@2.0.3` as a direct test dependency (`bun.lock` SHA-256 `9793dd214a5cee29de2fe7bfaf72d9f3b6754d3d614a6b2ce7accf0e594b63b1`).

- [x] [Structured diagnostics](../crates/floe-core/tests/snapshot_errors.rs) assert E022 on the original `impl` block. [Batch builds](../crates/floe-cli/tests/build_ts_nocheck.rs) publish nothing on compilation errors and preserve previous output. [Both stdout paths](../crates/floe-cli/tests/build_stdout_exit.rs) reject checker errors without printing TypeScript.
- [x] [Runtime fixture](../crates/floe-cli/tests/build_interop.rs) compiles unsuppressed output with strict official `tsc` before running Node. It checks both boolean results and exact argument evaluation order. No legacy diagnostic allowance applies.
- [x] The same isolated project imports local `counter.ts` and the locked npm package offline. E008 distinguishes the inferred `number` and `boolean` results; the valid program runs both implementations.

### 01d · Characterize six suspected regressions

Local snapshot `56ed736be13b`, [CLI interop fixtures](../crates/floe-cli/tests/build_interop.rs). After frozen installation, run `cargo nextest run --locked --cargo-profile ci -p floe --test build_interop`. All nine tests passed, none skipped. Six `known_` tests confirm defect signatures, **not correctness**. Replace each signature with its intended assertion when fixed.

Issue index: match [#1497](https://github.com/floeorg/floe/issues/1497), builtin collision [#1534](https://github.com/floeorg/floe/issues/1534), untrusted wrapper [#1517](https://github.com/floeorg/floe/issues/1517), pipe arguments [#1505](https://github.com/floeorg/floe/issues/1505), recursive alias [#1523](https://github.com/floeorg/floe/issues/1523). Track the namespace checker rejection locally as **01d-namespace**; [#1589](https://github.com/floeorg/floe/issues/1589) concerns emission after checking.

- [x] **Match — fixed in Task 06.** `guarded_match_evaluates_its_subject_once` selects `5` and records `[4]` instead of `[4,4,4,4]`.
- [x] **Constructor collision — reproduced for builtins.** `same_named_variants_keep_their_payloads_across_modules` passes: two `Item` variants preserve `(3,5)` and `"hi"`; builtin `Ok(11)` retains the Result layout. `known_user_ok_constructor_is_mistaken_for_builtin_result` rejects `Left.Ok(3,5)` with E001 (`Result<number, unknown>` instead of `Left`).
- [x] **Untrusted wrapper — reproduced.** `known_untrusted_calls_leak_values_throws_and_rejections`: strict `tsc` reports TS2322 twice. Running the isolated JS shows raw `2`, a synchronous throw and a rejected promise instead of Results. Each argument runs once and the trusted control propagates its throw. Task 04 must settle error normalization and the async Result boundary.
- [x] **Namespace call — fixed in 08.** `namespace_member_is_callable`: direct TS and Floe both type `MathBox.double(4)` as `number` and run to `8`.
- [x] **Invalid pipe argument — reproduced.** `known_array_take_accepts_a_string_count`: `Array.take(2)` returns `[1,2]`. Floe accepts `"two"` without a diagnostic and publishes TS, which strict `tsc` rejects with TS2345. Require E001 on the string argument and no output.
- [x] **Recursive alias — reproduced.** `known_recursive_alias_overflows_the_compiler_stack`: `typealias Tree = Array<Tree>` in an identity function aborts with SIGABRT and a stack overflow instead of compiling or reporting a diagnostic. The five-second subprocess limit, unrelated signals and launch failures do not count as reproductions.

### 01e · Enforce the baseline

After [setup](#01a--freeze-the-inputs), run **`bun run verify`** from the root. The [local gate](../scripts/verify.sh) writes `target/verify.log`. It runs the semantic corpus, not the full [01b baseline](01b-baseline.md). Reuse this corpus for the checker comparison in 03.

- [x] Clean replay of snapshot `4c2af7b0` after frozen installation: 70 passed, none skipped (9 interop, 17 other CLI, 32 diagnostics, 7 runtime, 5 npm resolution). Six passes mean the [known signatures](#01d--characterize-six-suspected-regressions) still reproduce. Each suite must select tests.
- [x] Disposable checkout: injecting TS2322 in a strict driver, returning a constant from the counter, and changing the guard trace caused three failures. Simulating a single effect produced `[5,[4]]` and failed the stale signature. Replacing it with the intended assertion and dropping `known_` restored green. No simulation was retained. An empty nextest selection failed.
- [x] The original ratchet matched 25 diagnostics across six codes. Task 17 retired the allowances and [tests the strict gate](../scripts/test-typecheck-emitted.sh) against source, consumer, build and configuration failures.

## Task 02 · TSRS session and virtual projects

Base `030dae86`. [Reproduction and decision](../experiments/tsrs-interop/results/decision.md) · [Compatibility](../experiments/tsrs-interop/results/compatibility.json) · [Measurements](../experiments/tsrs-interop/results/benchmarks.json).

- [x] E1: native TSRS, persistent TSRS and matching official TypeScript agreed on structured queries, errors, snapshot isolation and release.
- [x] E2: virtual TS and generated declarations stayed off disk and out of production output. Local declarations, aliases, package changes and overlays invalidated correctly. Verified UTF-16 to Floe byte spans.
- [x] Measured five cold sessions and 150 warm update/query pairs per TSRS adapter. Use native for Task 03; retain the process adapter for explicit isolation. The checker architecture remains undecided.

## Task 03 · Checker architecture

Base `e4fc300b`. [ADR-001 and reproduction](../experiments/tsrs-interop/results/ADR-001.md) · [Foreign inference](../experiments/tsrs-interop/results/foreign.json) · [Paired cases](../experiments/tsrs-interop/results/comparison.json).

- [x] E3: TSRS and official TypeScript agreed on structured observations and ten negative cases. Both accepted five unsafe patterns; do not infer safety from TS acceptance.
- [x] E4: hybrid passed 15/19 pairs, TS-backed 13/19. TS-backed still invoked native inference on 26/38 sources.
- [x] Approved hybrid ownership, revision and diagnostic contract, explicit engine selection and rollback. No production cutover.

**Handoff:** Task 04 must define the expected semantics independently of either checker. Preserve the failing arithmetic, `Array.take`, generic record and runtime rejection cases as open defects.

## Task 04 · Supported semantics and ABI

Base `b76ef430`. [Contract and commands](../docs/spec/semantics.md) · [values](../crates/floe-cli/tests/build_interop/values.rs) · [effects](../crates/floe-cli/tests/build_interop/effects.rs) · [semantics](../crates/floe-cli/tests/build_interop/semantics.rs).

- [x] Keep erased Option, reject ambiguous payloads, and revisit the decision at the [final release gate](04-verification.md#personal-stable-release-checklist). Require recursive nominal and literal validation. No compiler behavior changed in this task.
- [x] `bun run verify`: 89 passed, zero skipped; legacy emitted diagnostics unchanged at 25. This includes 19 new tests and checks exact current behavior, including defects.
- [x] Ran the target probe separately: **10 passed, 11 failed** across 21 selected contracts. Seven unrelated 01d/control tests excluded. These failures block release:

| Area | Target failures | Handoff |
|---|---|---|
| Checker | 3 | Reject nested and unit Options and wrong `Array.take` counts. |
| Evaluation | 3 | Evaluate guarded subject once, capture partial arguments once and preserve source order before label/hole permutation. |
| Validation | 3 | Check nominal fields and nested data, validate `OneOf` membership, refuse unverifiable function signatures. |
| Boundaries | 2 | Normalize Option absence for equality; wrap untrusted throws and rejections without catching arguments. |

These are not all known compiler defects. Keep the 01d and E4 cases above until each supported behavior passes its intended assertion.

## Task 05 · Resolved typed HIR

Base `d4a42db2`. [Resolution data](../crates/floe-core/src/hir.rs) · [call selection](../crates/floe-core/src/checker/resolution.rs) · [dispatch](../crates/floe-core/src/checker/dispatch.rs).

- [x] Track declaration origins across imports, aliases and local scopes. Keep numeric IDs local to one analysis. Preserve recovery information for editors; reject invalid programs before production emission.
- [x] Use checker decisions for constructor layout, overload and trait dispatch, argument slots, instantiated signatures and foreign call boundaries. Query the existing TSRS projection through the foreign type interface. Synthetic imported defaults still lack local expression IDs.
- [x] Exercise name collisions, label order, default scope, generic rest calls and untrusted throws/rejections. `bun run verify`: 91 passed; emitted diagnostics unchanged at 25. Core and codegen: 1,975 passed. LSP: 297 passed.

Strict probe: **14 passed, 8 failed** across 22 selected contracts. Nested and unit Option annotations are now rejected and untrusted calls satisfy the effects contract. Task 06 starts with the three evaluation failures: guarded subjects, partial captures and argument order. The other release blockers are `Array.take` count checking, Option absence equality and three validation cases from Task 04.

## Task 06 · Semantic lowering

Base `0118e8f2`. [Call plans](../crates/floe-core/src/lowering.rs) · [matches](../crates/floe-core/src/lowering/matches.rs) · [early returns](../crates/floe-core/src/lowering/returns.rs).

- [x] Separate source evaluation from parameter placement. Capture supplied expressions once, keep holes in source order and preserve the selected receiver, trait and foreign boundary.
- [x] Evaluate each match subject once. Keep bindings local to the arm and run guards in order. Preserve source spans and use temporary names outside Floe’s identifier syntax.
- [x] Make `?` return the first `Err` or `None` from the enclosing function without throwing. Keep lazy branches lazy and `collect` failures local. Reject incompatible `?` with E005; the store now maps request and parse errors to `ApiError`.
- [x] Core and codegen: 1,972 passed. LSP: 298 passed. `bun run verify`: 103 passed. Lowered the emitted TypeScript diagnostic allowance from 25 to 10.

Strict probe: **29 passed, 5 failed** across 34 selected contracts. The remaining release blockers are `Array.take` count checking, Option absence equality, and validation of literal membership, nested nominal fields/cycles and function signatures. Task 07 starts with an Oxc vertical slice; compare strict TypeScript, runtime results and source locations against these fixtures.

## Task 07 · Oxc backend

- [x] **E5:** Pin Oxc 0.129.0. Construct TS nodes directly from the typed program and lowering plans. Oxc and Floe both use half-open UTF-8 byte spans; keep the original source for mapping.
- [x] **CLI:** `floe build --backend oxc` works for file, directory, stdout and stdin. No `@ts-nocheck` or implicit fallback. Legacy is still selectable and remains the default.
- [x] **Strict consumers:** `crates/floe-cli/tests/build_interop/oxc.rs` runs official TypeScript and Node. Oxc isolated declarations and TSRS declarations agree for an annotated generic export and tagged union; a negative consumer rejects bad arguments and return assignments. Use explicit export annotations: isolated emission cannot infer arbitrary function bodies.
- [x] **Behavior:** Compare named imports, reserved field names, records, variants, guards and Result propagation against legacy. For primitive Option equality follow the spec: `null` and `undefined` both mean absence, unlike legacy.
- [x] **Mapping:** Compose the inline TS → Floe map with the JS → TS map in the test. Node reports the original `unreachable` at `main.fl:3:5` after non-ASCII input. Standalone `tsc` does not compose input maps.

Not full parity: JSX, runtime validation, traits, guarded foreign calls, partial application, structural equality and branch-local early returns are outside this slice and report E059. Keep legacy until those paths have equivalent tests.

## Task 08 · Foreign interop and module graph

- [x] **Native calls.** Named calls and one-level methods with representable arguments use one in-process TSRS 7.1.0-rc.1 snapshot per module. Check overloads, generics and contextual callback parameters per use. Report TypeScript errors on Floe spans. Unsupported, recursive or unchecked results fail with E059. No retry through another engine.
- [x] **Module graph.** Distinguish Floe sources from foreign modules before querying. Cover inherited paths and base URLs, unsaved relative imports, linked workspaces, reexports, package conditions and `typesVersions`. Leave runtime import specifiers intact. Recheck foreign modules rather than relying on a Floe-only cache fingerprint.
- [x] **Mixed builds.** An imported Floe `identity<T>` now infers `Count(identity(n))` and supports explicit type arguments and aliases. The [CLI fixtures](../crates/floe-cli/tests/build_interop/foreign.rs) compile mixed modules, check strict TypeScript and run the output on Node.
- [x] **Reference corpus.** Compare selected types, call-signature counts, diagnostic codes and UTF-8 ranges with TypeScript 7.1.1-rc. Covers local generics, date-fns, Zod, Hono, React hooks, Node and Bun. Reproduce from the root after the frozen Bun install:

```sh
(cd experiments/tsrs-interop && bun install --frozen-lockfile)
cargo nextest run --locked --cargo-profile ci -p floe-core --test foreign_corpus --run-ignored only
```

**Limits.** The package corpus tests the native query API, not arbitrary Floe programs against each package. Kysely and Drizzle cover selected row fields, Effect a synchronous result, and AI SDK promise and stream members. No general builder-chain, service, streaming or Zustand support is implied. Files with unsupported bindings, JSX callbacks, or unrepresentable argument expressions still select the compatibility resolver before querying. Project-wide snapshot reuse belongs to Task 10.

## Task 09 · Bidirectional ABI and deterministic builds

- [x] **Foreign values.** Use the instantiated foreign call signature for directional conversion. Keep sync throws, immediate async throws and rejections inside the single invocation boundary.
- [x] **Public API.** The TypeScript implementation is the declaration input. Use pinned native TSRS for legacy `.d.fl.ts` and deployment `.d.ts`, not the legacy handwritten declaration printer. The opt-in Oxc TS slice keeps its independently checked isolated declarations.
- [x] **Build.** `floe build src --emit ts` is the default. `--emit js` checks the mixed graph and writes ESM, declarations and maps with runtime `.js` paths. Legacy maps retain item origins; Oxc retains expression positions. No `@ts-nocheck`.
- [x] **Publication.** Stage files before replacing them, roll back failed installs and publish the ownership manifest last. Directory builds prune deleted modules while protecting unrelated files. Use a fresh output directory when migrating from untracked output.
- [x] **Consumer.** [Mixed project](../crates/floe-cli/tests/build_interop/consumer.rs): official strict TypeScript checks both the bundler graph and an independent NodeNext consumer. Delete sources before running prebuilt JS on Node and Bun.

The manifest is a commit marker, not a filesystem-wide atomic snapshot for concurrent readers. Check the command status before consuming output. Deploy as an ESM package; runtime package imports stay external.

## Task 10 · Shared project and editor state

- [x] [ADR-002](../experiments/tsrs-interop/results/ADR-002.md): keep an explicit dependency graph and update TSRS snapshots within one filesystem revision.
- [x] [Clean comparisons](../crates/floe-core/tests/project_state.rs): share package analysis, re-resolve edited imports against open buffers and reject unproven disk-cache hits.
- [x] [Watch](../crates/floe-cli/tests/watch.rs): rebuild the selected scope and prune deleted outputs. [Editor](../tests/lsp/test_project_state.py): republish dependent diagnostics on edits, close and filesystem notifications.
- [x] UTF-16 locations and live imported definitions. Disable LSP formatting until comments round-trip.

Task 10 landed on `dev` at `0b3ab91a`.

## Phase 6 · Distribution

Local gate: `bun install --frozen-lockfile`, then `bun run dist:verify`. No registry publication or release promotion.

- [x] **11 · Linux CLI.** [Pack](../scripts/pack-linux.ts) the locked Linux x86-64 glibc release with license texts and dependency notices. Compare `dist/linux-x64/SHA256SUMS` across repeated packs on the same host.
- [x] **12 · Packaged consumers.** [Install local tarballs](../scripts/verify-distribution.ts), check CLI discovery and matching versions, compare clean output manifests, remove the producer and run the library under Node, Bun and strict TypeScript.
- [x] **13 · Bun.** [Runtime and bundle tests](../integrations/bun-plugin/smoke.ts) cover dependency edits, native sibling precedence and failure recovery. In runtime JS/TS, use explicit `.fl` imports. Bun 1.4.5 bypasses plugin resolution for extensionless relative requests.
- [x] **14 · Vite 8.** [Dev and production smoke](../integrations/vite-plugin/smoke.ts) exercises a non-cwd root, mixed modules, maps, HMR, automatic JSX and diagnostics. Bundlers share `build --module-json` and do not read stale output mirrors.
- [x] **15 · Binding decision.** Retain asynchronous CLI calls. On Linux x64 (Bun 1.4.5, stripped release, two warmups then ten sequential execFile calls), median `--version` took 1.30 ms, `build --module-json` took 1.75 ms importing a Floe increment function and 21.57 ms importing its TypeScript equivalent. Startup is a large share of a tiny Floe-only request but small in absolute terms. Revisit persistent sessions if real project edit latency warrants native ABI, cancellation and snapshot lifecycle work.

## Phase 7 · Personal stable

- [x] **16 · Semantic conformance.** Base `f1927c18`. [CLI contracts](../crates/floe-cli/tests/build_interop.rs) require a diagnostic instead of a recursive alias crash, reject invalid pipe arguments at their source, compare Option absence consistently and [validate nested records and literals](../crates/floe-cli/tests/build_interop/semantics.rs). Unsupported validators must fail before emission. `bun run verify`: 128 passed without a separate target mode. 1,019 focused core and snapshot tests and 310 LSP tests passed. All three examples built. Store list and detail responses now construct tagged IDs from numbers; verified live navigation and two distinct cart entries. The emitted TypeScript baseline fell from 10 to 8.
- [x] **17 · Generated TypeScript.** Base `cd95b1e2`. The [strict gate](../scripts/typecheck-emitted.sh) now checks fresh output and handwritten consumers together. All three examples pass with zero diagnostics, down from eight in generated bodies. Removed the allowance file and update mode. Preserved literal tags, inferred trait factory methods, validated unknown boundary errors, fixed `parse<T>(value)` formatting and used registered product routes. `bun run verify`: 129 passed. 1,159 focused core and snapshot tests and 311 LSP tests passed. Both React apps passed Bun checks and Vite builds; verified product navigation and the error fallback in Chrome.
- [x] **18 · Compiler robustness.** Base `9a9615de`. [Bounded mutation and depth tests](../crates/floe-core/tests/robustness.rs) cover malformed UTF-8 escapes, Unicode names, recursive aliases, nested generics, patterns, templates and composed operator chains. [Local gates](04-verification.md#performance-and-robustness): 133 verification tests, 608 focused compiler tests and 313 LSP tests passed. Three examples built with zero strict TS errors. Eight pre-existing Clippy errors remain outside the changed functions.

### Task 18 · Paired measurements

Linux x86-64, Intel Core Ultra 9 285H, CPU 3, Rust 1.100.1 `ci` profile, Bun 1.4.5. An initial unpinned run varied by more than 20% on short requests. The pinned run with more native samples passed all six median comparisons. Times in ms except where noted.

| Metric | Samples per binary | Base p50 | Candidate p50 | Base p95 | Candidate p95 |
|---|---:|---:|---:|---:|---:|
| Cold module build | 30 | 3.462 | 3.848 | 6.133 | 6.134 |
| Warm edit | 180 | 0.613 | 0.608 | 0.851 | 0.836 |
| Foreign edit | 30 | 156.741 | 156.821 | 158.380 | 158.556 |
| Hover | 210 | 0.161 | 0.162 | 0.397 | 0.394 |
| LSP peak RSS (KiB) | 6 | 72,308 | 72,432 | 72,412 | 72,760 |
| Emitted runtime, 250k calls | 36 | 0.639 | 0.636 | 0.956 | 0.950 |

### Task 19 · Developer experience

- [x] **19 · Developer experience.** Base `fcf492e4`. [Formatter regressions](../crates/floe-core/src/formatter/tests.rs) cover #1570–1575, including comment placement, stable fixture formatting, test and collect bodies, assertions and object literals. Editor formatting requires stable, token-preserving output except for optional trailing commas. References and rename distinguish local bindings, explicit aliases and unrelated open files. Neovim uses the checkout's grammar.
- 210 focused core tests, 124 LSP unit tests and 330 LSP integration tests passed. All three examples formatted, checked and built with zero strict TypeScript errors. Tree-sitter passed 68 corpus cases and parsed all 16 formatted example files. The VS Code extension compiled, 27 TextMate assertions passed, and Neovim loaded the parser, highlighted Floe and formatted a buffer through the language server.

### Task 20 · Mixed backend

- [x] **20 · Mixed backend.** [Hono API](../examples/hono-api/src/app.ts) on compiler revision `b2c351a2`. TypeScript handles HTTP and SQLite; [Floe](../examples/hono-api/src/domain.fl) parses unknown JSON values, propagates shape errors and validates trimmed titles. Local only, no authentication. No CI required.
- From the pinned checkout, install with `bun install --frozen-lockfile` and put its built `target/ci/floe` on PATH. In `examples/hono-api` run `bun run test`. The [HTTP suite](../examples/hono-api/tests/server.test.ts) starts the same ESM build on Node and Bun with separate temporary databases. It covers malformed input, title boundaries, duplicate writes, missing tasks and persistence after restart. Node 22 reports its experimental SQLite warning.
- Start with `TASK_DB=/path/to/tasks.sqlite bun run start` or `bun dist/src/server.js` (in memory by default). POST `{"title":"first"}` to `http://127.0.0.1:3000/tasks` and GET the returned Location.
- For a clean rebuild or rollback, use a fresh checkout of the matching app and compiler revision. To leave Floe, save `.floe/src/{main,domain}.ts` after `bun run check`, put those files alongside the handwritten TypeScript in a clean copy of `src/` and run `tsc -p tsconfig.deploy.json`. The service and HTTP tests need no compiler at runtime.

### Task 21 · Streaming SDK project

- [x] **21 · Second project.** [Stream chat](../examples/stream-chat/src/chat.ts) uses OpenAI 7.71.0. The TypeScript adapter reads one SDK event at a time and returns a generic Result. [Floe](../examples/stream-chat/src/transcript.fl) accumulates text and decides when a reply is complete. Only a nonempty, normally finished reply reaches stdout.
- Pin the compiler to `6bbf9919`. Install from the frozen Bun lock, put the compiler on PATH and run `bun run test` in `examples/stream-chat`. [Node and Bun tests](../examples/stream-chat/tests/chat.test.ts) drive the real SDK over loopback SSE without credentials or paid requests. For live use set `OPENAI_API_KEY` and optionally `OPENAI_BASE_URL` and `OPENAI_MODEL`, then run `bun run start "your prompt"`.
- For a clean rebuild or rollback, use a fresh copy of the project and the pinned compiler. To migrate off Floe, copy `.floe/src/transcript.ts` alongside `src/{chat,sdk}.ts` in a clean source tree. Run `bun build src/chat.ts --target=node --packages=external --outdir dist/src` and `node --experimental-strip-types --test tests/*.test.ts`.
- **Checker regression:** the [negative fixture](../scripts/test-typecheck-emitted.sh) requires Floe to reject `Result.mapErr` after awaiting `readNext<T>(Feed<T>): Promise<T>` with a plain record payload. Project-local imports do not catch exceptions automatically.

### Task 22 · Release readiness

- [x] **22 · Release readiness.** Candidate `a8309407` plus strict Clippy cleanup. [Release checklist](04-verification.md#personal-stable-release-checklist) and [migration notes](../CHANGELOG.md#unreleased). Local verification only; not published.
- ABI 1 retains erased Option. [Boundary fixtures](../crates/floe-cli/tests/build_interop/abi.rs) verify null-only slots, optional arguments and PATCH fields. [Payload regressions](../crates/floe-core/src/checker/tests.rs) cover inferred constructors, aliases and generic results.
- Repeat the two project tests above in fresh directories containing only `src`, `tests`, `package.json` and `tsconfig*.json` beneath the frozen workspace dependencies. Put the candidate, the pinned compiler, then the candidate first on PATH in separate runs. Both services passed on Node and Bun in all three runs; sorted SHA-256 lists of `dist` matched across runs.
- `bun run dist:verify` verified local consumers and dependency notices. A second `bun run dist:pack` on the same host reproduced all five Linux x64 archive checksums. No registry upload.

## Phase 8 · Production readiness

### Task 23 · Architecture audit

- [x] **23 · Compare the [architecture](01-architecture.md) with dev at `a7aeae8f`.** Static review of compiler paths and existing fixtures, not a new runtime or performance run. Phase 7 established a local baseline with workspace dependencies installed. It did not establish that the packaged CLI alone can build the same projects.

**First risk: a mixed project can still require an external TSRS executable.** [Stream Chat](../examples/stream-chat/src/transcript.fl) imports both `Feed` and `readNext` from `./sdk`. It uses `Feed<Delta>` only in a type annotation. The [native plan](../crates/floe-core/src/interop/tsrs/boundary.rs) starts with every imported name in `unused`, removes only call targets and declines the entire file if any remain. [Resolution](../crates/floe-core/src/interop/tsrs.rs) then takes the compatibility path. Without `tsrs` in an ancestor's `node_modules/.bin` or on PATH, [the checker](../crates/floe-core/src/checker/imports.rs) reports E043 for that relative TS import. This is a source-derived prediction for a clean install, not an observed sandbox failure. The [CLI pack](../scripts/pack-linux.ts) ships the executable and notices; the [isolated producer](../scripts/verify-distribution.ts) imports only `math.fl`. The [local gate](../scripts/verify.sh) already requires `tsrs`, so passing it cannot exclude this dependency.

| Architecture requirement | Evidence and remaining work |
| --- | --- |
| One authority for language semantics (§§3–4) | Keep [ADR-001](../experiments/tsrs-interop/results/ADR-001.md). [Resolved calls](../crates/floe-core/src/hir.rs) record identity, slots, signatures and effects. [Legacy member emission](../crates/floe-core/src/codegen/typescript/expression.rs) still consults name tables and `checker_agrees`. Its `collect` bindings use `as any` on failure. Strict TS alone cannot prove these paths correct. Test alias/shadowing and failed bindings before moving them to shared lowering. |
| One target representation and ABI (§§5–6) | [Both backends](../crates/floe-core/src/backend.rs) receive a typed program, not a fully lowered module. Legacy is the default and [watch](../crates/floe-cli/src/watch.rs) selects it directly. [Oxc](../crates/floe-core/src/backend/oxc/expressions.rs) rejects runtime validation used by [Hono](../examples/hono-api/src/domain.fl), JSX used by both React apps, structural equality, partial application, `collect` and guarded foreign calls. [Parity tests](../crates/floe-cli/tests/build_interop/oxc.rs) cover a slice, not the four apps. Keep E059 rather than silently switching emitters. |
| Foreign queries and module resolution (§§4, 7) | The compatibility route can [spawn a declaration probe](../crates/floe-core/src/interop/tsrs/probe_run.rs) and [start a language server](../crates/floe-core/src/interop/tsrs_lsp.rs). The [foreign corpus](../crates/floe-core/tests/foreign_corpus.rs) compares selected TS observations, not end-to-end Floe behavior for each library. A property lookup is not proof of correct call selection, effects or declaration emit. |
| Safe reuse and distribution (§8) | [PackageCompiler](../crates/floe-core/src/build/package_compiler.rs) confines TSRS reuse to a filesystem revision and restricts disk caching. Watch rebuilds the selected scope. [Clean comparisons](../crates/floe-core/tests/project_state.rs) protect correctness, not a speed target. Keep [ADR-002](../experiments/tsrs-interop/results/ADR-002.md) and the CLI integration until larger workloads justify a different design. The [workspace version](../Cargo.toml) still identifies alpha.5, not a distinct fork release. |

### Tasks 24–30 · Exit criteria

Start with **24a → 25 → 24b**. Capture the current behavior before replacing it. Fix mixed-project resolution before treating a failed build as an emitter defect.

- [x] **24a · Establish the backend comparison.** Base `8091b814`. [Packaged producer](../scripts/verify-distribution.ts): function-only control passed; importing `Box<T>` alongside `read` failed with **E043** without external TSRS. This blocks distribution until Task 25. [Backend comparison](../scripts/verify-backends.ts): `bun run verify:backends` after packing built 4/4 legacy and 0/4 Oxc. All failures were E059 in emission: dispatch and foreign constructors (Hono), expression support (Stream Chat), JSX types, validation, for imports and traits (React). Both gates exit nonzero on these blockers.
- [x] **25 · Remove the external TSRS requirement.** Base `79d323d1`. The [embedded resolver](../crates/floe-core/src/interop/tsrs.rs) selects structured call queries or an in-memory declaration projection before checking. No external compiler, hover process or probe directories. [CLI](../crates/floe-cli/tests/build_interop/foreign.rs) and [LSP](../tests/lsp/test_project_state.py) cover defaults, reexports, generic callbacks and mixed type/value references. 751 core, 62 interop and 335 LSP tests passed, plus Clippy, four examples and [isolated distribution](../scripts/verify-distribution.ts) with strict consumer and Node/Bun.
- [x] **24b · Finish Oxc parity and cut over.** Base `0882739c`. [Oxc](../crates/floe-core/src/backend.rs) assembles span-tagged TS/TSX item templates from shared lowering, binds once and prints every target. No fallback or selectable legacy backend; raw lowering previews remain for snapshot tests. [Four applications](../scripts/verify-backends.ts) passed strict body checks, tests/builds and explicit/default parity. Isolated pack, plugin, Node/Bun, mapped stacks, watch, 87 CLI, 1,080 core and 54 integration tests passed. Playground verified on the host without native features; wasm32 target not installed.
- [x] **26 · Exercise package APIs from Floe.** Base `5c0765bc`. Run `(cd experiments/tsrs-interop && bun install --frozen-lockfile)` then `bun run verify:packages`. [Floe consumers](../experiments/tsrs-interop/fixtures/consumers/main.fl) passed formatting, checking, build, strict TS, five bad-argument locations and credential-free runtime assertions. [Adapters](../experiments/tsrs-interop/fixtures/consumers/sdk.ts) project Kysely/Drizzle rows, Zustand updates, AI SDK response streams and Effect results. Direct projection of recursive query builders, conditional schema types, middleware stacks, provider streams and effect environments remains unsupported. No database or model request.
- [x] **27 · Measure incremental work.** Base `5c3c68dd`. [19-file profile](04-verification.md#performance-and-robustness), Linux ci, 20 samples per case. p50/p95 ms: cold 186/207, warm edit 13.6/13.8, export 175/194, delete 175/217, TS change 181/199, config 183/225, lock 186/211. Process peak 162,352 KiB including clean oracle. Every comparison matched, including errors and inline maps. Disk changes rebuild the foreign session; no evidence here that retaining it across changes would be safe. One round in normal tests; 20 on demand.
- [x] **28 · Project and library workflow.** Base `9ea86d12`. [Isolated distribution](../scripts/verify-distribution.ts) passed nested check/build with an ancestor-only alias and a Bun workspace dependency. Packed ESM with root and subpath exports plus a separately packed dependency. Removed the producer before installing: strict NodeNext positive/negative types, installed source maps and Node/Bun runtime assertions passed.
- [x] **29 · Standalone dogfood.** Base `29614769`. [Shipping quote service](../scripts/verify-standalone.ts) installed the local CLI, core and Bun plugin packs outside the workspace with isolated HOME and PATH. Dev imports reflected the fee edit. Invalid edit rejected at the Floe line without JS; loopback HTTP returned the expected quotes and rejected invalid input under Node and Bun. Deleted the build tree before switching releases and rolling back without recompilation.
- [x] **30 · Prepare the fork release.** Base `c57d25b9`. Private `0.2.0-privfloe.1` keeps import names for compatibility. [Migration and rollback](../CHANGELOG.md#migration). Frozen install, `bun run dist:verify` and second pack passed on Linux x64 glibc: five private tarballs, matching versions, licenses, notices, reproducible SHA-256 checksums, isolated consumers and rollback. Release binary passed four-app parity and five package consumers. No registry upload, promotion or CI activation.
