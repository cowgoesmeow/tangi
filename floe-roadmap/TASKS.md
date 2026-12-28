# Floe 0.34 — Move a module across the TypeScript boundary

[Long-term roadmap](README.md) · [0.33 evidence](https://github.com/cowgoesmeow/privfloe/blob/v0.33.0-privfloe.1/floe-roadmap/TASKS.md) · [Compatibility](COMPATIBILITY.md)

**Decision rule:** Direct support needs accepted and rejected examples, a strict downstream declaration check and observed runtime values. An adapter keeps the TypeScript-only operation behind a typed function. Unsupported constructs must fail at a useful location with a remedy. Do not equate an accepted import with a guarantee of inference or runtime validation.

## Tasks

- [x] **296. Inventory existing coverage.** Keep successful fixtures. Identify missing combinations rather than adding another compiler or a new test harness.
- [x] **297. Imported calls.** Combine constrained and default generics, overloads, callbacks, optional and rest arguments, promises and pipes.
- [x] **298. Imported data.** Compare omission, exact optional keys, readonly tuples and arrays, index signatures and missing reads.
- [x] **299. Narrowing.** Check discriminants, literal unions and mapped records, separating projections from flow-dependent TypeScript.
- [x] **300. Public declarations.** Check re-exports, aliases, recursive records, branded inputs, grouped types and generic results from a clean consumer.
- [x] **301. Delivery.** Compare workspace and installed ESM exports, wildcard exclusions, declarations, maps and helper entry points.
- [x] **302. SDKs.** Apply strict positive and negative checks to real schema, query, HTTP and React examples.
- [x] **303. Migration.** Move a module between languages, verify the unchanged caller, then restore its original package and API.
- [x] **304. Maintain the matrix.** Publish classifications, remedies, upgrade guidance and permanent verification commands; record the milestone decision.

## Starting evidence (0.33)

| Boundary | Existing evidence | Missing comparison |
|---|---|---|
| Calls | [Packed inference](../crates/floe-cli/tests/inference_parity.rs) exercises identity, two overloads, callbacks and pipes. | Constraints and defaults combined with optional, rest and awaited calls. |
| Data | [Optional fields](../crates/floe-core/tests/optional_import_boundary.rs) distinguish omission, `false` and explicit clear. | Readonly projections, indexing and narrowing after declaration decoding. |
| Public API | [Packed packages](../crates/floe-cli/tests/packed_monorepo.rs) execute TS → Floe → TS without sources. | Recursive and branded contracts at re-export boundaries. |
| Resolution | [Export checks](../crates/floe-core/tests/npm_exports_resolution.rs) distinguish explicit, blocked and missing paths. | Specific wildcard exclusions competing with a broad export in linked and packed delivery. |
| SDKs | [Package suites](../experiments/tsrs-interop/fixtures/verify.ts) exercise React, schemas and real libraries. | Identify which callbacks and data models cross directly and which need a typed adapter. |
| Rollback | [Release contracts](../scripts/verify-contracts.mjs) restore a prior compiler and implementation. | Replace the implementation language with no edits to an independent consumer. |

## Candidate evidence

**T decision:** Maintain the [published boundary matrix](../site/src/content/docs/projects/interop.md#what-crosses-directly) by construct. Extend the owning regression when a new SDK breaks a supported case. Do not promise arbitrary TypeScript control flow, mutable views of readonly arrays or a new type-expression grammar.

| Gate | Direct evidence | Adapter or unsupported boundary |
|---|---|---|
| [Packed inference](../crates/floe-cli/tests/inference_parity.rs) | Defaults before contextual inference, constraints, overloads, optional and variadic calls, callbacks through promises and pipes | A supplied `Option` argument uses `Some`; omission is a separate call. |
| [Imported data](../crates/floe-core/tests/data_shapes.rs) and [conversions](../crates/floe-core/tests/optional_import_boundary.rs) | Exact optional properties, readonly reads, fixed tuples, pure mutable and readonly string indexes, per-position rest conversion | Copy a readonly array before mutation. An explicit mutable annotation may pass Floe and fail TypeScript. Mixed and numeric indexes need a typed lookup. |
| [Union contracts](../crates/floe-core/tests/union_boundary.rs) | Known mapped fields, literal payloads and native pattern narrowing | Forward a foreign union to a typed TS discriminator function. A `.kind` comparison in Floe does not establish the narrower TS arm. |
| [Public declarations](../crates/floe-cli/tests/packed_monorepo.rs) | Re-exports, aliases, recursion, generic envelopes, branded values and both halves of a record intersection | Validate branded strings and construct grouped union/intersection values in the SDK. No grouped native alias syntax. |
| [ESM delivery](../crates/floe-cli/tests/package_patterns.rs) and [helpers](../crates/floe-cli/tests/helpers.rs) | Linked and installed patterns, exact exceptions, private exclusions, source maps, separate helper entries and generated siblings | No fallback to a hidden entry or to workspace sources after packing. |
| [Real SDK corpus](../experiments/tsrs-interop/fixtures/packages/real-corpus.ts) and [React](../experiments/tsrs-interop/fixtures/react19/verify.ts) | Zod transforms, TanStack selection and contextual React events, strict TS 5.9/6/7 callers | TS owns Kysely and Drizzle query compilation, Hono request handling, and React framework setup. |
| [Implementation swap](../experiments/terminal-width/qualify.ts) | The same strict caller uses the original TS, generated JS from Floe, then restored TS. Both runtimes execute each stage. | The original deployment artifact is the rollback mechanism. Migration is not a reverse transpiler. |

Run `bun run verify` with Playwright configured for compiler, CLI, LSP and frozen contracts. Install the separate SDK dependencies with `(cd experiments/tsrs-interop && bun install --frozen-lockfile)`. From the root, point `FLOE` at the absolute candidate for `bun run verify:packages`, `bun run verify:backends`, `bun run verify:migration` and `bun run experiments/terminal-width/qualify.ts`. Run the [two-compiler rehearsal](COMPATIBILITY.md#034-upgrade-and-rollback) independently. See [measurements](BASELINE.md) and [upgrade steps](../site/src/content/docs/start.md#upgrade-from-033).

Native deployment and production authorization remain separate RC requirements (#439 and #440).
