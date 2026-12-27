# Floe 0.33 proposal — Trust the semantics

[Long-term roadmap](README.md) · [0.32 completed tasks](https://github.com/cowgoesmeow/privfloe/blob/v0.32.0-privfloe.1/floe-roadmap/TASKS.md) · [Compatibility contract](COMPATIBILITY.md)

**Deliverable:** A change to matching, evaluation or failure handling should fail a focused test if it violates a supported rule, even when generated code still type-checks. Start with the existing suites. Do not introduce a new test runner, rewrite the compiler or promise new syntax in this milestone.

## Order of work

- [ ] **288. Establish the semantic inventory and application baseline.** Map each family below to the [semantics reference](../docs/site/src/content/docs/docs/reference/semantics.md) and current tests. Identify untested combinations, conflicting rules and deliberate exclusions. Capture the [shared scenarios](README.md#shared-application-evidence) on 0.32 with their observable results and friction counts. Reuse completed coverage by reference. Resolve ambiguous expected behavior before implementing it.
- [ ] **289. Verify pattern admissibility and bindings.** Cover literals, numeric ranges, tuples, records, arrays, nested variants, aliases and guards. For each restriction pair a legal case with a minimally different rejected one. Assert the bound variable types, offending span and editor diagnostic. Extend the [array coverage suite](../crates/floe-core/tests/array_pattern_coverage.rs) and relevant checker tests.
- [ ] **290. Verify coverage and reachability independently.** After 289, enumerate booleans, small tagged unions and bounded products, including nested patterns. Compare first matching arms with coverage and unreachable-arm diagnostics. Include guards that can fail, overlapping ranges and exact versus rest array lengths. Use explicit boundary witnesses for unbounded domains; sampling does not prove exhaustiveness.
- [ ] **291. Verify single evaluation and ordering.** Trace effectful subjects, getters, call arguments, pipes with placeholders, record updates and short-circuit branches. Check exact order, counts and skipped branches in both emission paths. Include throws and early returns. Extend [conditional runtime coverage](../crates/floe-core/tests/conditional_runtime.rs).
- [ ] **292. Verify failure and suspension paths.** Build on 291 using [account confirmation](../examples/hono-api/src/confirm.fl). Cover synchronous and awaited success, absence, typed failure and rejected promises. Check `?` stops dependent effects, `collect` preserves independent failures in the documented order, and neither path returns a promise where a value is expected.
- [ ] **293. Verify value and absence semantics at boundaries.** Cross omitted, explicit `undefined`, `null`, `false`, zero, empty strings, sparse holes and inherited keys with supported operations. Check equality, membership, lookup, callback counts and optional-field conversion. Use [standard library runtime tests](../crates/floe-core/tests/stdlib_audit_runtime.rs) and strict TypeScript callers. Mark intentional platform differences explicitly.
- [ ] **294. Compare clean, incremental and editor answers.** Replay a representative failure from each family through an unsaved edit, save, dependency change, failed build and repair. Check CLI and LSP agree on saved source, stale diagnostics clear, failed builds preserve prior artifacts, and successful watch output matches a fresh build. Include TypeScript and JavaScript output and source locations.
- [ ] **295. Make the evidence permanent.** Ensure focused tests run under existing release commands, with a deterministic bounded subset for normal development. Retain minimized regressions and reproduction commands. Link each rule to evidence, document intentional changes and rollback, and record the [C exit decision](README.md#c--trust-the-semantics) and remaining TypeScript classifications. Do not declare a rule supported on the strength of a snapshot alone.

## Working agreement

288 precedes all implementation. Then 289 → 290, 291 → 292 and 293 can proceed independently. Bring their cases together in 294 before 295. Start each task by identifying what is already proven. If a counterexample reveals a separate root cause, give the fix its own tracked commit and regression rather than widening an unrelated task.

For each family record: **rule → accepted example → rejected or boundary example → expected value, trace or diagnostic → test location → result or explicit exclusion**. Keep the rule in the reference and the evidence in executable tests; do not copy source fixtures into a second catalog.

A confirmed wrong-code case blocks completion. A design question requires a decision, not a guessed golden output. New syntax, a larger library, SDK expansion and performance rewrites belong to later milestones unless required for correctness. Existing mandatory checks still apply. This is a planning document, not release authorization.

## 288 · Starting evidence (0.32.0-privfloe.1)

The [selection and call rules](../docs/site/src/content/docs/docs/reference/semantics.md#selection-and-coverage) govern expected behavior. Do not infer a rule from today's emitted text.

| Rule | Existing evidence | Missing comparison |
|---|---|---|
| Admissibility and coverage | [Checker cases](../crates/floe-core/src/checker/tests.rs) reject tuple arity, shape, range and guard errors. [Array cases](../crates/floe-core/tests/array_pattern_coverage.rs) distinguish exact and rest lengths. | Binding types and precise editor locations inside nested patterns; independently enumerate finite inputs and selected arms. |
| Evaluate once in source order | [Conditionals](../crates/floe-core/tests/conditional_runtime.rs) cover branch selection, including async branches. | Trace projections, call arguments and record updates together, including an abrupt exit. |
| Fail fast versus accumulate | [Confirmation](../crates/floe-cli/tests/build_interop/effects.rs) checks missing accounts and save failures. [Collect boundaries](../crates/floe-core/tests/collect_boundaries.rs) check both error positions. | A lookup rejection must not become a domain error. Check real suspension and subsequent effects through a strict caller. |
| Absence versus falsy payloads | [Library audit](../crates/floe-core/tests/stdlib_audit_runtime.rs) checks sparse traversal and lookup. | Compare actual callback traces and strict external consumers across omitted and explicit values. |
| Current source wins | [Watch](../crates/floe-cli/tests/watch.rs) checks output replacement. [Project state](../tests/lsp/test_project_state.py) checks foreign invalidation. | Replay the same language failures in overlays, on disk and through a repaired dependency in both build modes. |

### Application controls

Count explicit source casts and annotated callback parameters in the named Floe modules, not public signatures or generated code. These are counts, not a claim that every annotation is redundant.

- Storefront checkout: zero casts, four annotated reducer parameters and one trusted catalog import. Both storefronts return 200 and 4,680 cents after a 520-cent discount, or 422 for invalid orders. One Floe test and 18 integration tests passed. The unused `bags_2` warning remains a friction point.
- `confirm.fl`: zero casts and two explicit conversions from Option to Result. A missing account skips saving, ID zero survives, a missing save result means `expired`, and a rejected save escapes.
- Readings: zero casts and zero annotated callback parameters. The published compiler and Node report mean 22.0 for 18/22/26 and 5.0 at the two inclusive limits. Broken, out-of-range and empty batches produce distinct errors without a partial summary. Grouping and sorting are not part of this tutorial.
- Packed library and inference fixtures: zero source casts, one trusted SDK import each and zero annotated callback parameters. The consumer requires `next(41) === 42`, the `Ready` payload and generic identity; assigning a numeric callback result to `string[]` must fail.
- Wavelength: four disposable stages (install, upgrade, mixed and rollback) passed in the previous release. Count manual generation steps separately from compiler work in the next adoption comparison. No production rollout is inferred.
