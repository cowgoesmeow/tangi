# Floe: production stabilization roadmap

**Status:** Phase 7 verified locally. [Phase 8](TASKS.md#phase-8--production-readiness) tracks the remaining production gaps. **Target:** personal use in mixed TypeScript/Floe projects on Linux, Node and Bun. Preserve syntax and incremental adoption; do not promise full TypeScript parity.

## Executive decision

Keep Floe responsible for language semantics and TSRS responsible for foreign queries ([ADR-001](../experiments/tsrs-interop/results/ADR-001.md)). Keep legacy emission until Oxc passes the same consumer and runtime contracts. See the [architecture audit](TASKS.md#task-23--architecture-audit) for the remaining compatibility paths.

| Document | Purpose |
|---|---|
| [01 Architecture](01-architecture.md) | Compiler boundaries, IR, ABI, module resolution, build and tooling contracts |
| [02 TSRS experiments](02-tsrs-experiments.md) | Time-boxed feasibility experiments and architecture decision gates |
| [03 Implementation backlog](03-backlog.md) | Next ten actionable tasks with dependencies, deliverables and acceptance criteria |
| [04 Verification and rollout](04-verification.md) | Regression matrix, local checks, packaging, dogfooding and release gates |

## Historical baseline before stabilization

Floe main is a Rust workspace; its Cargo manifest already includes Oxc allocator, AST, parser and span (0.129.0 at inspection). It uses Oxc for declaration parsing, Rowan for syntax, a custom checker, a typed AST, custom code generation and a TS interop resolver combining declaration extraction, tsgo probes and LSP queries. The repository already has CI, compiler fixtures, examples, language server, formatter, and a TypeScript diagnostic ratchet. The upstream warning explicitly says the language is experimental. The last published release observed was alpha.5 (2026-05-04); the last repository push observed was 2026-11-03. Do not equate main with that release.

TSRS is a Rust port of TypeScript, currently targeting a TypeScript 7.1 release candidate in the inspected workspace. Its API crate exposes Session and SessionOptions and structured checker requests; the checker documentation describes 148 tested methods for its baseline, not complete conformance. The workspace requires Rust 1.100 in the inspected manifest. It has its own AST, parser, binder, project and VFS infrastructure; it is not an Oxc AST consumer. Its Rust embedding ergonomics, exact API surface and performance in Floe remain unverified. External PRs were closed at inspection. Apache-2.0 notices must be retained for applicable distributions; Floe is MIT.

No local compiler build, benchmark or embedding prototype has been performed for this design. Pin exact revisions before implementation, verify every API against those revisions, and record deviations in ADRs. All proposed commands and Rust interfaces below are specifications, not claims about existing APIs.

## Roadmap and milestones

| Phase | Result | Exit gate |
|---|---|---|
| 0 — Baseline | Repeatable compiler and test oracle | Known regressions captured; no new diagnostic failures |
| 1 — Feasibility | TSRS embedding + virtual module + checker comparison | ADR selects hybrid or TS-backed checker on evidence |
| 2 — Semantics | Explicit language subset, ABI, resolved HIR | Checker decisions available without backend inference |
| 3 — Oxc | Vertical slice and semantic lowering | Runtime parity, valid TS and source maps |
| 4 — Interop | Real packages, bidirectional imports, declarations | Strict independent TypeScript validation and runtime fixtures |
| 5 — Build/tooling | Clean builds, watch, diagnostics, optional incremental DB | Clean/incremental equivalence; editor smoke tests |
| 6 — Distribution | Native CLI and optional napi-rs, Bun/Vite integration | Reproducible packaged consumer builds |
| 7 — Personal stable | Two real projects, no known critical bugs in supported subset | Release checklist in document 04 |
| 8 — Production readiness | Standalone mixed builds and backend parity | [Tasks 24–30](TASKS.md#tasks-2430--exit-criteria) |

**Current critical path:** isolate mixed-package failures → remove the external TSRS requirement → complete Oxc parity → verify standalone adoption. Salsa and N-API remain conditional on measurements.

## Reference links (inspected during discussion)

- [Floe repository](https://github.com/floeorg/floe), [Cargo workspace](https://github.com/floeorg/floe/blob/main/Cargo.toml), [analysis boundary](https://github.com/floeorg/floe/blob/main/crates/floe-core/src/analyse.rs), [generator](https://github.com/floeorg/floe/blob/main/crates/floe-core/src/codegen/typescript/generator.rs), [interop](https://github.com/floeorg/floe/blob/main/crates/floe-core/src/interop/tsgo.rs), [CI](https://github.com/floeorg/floe/blob/main/.github/workflows/ci.yml)
- [TSRS](https://github.com/oxc-project/tsrs), [workspace](https://github.com/oxc-project/tsrs/blob/main/Cargo.toml), [API crate](https://github.com/oxc-project/tsrs/tree/main/crates/tsrs_api), [checker API contract](https://github.com/oxc-project/tsrs/blob/main/crates/tsrs_api/src/checker/README.md), [programmatic API](https://github.com/oxc-project/tsrs/blob/main/docs/NODE_API.md), [compatibility](https://github.com/oxc-project/tsrs/blob/main/docs/COMPATIBILITY.md)
- [Oxc](https://github.com/oxc-project/oxc), [Oxc Resolver](https://github.com/oxc-project/oxc-resolver), [Salsa](https://github.com/salsa-rs/salsa), [napi-rs](https://github.com/napi-rs/napi-rs)
