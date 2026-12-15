# Next ten engineering tasks

Each task is intended to be a reviewable issue/PR or small PR series. P0 means release-blocking within the supported subset. Estimates are focused engineering days, highly uncertain and not additive commitments. Tasks 02–03 may run in parallel with 01; Task 07 may be prototyped before the full semantic refactor. Do not begin a broad rewrite until Task 03's ADR is accepted.

## 01 — Baseline and regression harness (P0, 2–3 days)
**Dependencies:** none. **Areas:** local checks, core tests, CLI tests, `scripts/typecheck-emitted.sh`.

- [x] [01a](TASKS.md#01a--freeze-the-inputs): pin the toolchain, Node/Bun, package manager, lockfiles and official TS oracle.
- [x] [01b](01b-baseline.md): record the source snapshot and clean repeat of Rust, LSP, example, tree-sitter and emitted-typecheck checks.
- [x] [01c](TASKS.md#01c--extend-existing-fixtures): extend compile-pass/fail, strict emitted TS, runtime and multi-file/npm tests.
- [x] [01d](TASKS.md#01d--characterize-six-suspected-regressions): reproduced all six blockers with local fixtures and recorded the passing controls.
- [x] [01e](TASKS.md#01e--enforce-the-baseline): run `bun run verify` locally; pin known failure signatures and lower legacy allowances as errors disappear.

**Done:** reproducible command runs from clean checkout; negative fixtures assert diagnostic code/span; runtime fixtures assert behavior; the local command reports the baseline and fails on regressions. Link [#1490](https://github.com/floeorg/floe/issues/1490), [#1497](https://github.com/floeorg/floe/issues/1497), [#1523](https://github.com/floeorg/floe/issues/1523).

## 02 — Embed TSRS and validate virtual projects (P0, 3–5 days)
**Dependencies:** pinned toolchain from 01. **Areas:** new isolated experiment.

- [x] Execute E1/E2 using the published Rust Session API in [the isolated experiment](../experiments/tsrs-interop/).
- [x] Inspect structured exports/types/signatures and errors; validate handle lifecycle.
- [x] Load real tsconfig/npm project; overlay virtual TS and generated declarations.
- [x] Update snapshot after source/config/dependency changes; test Unicode span conversion.
- [x] Benchmark cold/warm query behavior; [compare persistent API fallback](../experiments/tsrs-interop/results/decision.md).

**Done:** executable and fixtures, reproducible results, no hover text parsing, explicit recommendation on native vs process adapter. Failed embedding is a valid result if documented and fallback tested.

## 03 — Decide checker architecture (P0, 3–5 days)
**Dependencies:** 02, test harness from 01. **Areas:** experiment, ADR-001.

- [x] Execute E3/E4; compare A hybrid and B TS-backed on identical fixtures.
- [x] Test type-directed pipes, contextual callbacks, generic inference, nominality, match and error propagation.
- [x] Identify unsupported TypeScript features and explicit diagnostics.
- [x] Choose authoritative type-resolution boundaries and fallback behavior; record maintenance/latency tradeoffs.
- [x] Define adapter contract, query lifecycle and revision model.

**Done:** [ADR-001 approved](../experiments/tsrs-interop/results/ADR-001.md) on paired fixture evidence. Keep Floe inference and use TSRS for foreign expressions. Neither slice passes the full corpus.

## 04 — Freeze supported semantics and ABI (P0, 2–4 days)
**Dependencies:** 01, 03 for final decisions (inventory can start earlier). **Areas:** docs/spec, test fixtures.

- [x] Inventory current syntax and runtime representation; document supported subset and excluded features.
- [x] Resolve Option/null/undefined/Settable, Result/error/Promise behavior, trusted/untrusted conversion, nominal identity, equality, evaluation order and validation semantics.
- [x] Specify exported public types, module paths, compatibility and migration policy.
- [x] Convert semantic decisions to positive and negative tests. [Contract and reproduction](../docs/spec/semantics.md) · [Conformance gaps](TASKS.md#task-04--supported-semantics-and-abi).

**Done:** spec and fixtures agree; ambiguous cases explicitly rejected or resolved. Existing syntax preserved except documented compatibility changes. Addresses [#1517](https://github.com/floeorg/floe/issues/1517), [#1524](https://github.com/floeorg/floe/issues/1524).

## 05 — Canonical symbols and authoritative typed HIR (P0, 4–8 days)
**Dependencies:** 03–04. **Areas:** `analyse.rs`, parser/ast, checker, type resolution, reference tracking.

- [x] Add scoped symbol/variant/callable/type IDs and source spans; avoid persistent raw numeric IDs.
- [x] Extend existing `TypedProgram` with resolved calls, overloads, trait dispatch, argument order, instantiated types and conversion plans.
- [x] Integrate selected type-engine abstraction; remove duplicate semantic lookup incrementally.
- [x] Keep editor error recovery but prevent invalid nodes from production emission.
- [x] Test aliasing, shadowing, same-named variants and builtin constructor collisions.

**Done:** backend receives resolved identities; no name-based semantic re-resolution or backend inference for migrated constructs. [#1516](https://github.com/floeorg/floe/issues/1516), [#1531](https://github.com/floeorg/floe/issues/1531), [#1519](https://github.com/floeorg/floe/issues/1519), [#1534](https://github.com/floeorg/floe/issues/1534), [#1101](https://github.com/floeorg/floe/issues/1101).

## 06 — Semantic lowering (P0, 3–6 days)
**Dependencies:** 04–05. **Areas:** desugar/lower/codegen.

- [x] Introduce structured lowered operations and hygienic temporaries.
- [x] Lower pipes, partial application, match/guards, early return, trait calls and interop plans.
- [x] Preserve evaluation order, side effects, async contexts and capture.
- [x] Add runtime tests for single scrutinee evaluation, rejected promises and nested short-circuiting.
- [x] Ensure lowering is target independent and preserves source spans.

**Done:** no unresolved high-level dispatch reaches backend; runtime fixtures pass. [#1497](https://github.com/floeorg/floe/issues/1497), [#1496](https://github.com/floeorg/floe/issues/1496), [#1541](https://github.com/floeorg/floe/issues/1541).

## 07 — Oxc AST backend vertical slice and migration (P0, 5–10 days)
**Dependencies:** 05–06 for full migration; E5 earlier. **Areas:** backend, CLI, source maps.

- [x] Execute E5; pin compatible Oxc crates.
- [x] Implement backend trait and experimental `--backend oxc` alongside legacy.
- [x] Start with literals, functions, records, ADTs, imports and simple control flow; expand to supported subset.
- [x] Print TS with Oxc, optionally transform JS; check generated TS independently.
- [x] Map spans to original Floe and verify runtime stack traces.
- [x] Compare behavior (not exact output text) with legacy for correct fixtures; use spec as oracle where legacy is buggy.

**Done:** supported fixtures pass strict TS validation with no suppression and runtime tests. Unsupported constructs fail explicitly; legacy remains selectable until parity is proven. [#1490](https://github.com/floeorg/floe/issues/1490), [#1589](https://github.com/floeorg/floe/issues/1589).

## 08 — Production foreign interop and module graph (P0, 5–10 days)
**Dependencies:** 03–05, 07 for end-to-end testing. **Areas:** `interop/`, `resolve.rs`, project graph.

- [x] Implement selected TSRS adapter with structured type queries, lazy foreign types, snapshot ownership and diagnostics.
- [x] Replace probes/hover/DTS reconstruction only as equivalent tests pass; keep compatibility adapter behind same interface.
- [x] Centralize `.fl` source and foreign type resolution; use TSRS as authority for foreign types, Oxc/runtime resolver for runtime paths as needed.
- [x] Test tsconfig inheritance, aliases, workspace packages, reexports, package conditions/typesVersions and Node/Bun APIs.
- [x] Run required npm fixture corpus (local generic, date-fns, Zod, Hono, React hooks); [document stretch package limitations](TASKS.md#task-08--foreign-interop-and-module-graph).

**Done:** no unchecked fallbacks, diagnostics agree with reference TS for supported cases, mixed multi-file project resolves reproducibly. [#1555](https://github.com/floeorg/floe/issues/1555), [#1466](https://github.com/floeorg/floe/issues/1466), [#1467](https://github.com/floeorg/floe/issues/1467), [#1473](https://github.com/floeorg/floe/issues/1473), [#796](https://github.com/floeorg/floe/issues/796).

## 09 — Bidirectional ABI, declaration and clean builds (P0, 4–7 days)
**Dependencies:** 04, 06–08. **Areas:** codegen, CLI/build, manifest, integration tests.

- [x] Implement directional boundary conversions and test sync throw, rejected promise, null/undefined, omitted optional parameters and nested generics.
- [x] Generate declarations from one authoritative public interface; select TSRS/Oxc/custom path based on E5.
- [x] Implement emit TS and JS+DTS modes, correct extensions and source maps.
- [x] Ensure clean builds are deterministic; atomically publish outputs, prune stale generated files via manifest, contain output paths.
- [x] Build TypeScript consumer importing Floe and Floe importing local TS; compile both with strict official TS and run on Node/Bun.

**Done:** consumer requires no Floe runtime/compiler for prebuilt JS+DTS, no `@ts-nocheck`, declarations match runtime, failed builds cannot masquerade as success. [#1586](https://github.com/floeorg/floe/issues/1586), [#1587](https://github.com/floeorg/floe/issues/1587), [#1602](https://github.com/floeorg/floe/issues/1602).

## 10 — Shared project state, incrementality and editor baseline (P1; correctness P0, 4–8 days)
**Dependencies:** 05, 08–09. **Areas:** build/cache, LSP, source maps.

- [x] Profile remaining Floe work after TSRS snapshot reuse; write [ADR-002](../experiments/tsrs-interop/results/ADR-002.md) for Salsa vs simpler dependency graph.
- [x] Implement revision-aware shared project state; ensure CLI/LSP use same analysis pipeline.
- [x] Invalidate on compiler/config/source/transitive type interface/package/lockfile changes and file deletion.
- [x] Compare every incremental result to clean rebuild; test watch and LSP dependency updates.
- [x] Fix essential UTF-16 diagnostic positioning, symbol hover and go-to-definition; disable unsafe formatter automation until comment preservation is tested.

**Done:** clean/incremental equivalence; no stale results; editor smoke fixtures pass. Salsa adoption optional, not an acceptance criterion. [#1518](https://github.com/floeorg/floe/issues/1518), [#1475](https://github.com/floeorg/floe/issues/1475), [#1468](https://github.com/floeorg/floe/issues/1468), [#1596](https://github.com/floeorg/floe/issues/1596).

## Subsequent backlog (after ten tasks)

- Native napi-rs compiler API and Bun plugin (#1007); ensure async calls and snapshot lifetimes do not block JS event loop.
- Vite 8 integration and working-directory fixes (#1567, #1602); React automatic JSX runtime (#1590).
- Project config/library publishing (#270), CLI multi-path support as needed.
- Formatter comment preservation (#1570–1575), LSP correctness/performance and tree-sitter parity.
- Expand supported foreign package corpus to Kysely, Drizzle, Zustand, AI SDK and Effect; defer unsupported advanced types explicitly.
- Fuzz parser/checker/lowering, profile memory, release pinned binaries, dogfood two projects.

## Suggested first PR sequence

PR1 baseline; PR2 TSRS native session; PR3 virtual files and snapshot tests; PR4 checker architecture ADR; PR5 semantics fixtures; PR6 symbol identities vertical slice; PR7 typed call resolution; PR8 lower pipes/match; PR9 Oxc backend slice; PR10 mixed project end-to-end. These are smaller review increments, not a second conflicting roadmap.
