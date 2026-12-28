# Floe 0.35 — Idiomatic output and precise absence

[Long-term plan](README.md) · [0.34 evidence](https://github.com/cowgoesmeow/privfloe/tree/v0.34.0-privfloe.1/floe-roadmap) · [Measurements](BASELINE.md) · [Compatibility](COMPATIBILITY.md)

Produce ordinary JavaScript that a TypeScript team can debug. Keep the existing module ABI unless an explicit absence correction requires a migration. No runtime package. An extra closure is preferable to a moved effect.

## A — Contracts

- [x] 305. Record 0.34 output and handwritten counterparts, including checkout.
- [x] 306. Compare evaluation traces for branches, arguments, receivers, defaults, errors and promises.
- [x] 307. Specify absence, presence, nullable payloads and migration.
- [x] 308. Exercise representations across generic, nested, package and transport boundaries. Decide before implementation.
- [x] 309. Measure actual JS structure, uncompressed bytes and compressed bundles separately from maps.

## B — Precise absence

- [x] 310. Accept and emit the null singleton.
- [x] 311. Support nullable type positions and aliases.
- [x] 312. Narrow null tests and check nullable patterns for coverage and redundancy.
- [x] 313. Use undefined alone for None, including matches and equality.
- [x] 314. Preserve nullable TypeScript values on import and export.
- [x] 315. Distinguish omission from a required undefined-valued key.
- [x] 316. Keep explicit Settable operations and argument positions distinct.
- [x] 317. Preserve present null in library operations and expose deliberate conversions.
- [x] 318. Align generated helpers, declarations and predicates.
- [x] 319. Reject ambiguous erasure unless a lossless representation is approved.
- [x] 320. Verify migration diagnostics, highlighting, formatting and editor behavior before emission optimizations.

## C — Structured control flow

- [x] 321. Select return, assignment, discard, condition and expression destinations.
- [x] 322. Lift only when lexical scope, order and single evaluation survive.
- [x] 323. Emit branch statements for complex tails and preserve simple ternaries.
- [x] 324. Choose switches or ordered guards without repeating effects.
- [x] 325. Simplify Option and boolean tests only with safe payloads and fallbacks.
- [x] 326. Propagate failures with direct returns.
- [x] 327. Remove avoidable async frames without changing adoption or exceptions.
- [x] 328. Scope string captures and evaluate regexes once per attempted arm.

## D — JavaScript idioms

- [x] 329. Minimize and stabilize generated bindings.
- [x] 330. Simplify records while preserving special keys and getters.
- [x] 331. Use direct calls for safe pipes and placeholders.
- [x] 332. Simplify library expansions without changing callback semantics.
- [x] 333. Use native validation and exception statements where boundaries permit.
- [x] 334. Remove redundant interop adapters without losing receivers, identity, nested getter order or extra enumerable keys.
- [x] 335. Share substantial repeated helpers and emit none when unused.
- [x] 336. Preserve readable literals and grouping in final output.

## E — Qualification

- [x] 337. Check branch origins, mappings and exception locations.
- [x] 338. Execute Node, Bun and browser cases, strict packed consumers, upgrade and rollback.
- [x] 339. Compare generated code and performance with 0.34; explain regressions against calibrated controls.

## F — Delivery

- [x] 340. Update both documentation audiences, actual playground comparisons, example applications, release notes and approval evidence.

## Candidate evidence

- [Output and performance](BASELINE.md#035-qualification): all four measured IIFEs removed, 4.6% less raw JavaScript and 1.8% less gzip. The size goal was 10%; required single-evaluation captures remain. All nine fast and 16 calibrated budgets passed.
- [Compatibility](COMPATIBILITY.md#035-qualification): strict TypeScript 5.9/6/7 consumers, real packages, Node, Bun, Chromium, four React/TanStack adoption projects, upgrade and rollback. Nullable callers need a coordinated source migration.
- Compiler and tooling: 2,254 focused checker and emission tests, 155 CLI interop tests, 379 other CLI tests, 677 LSP tests, 85 grammar cases and 18 playground integration tests passed. The two compiler reviews closed after regression coverage for alias evidence and guarded collect reads.
- Distribution: Linux x64 native, Linux ARM64 via QEMU, Windows x64 via Wine. All three archive and executable pairs matched installer pins. VS Code upgraded from 0.34.1 to 0.35.1; isolated Neovim install, completion, upgrade, rollback and opt-out passed. Native ARM64 and Windows evidence remains separate.

## Measurement goals

Measure avoidable tail wrappers separately from all wrappers. Proposed goals: 80% fewer IIFEs, 50% fewer redundant temporaries, 10% smaller affected JS and no material compressed-size or runtime regression. Do not remove required guards or hide cost in helpers to meet a target. Preserve all independent release gates.
