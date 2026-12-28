# Floe 0.34 — Move a module across the TypeScript boundary

[Long-term roadmap](README.md) · [0.33 evidence](https://github.com/cowgoesmeow/privfloe/blob/v0.33.0-privfloe.1/floe-roadmap/TASKS.md) · [Compatibility](COMPATIBILITY.md)

**Decision rule:** Direct support needs accepted and rejected examples, a strict downstream declaration check and observed runtime values. An adapter keeps the TypeScript-only operation behind a typed function. Unsupported constructs must fail at a useful location with a remedy. Do not equate an accepted import with a guarantee of inference or runtime validation.

## Tasks

- [x] **296. Inventory existing coverage.** Keep successful fixtures. Identify missing combinations rather than adding another compiler or a new test harness.
- [ ] **297. Imported calls.** Combine constrained and default generics, overloads, callbacks, optional and rest arguments, promises and pipes.
- [ ] **298. Imported data.** Compare omission, exact optional keys, readonly tuples and arrays, index signatures and missing reads.
- [ ] **299. Narrowing.** Check discriminants, literal unions and mapped records, separating projections from flow-dependent TypeScript.
- [ ] **300. Public declarations.** Check re-exports, aliases, recursive records, branded inputs, grouped types and generic results from a clean consumer.
- [ ] **301. Delivery.** Compare workspace and installed ESM exports, wildcard exclusions, declarations, maps and helper entry points.
- [ ] **302. SDKs.** Apply strict positive and negative checks to real schema, query, HTTP and React examples.
- [ ] **303. Migration.** Move a module between languages, verify the unchanged caller, then restore its original package and API.
- [ ] **304. Maintain the matrix.** Publish classifications, remedies, upgrade guidance and permanent verification commands; record the milestone decision.

## Starting evidence (0.33)

| Boundary | Existing evidence | Missing comparison |
|---|---|---|
| Calls | [Packed inference](../crates/floe-cli/tests/inference_parity.rs) exercises identity, two overloads, callbacks and pipes. | Constraints and defaults combined with optional, rest and awaited calls. |
| Data | [Optional fields](../crates/floe-core/tests/optional_import_boundary.rs) distinguish omission, `false` and explicit clear. | Readonly projections, indexing and narrowing after declaration decoding. |
| Public API | [Packed packages](../crates/floe-cli/tests/packed_monorepo.rs) execute TS → Floe → TS without sources. | Recursive and branded contracts at re-export boundaries. |
| Resolution | [Export checks](../crates/floe-core/tests/npm_exports_resolution.rs) distinguish explicit, blocked and missing paths. | Specific wildcard exclusions competing with a broad export in linked and packed delivery. |
| SDKs | [Package suites](../experiments/tsrs-interop/fixtures/verify.ts) exercise React, schemas and real libraries. | Identify which callbacks and data models cross directly and which need a typed adapter. |
| Rollback | [Release contracts](../scripts/verify-contracts.mjs) restore a prior compiler and implementation. | Replace the implementation language with no edits to an independent consumer. |

Native deployment and production authorization remain separate RC requirements (#439 and #440).
