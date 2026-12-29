# 0.38 · Everyday Floe

[Previous plan](https://github.com/cowgoesmeow/privfloe/blob/v0.37.0-privfloe.1/floe-roadmap/TASKS.md) · [Baseline](BASELINE.md) · [Long-term targets](README.md)

Priority: infer sync → async → sync chains from known callback and input types. Keep synchronous paths immediate, rejection distinct from domain errors and explicit promise payloads intact. Check skip paths, evaluation order, types and generated TypeScript together. Compare [Carbonteq Flow](https://github.com/carbonteq/fp/blob/main/docs/flow-spec.md) with native early returns; no runtime dependency. Array scheduling is a separate decision.

- [x] A1 Infer async lifting throughout Result and Option chains
- [x] A2 Emit idiomatic sequential TypeScript and verify effects
- [x] A3 Support dot syntax and investigate array semantics
- [x] A4 Implement native Flow-style workflows
- [x] 1 Discarded callback arguments
- [x] 2 Imported field inference
- [x] 3 Imported types in generic impls
- [x] 4 Generic Option soundness
- [x] 5 Forward function references
- [x] 6 Quoted object keys
- [x] 7 Original-source TypeScript diagnostics
- [x] 8 Parameter destructuring
- [x] 9 Constant error replacement
- [x] 10 Array collection construction
- [x] 11 Nested pipe inference
- [x] 12 Nullable match narrowing
- [x] 13 Structural assignability
- [x] 14 Contextual TS object literals
- [x] 15 Optional readonly tuple and union interop
- [x] 16 Public declarations and methods
- [x] 17 Native web API usage
- [x] 18 Actionable unsupported-type diagnostics
- [x] 19 Formatter skip reasons
- [x] 20 CLI diagnostic suggestions
- [x] 21 Editor completions
- [x] 22 Playground editor verification
- [x] 23 Watch check test workflow
- [x] 24 Mise mirror resilience
- [x] 25 Persistent TypeScript reuse
- [x] 26 Configured project cache
- [x] 27 LSP allocation attribution
- [x] 28 Maintained playground fixtures
- [x] 29 Equivalent Floe and TS executions
- [x] 30 Strict declarations, package and runtime verification
- [x] 31 Disposable playground and Wavelength rehearsals
- [x] 32 Documentation and examples

## What changed

- A mapper with a known promise return lifts the container. Dot calls, pipes and direct calls share the same rule; `.map(fetch).map(normalize).map(save)` has one outer promise. A returned rejection is not an `Err`. A skipped branch still returns a promise; an explicit `Ok(promise)` still carries data. Arbitrary generic callbacks with an unknown effect require a concrete contract.
- [Carbonteq Flow](https://github.com/carbonteq/fp/blob/main/docs/flow-spec.md) motivates local, sequential binding. Floe uses `flow { … }` and `?` rather than a second generator protocol. A bind accepts Result, Option or a promise of either. The block infers its possible errors, including `{ kind: "UnwrappedNone" }` for absence. A plain final expression becomes the success value. Use `collect` for independent errors, not for dependent work.
- The first async transformation starts on the selected track. Subsequent promise continuations preserve ordering, including observable microtasks. An entire async flow can become an ordinary async function. Embedded flows and throwing default arguments keep the boundary where the source puts it. No generator library or runtime package is needed.
- `Array.map` still returns an array of promises for an async mapper. Choosing concurrency is a separate application decision. An unconstrained generic `Some<T>` still cannot distinguish `undefined` from absence; use a tagged enum for generic presence. Null remains data.
- For upgrades, read [the migration notes](../site/src/content/docs/start.md) and [the paired examples](../site/src/content/docs/language/errors.md). Recheck callers that previously stored a callback's promise inside Result or Option. Update the CLI, editor and parser together.

## Evidence and decisions

- The [checkout fixture](../tests/everyday/) compiles a public entry point and checks strict declaration consumers and equivalent TypeScript and Floe behavior on Node and Bun. Real playground tests, editor requests and Wavelength upgrade/rollback run on disposable copies.
- Fresh TypeScript emit sessions took 1.07–1.13 s per six edits versus 1.11–1.18 s for retained sessions. Keep fresh sessions: this experiment found no benefit worth the invalidation risk. A separate twelve-module cached build with self-contained compiler options went from 740–803 ms to 44–46 ms. This is a cache hit, not a cold-build claim.
- Keep check and test watches independent. Node and Bun rehearsals distinguish a semantic failure from a failing assertion and verify recovery without restarting. Use direct GitHub metadata when a newly published version predates the mise mirror.
- The opt-in [Linux allocation probe](../scripts/lsp-retained-allocations.py) attributes requested live bytes, not RSS. With 64 documents × 16 functions and four edits per document, the candidate held 3.93 MB open, 4.28 MB after edits and 0.28 MB after close. The 0.37 control measured 3.93, 4.28 and 0.27 MB. Typed trees, references and index capacity dominate while open; adding a binding crosses a vector capacity boundary. There was no evidence of retained document histories after close.

## Release decision

Independent task and integrated reviews covered compiler source through `1f97432643ae` and installer pins through `51f6d8289b09`. Regressions include await precedence, effect propagation in pipe arguments, implicit async arrows, falling through a failed receiver, local completion, promise adoption and source-order visibility. Module initialization checks follow resolved, eager direct calls and omitted defaults. They do not prove safety of arbitrary callbacks, conditional branches or asynchronous control flow.

The local gate passed, including strict generated code, Node, Bun, Chromium pages/workers, editor startup and rollback. Additional coverage: 2,254 core and boundary tests, 79 ignored interop and snapshot cases, 742 Python LSP cases, 241 Rust LSP tests, four protocol checks, 29 guide examples and six homepage examples. See [measurements](BASELINE.md#038-qualification) and [staged assets](COMPATIBILITY.md#038-candidate--staged-artifacts). No promotion or publication without approval.
