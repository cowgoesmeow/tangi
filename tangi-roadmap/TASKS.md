# 0.52.0 · From Tangi source to working TypeScript consumers

[Roadmap](README.md) · [Decisions and simplification review](BEAGLE.md) · [0.51.0 plan](https://github.com/cowgoesmeow/tangi/blob/v0.51.0/tangi-roadmap/TASKS.md) · [Performance baseline](BASELINE.md)

Planning scope, not shipped behavior. The eleven decisions in BEAGLE.md govern this cycle. Group work by shared compiler responsibility, not one implementation per friction point. Keep the existing backend, package exports and ordinary JS runtime. Planning does not authorize publication.

## Implementation order

- [ ] **B1 · Establish controls.** Reproduce the two foreign numeric field failures, filtered literal widening, overload precision, class identity and stale output scenarios with minimal public fixtures. Compare against 0.51.0. Distinguish historical plugin observations from reproduced pure-package failures. Keep application sources outside this repository.
- [ ] **B2 · Resolve once (05, 08, 10).** Retain foreign types and intermediate results in the checker. Establish a checked public contract before optimization, shared by editor, declaration emission and incremental checking. Exercise generic defaults, constraints, NoInfer, incomplete builder chains and strict TS consumers before layering syntax on top.
- [ ] **B3 · Check runtime contracts (01, 02, 06, 07, 08).** Implement struct contracts, class identity and privacy; share runtime test rules across expressions, matches and catches. Derive overloads from checked arms. Verify native errors, rethrows, contract drift, guards, private storage and redaction in executed JS and declarations. Add configurable known-exception warnings, not checked exceptions.
- [ ] **B4 · Align platform behavior (03, 04, 09).** Audit native names, mutating calls, iterables and time APIs. Exercise ordering, cleanup, cancellation and recovery in ordinary application code. Document breaking replacements with before/after examples. Do not introduce keyed concurrency APIs.
- [ ] **B5 · Deliver the public API (10).** Emit equivalent declarations across modes, declaration maps, default public return lint and safe fixes. Compare positive and negative TS consumers, runtime behavior and navigation from TSX into Tangi. Verify generated and reexported members, not just top-level functions.
- [ ] **B6 · Make builds reliable across packages (11).** Extend existing sessions, caches, watch and doctor. Check cold, warm and clean-build equivalence through edits, stale declarations, failed builds, recovery, removal and renames. Compare work performed, elapsed time and retained memory against the control. No process supervisor.
- [ ] **B7 · Qualify together.** For each language change deliver formatter, grammars, snippets, LSP operations, examples, human tutorials and precise agent references in the same change. Test combinations, including optimized/unoptimized execution, fix idempotence, package exports and build explanations. Run the external comparison below and record residual friction before claiming success.

## External acceptance

Use a fresh disposable Beagle workspace, manual edits and package exports. Compare the original TS behavior and 0.51 pure-package layout. Do not count moving TypeScript between packages as translating it. Report remaining host/application code by responsibility, workaround removals, regressions and untested paths. No migration CLI, application source copies here, database or live Discord dependency.

The 0.51 experiment had 69 Tangi core files and 42 host plus 96 application TS files. Its service-free controls included 586 package tests, 35 script checks, 1,150 roster cases, 458 selected server tests, 5,671 behavioral comparisons and 510 bidirectional public shape comparisons with remapped owners. Recreate comparisons with documented inputs; these counts describe the old run, not new results or proof of effect ordering. Add explicit failure, cancellation, timer and shutdown traces. Retest frontend and standalone builds, schema compilation and package navigation. Record unavailable evidence rather than treating it as passing.
