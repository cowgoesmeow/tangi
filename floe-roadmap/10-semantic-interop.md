# Phase 10 — One TypeScript semantic service

**Baseline:** `v0.3.0-privfloe.3` · [Previous phase](README.md) · [Verification](04-verification.md)

A developer should be able to run `bun add`, import a library and get the same answer in the editor, `floe check`, and a strict TypeScript consumer. Reduce the amount of TypeScript behavior Floe implements itself. Measure deleted production paths, correctness and cost rather than setting a line-count quota.

## Ownership

- **Floe:** syntax, typed IR, traits, exhaustiveness, `Option`, `Result`, trust and validation, ABI, evaluation order, source mapping and user-facing diagnostics. A permissive TypeScript result must not bypass Floe's safety checks.
- **TSRS:** TypeScript symbols, modules, generics, assignability, contextual typing, overloads, property access and declaration emit. Keep type handles inside the snapshot that created them. Ask about the expression being used, not every reachable field of a recursive package.
- **Oxc:** syntax trees, transforms, binding, printing and source maps for generated TypeScript and JavaScript. Keep semantic inference in TSRS. Use independent TypeScript consumers as the oracle, not as a second production checker.

## Decision: no generated Floe declaration files for imported packages

Keep publishing standard `.d.ts` and `.d.fl.ts` files for consumers. Do not generate a second binding language or commit inferred package snapshots. A package version alone cannot determine a call's inferred type: arguments, overloads, compiler options, conditional exports, augmentations and linked workspace edits all matter. Serializing every reachable type also recreates the recursive projection problem in [#24](https://github.com/cowgoesmeow/privfloe/pull/24).

Start with in-memory project reuse and per-revision query caches. Never persist raw TSRS handles. Only consider a private, disposable disk cache if cold-start measurements justify it. Require identical cold/warm answers and invalidate on compiler or schema changes, effective config, resolution conditions, lockfile, manifests, declarations, source dependencies and editor overlays. A cache miss or corrupt entry must be equivalent to a clean run.

## Tasks

One focused PR per task against `dev`, in order. Record the PR and local verification when checking an item off. Keep hosted CI disabled. Remove superseded paths after parity; do not silently retry a failed semantic query with a less precise engine.

- [x] **41 — Audit TSRS and Oxc capabilities.** [#27](https://github.com/cowgoesmeow/privfloe/pull/27) · [Capability matrix](../experiments/tsrs-interop/results/semantic-audit.md). 26 focused tests and React 19 passed locally.
- [x] **42 — Establish the baseline.** [#29](https://github.com/cowgoesmeow/privfloe/pull/29) · [Measurements and reproduction](../experiments/tsrs-interop/results/semantic-baseline.md). 12 focused tests, two profiles and five package suites passed locally.
- [x] **43 — Share the project lifecycle.** [#30](https://github.com/cowgoesmeow/privfloe/pull/30) · 56 focused tests passed, including overlay edits, dependency changes and stale snapshots. Value-import warm median 1.58 ms; pinned direct control near 7.3 ms.
- [x] **44 — Unify virtual TS/TSX modules.** [#31](https://github.com/cowgoesmeow/privfloe/pull/31) · 57 focused tests including scoped JSX and Unicode recovery, five package suites and three example builds passed. Call lookup descends by position without a separate index.
- [x] **45 — Keep foreign types lazy.** [#32](https://github.com/cowgoesmeow/privfloe/pull/32) · 59 focused tests, including recursive paths, optional fields, escapes and callback shadowing, plus five package suites and three example builds passed. Whole values still require complete projection.
- [x] **46 — Delegate expression inference.** [#33](https://github.com/cowgoesmeow/privfloe/pull/33) · TSRS checks actual method arguments and selects overloads by call site, not argument fingerprints. Field-use tracking remains for lazy projection. 26 checker/probe and 60 focused interop tests (overlapping), five package suites and three example builds passed.
- [x] **47 — Retire declaration round trips.** [#34](https://github.com/cowgoesmeow/privfloe/pull/34) · TSRS supplies virtual exports, instantiated callbacks, intersections and defaults. Standalone declaration readers remain for file consumers. 228 focused tests, five package suites and three example builds passed. Value import: zero declaration emits, 0.83 ms warm median.
- [x] **48 — Consolidate resolution.** [#35](https://github.com/cowgoesmeow/privfloe/pull/35) · TSRS handles config inheritance, npm declarations and global symbols. Directory exports report TS2307. Keep external ESM specifiers for the consumer rather than resolving to local paths with Oxc. 289 focused tests, portable compilation, five package suites and three example builds passed.
- [x] **49 — Share editor answers.** [#36](https://github.com/cowgoesmeow/privfloe/pull/36) · The LSP reads TSRS symbols and compiler diagnostics, including re-exports, shadowed names and live edit recovery. 260 Rust tests, 63 protocol tests, Clippy, portable compilation, five package suites and three example builds passed.
- [x] **50 — Consolidate public declarations.** [#37](https://github.com/cowgoesmeow/privfloe/pull/37) · Removed handwritten stubs and migrated JSX declaration snapshots to TSRS. 433 focused tests including strict consumers of both emit modes, portable compilation, Clippy, five package suites and three example builds passed.
- [x] **51 — Simplify the Oxc backend.** [#38](https://github.com/cowgoesmeow/privfloe/pull/38) · One Oxc parse per lowered module instead of per item; direct JSX type import. Kept TSRS deployment emit. 435 focused tests covering source maps, JSX, evaluation order and ESM, Clippy, portable compilation, five package suites and three example builds passed.
- [x] **52 — Measure and prepare the release.** [#39](https://github.com/cowgoesmeow/privfloe/pull/39) · [Paired profiles, tradeoffs and remaining gaps](../experiments/tsrs-interop/results/semantic-baseline.md#task-52--release-comparison). 612 focused Rust tests, 63 protocol tests, Clippy, portable core, five package suites, three example builds, six reproducible Linux x64 archives and deployment rollback passed. [Release PR #28](https://github.com/cowgoesmeow/privfloe/pull/28) targets `main`.

## First slice: task 41

Start with [the TSRS experiments](02-tsrs-experiments.md), [native queries](../crates/floe-core/src/interop/native.rs), [the declaration path](../crates/floe-core/src/interop/tsrs.rs) and [the Oxc backend](../crates/floe-core/src/backend.rs). No production cutover in this PR.

1. Trace one direct import, one recursive builder, one JSX component and one linked package from source through checker, LSP and declaration emit. Identify which path handles each and why.
2. Add small executable probes for expression types, resolved signatures, symbol locations, assignability, contextual typing, module resolution, diagnostics, snapshot updates and emit. Distinguish public API support from internal-only access and missing functionality.
3. Compare selected-field queries against full projection for a record with a known sibling, an unknown field and a recursive method. Require a correct string read, rejection of a typo, rejection of unchecked results and a valid chained call.
4. Deliver a capability matrix with reproducible commands, current owner, proposed replacement and parity test for every proposed deletion. Name any dependency upgrade or upstream work separately.

## Compatibility gate

Cover Zod, ArkType, Drizzle, Hono, React 19, TanStack Query and Router, Effect, tRPC, linked Bun packages and handwritten generic, recursive and overloaded APIs. Keep small deterministic fixtures for regressions and separate real-library checks with frozen dependencies. For each cutover, compare successful inference, rejected inputs and diagnostic spans, runtime values, and strict consumer declarations. Keep error recovery, trusted versus caught calls, and nullability explicit.
