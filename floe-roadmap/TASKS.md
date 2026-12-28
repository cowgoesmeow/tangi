# Floe 0.35 — Idiomatic output and precise absence

[Long-term plan](README.md) · [0.34 evidence](https://github.com/cowgoesmeow/privfloe/tree/v0.34.0-privfloe.1/floe-roadmap) · [Measurements](BASELINE.md) · [Compatibility](COMPATIBILITY.md)

Produce ordinary JavaScript that a TypeScript team can debug. Keep the existing module ABI unless an explicit absence correction requires a migration. No runtime package. An extra closure is preferable to a moved effect.

## A — Contracts

- [ ] 305. Record 0.34 output and handwritten counterparts, including checkout.
- [ ] 306. Compare evaluation traces for branches, arguments, receivers, defaults, errors and promises.
- [ ] 307. Specify absence, presence, nullable payloads and migration.
- [ ] 308. Exercise representations across generic, nested, package and transport boundaries. Decide before implementation.
- [ ] 309. Measure actual JS structure, uncompressed bytes and compressed bundles separately from maps.

## B — Precise absence

- [ ] 310. Accept and emit the null singleton.
- [ ] 311. Support nullable type positions and aliases.
- [ ] 312. Narrow null tests and check nullable patterns for coverage and redundancy.
- [ ] 313. Use undefined alone for None, including matches and equality.
- [ ] 314. Preserve nullable TypeScript values on import and export.
- [ ] 315. Distinguish omission from a required undefined-valued key.
- [ ] 316. Keep explicit Settable operations and argument positions distinct.
- [ ] 317. Preserve present null in library operations and expose deliberate conversions.
- [ ] 318. Align generated helpers, declarations and predicates.
- [ ] 319. Reject ambiguous erasure unless a lossless representation is approved.
- [ ] 320. Verify migration diagnostics, highlighting, formatting and editor behavior before emission optimizations.

## C — Structured control flow

- [ ] 321. Select return, assignment, discard, condition and expression destinations.
- [ ] 322. Lift only when lexical scope, order and single evaluation survive.
- [ ] 323. Emit branch statements for complex tails and preserve simple ternaries.
- [ ] 324. Choose switches or ordered guards without repeating effects.
- [ ] 325. Simplify Option and boolean tests only with safe payloads and fallbacks.
- [ ] 326. Propagate failures with direct returns.
- [ ] 327. Remove avoidable async frames without changing adoption or exceptions.
- [ ] 328. Scope string captures and evaluate regexes once per attempted arm.

## D — JavaScript idioms

- [ ] 329. Minimize and stabilize generated bindings.
- [ ] 330. Simplify records while preserving special keys and getters.
- [ ] 331. Use direct calls for safe pipes and placeholders.
- [ ] 332. Simplify library expansions without changing callback semantics.
- [ ] 333. Use native validation and exception statements where boundaries permit.
- [ ] 334. Remove redundant interop adapters without losing receivers or identity.
- [ ] 335. Share substantial repeated helpers and emit none when unused.
- [ ] 336. Preserve readable literals and grouping in final output.

## E — Qualification

- [ ] 337. Check branch origins, mappings and exception locations.
- [ ] 338. Execute Node, Bun and browser cases, strict packed consumers, upgrade and rollback.
- [ ] 339. Compare generated code and performance with 0.34; explain regressions against calibrated controls.

## F — Delivery

- [ ] 340. Update both documentation audiences, actual playground comparisons, example applications, release notes and approval evidence.

Measure avoidable tail wrappers separately from all wrappers. Proposed goals: 80% fewer IIFEs, 50% fewer redundant temporaries, 10% smaller affected JS and no material compressed-size or runtime regression. Do not remove required guards or hide cost in helpers to meet a target. Preserve all independent release gates.
