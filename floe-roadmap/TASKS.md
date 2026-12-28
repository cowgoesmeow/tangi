# 0.38 · Everyday Floe

[Previous plan](https://github.com/cowgoesmeow/privfloe/blob/v0.37.0-privfloe.1/floe-roadmap/TASKS.md) · [Baseline](BASELINE.md) · [Long-term targets](README.md)

Priority: infer sync → async → sync chains from known callback and input types. Keep synchronous paths immediate, rejection distinct from domain errors and explicit promise payloads intact. Check skip paths, evaluation order, types and generated TypeScript together. Compare [Carbonteq Flow](https://github.com/carbonteq/fp/blob/main/docs/flow-spec.md) with native early returns; no runtime dependency. Array scheduling is a separate decision.

- [ ] A1 Infer async lifting throughout Result and Option chains
- [ ] A2 Emit idiomatic sequential TypeScript and verify effects
- [ ] A3 Support dot syntax and investigate array semantics
- [ ] A4 Implement native Flow-style workflows
- [ ] 1 Discarded callback arguments
- [ ] 2 Imported field inference
- [ ] 3 Imported types in generic impls
- [ ] 4 Generic Option soundness
- [ ] 5 Forward function references
- [ ] 6 Quoted object keys
- [ ] 7 Original-source TypeScript diagnostics
- [ ] 8 Parameter destructuring
- [ ] 9 Constant error replacement
- [ ] 10 Array collection construction
- [ ] 11 Nested pipe inference
- [ ] 12 Nullable match narrowing
- [ ] 13 Structural assignability
- [ ] 14 Contextual TS object literals
- [ ] 15 Optional readonly tuple and union interop
- [ ] 16 Public declarations and methods
- [ ] 17 Native web API usage
- [ ] 18 Actionable unsupported-type diagnostics
- [ ] 19 Formatter skip reasons
- [ ] 20 CLI diagnostic suggestions
- [ ] 21 Editor completions
- [ ] 22 Playground editor verification
- [ ] 23 Watch check test workflow
- [ ] 24 Mise mirror resilience
- [ ] 25 Persistent TypeScript reuse
- [ ] 26 Configured project cache
- [ ] 27 LSP allocation attribution
- [ ] 28 Maintained playground fixtures
- [ ] 29 Equivalent Floe and TS executions
- [ ] 30 Strict declarations, package and runtime verification
- [ ] 31 Disposable playground and Wavelength rehearsals
- [ ] 32 Documentation and examples

## Release decision

Retain the existing nine fast and sixteen calibrated budgets. Review each task and the complete tree independently. Verify native Linux and Kiri artifacts separately. Keep #439 (native Windows) and #440 (production owner) open. No promotion or publication without approval.
