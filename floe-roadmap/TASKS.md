# Floe 0.33 candidate — Trust the semantics

[Long-term roadmap](README.md) · [0.32 completed tasks](https://github.com/cowgoesmeow/privfloe/blob/v0.32.0-privfloe.1/floe-roadmap/TASKS.md) · [Compatibility contract](COMPATIBILITY.md)

**Deliverable:** A change to matching, evaluation or failure handling should fail a focused test if it violates a supported rule, even when generated code still type-checks. Start with the existing suites. Do not introduce a new test runner, rewrite the compiler or promise new syntax in this milestone.

## Candidate evidence

**C exit decision:** move the tested rules to maintenance on acceptance. The independent comparisons exposed three gaps: unrelated constructors, overlapping boolean arms rejected by strict TypeScript and optional booleans losing their payload type. The regressions below exercise all three. No additional syntax or runtime representation is required.

- [x] **288. Establish the semantic inventory and application baseline.** The [starting evidence](#288--starting-evidence-0320-privfloe1) records the control and prior gaps. The same storefront, confirmation, packed consumers and disposable Wavelength stages remain release checks.
- [x] **289. Verify pattern admissibility and bindings.** [Paired cases](../crates/floe-core/tests/pattern_admissibility.rs) assert offending spans, guard types and nested aliases. `Ready(n)` is legal on its union, not the extracted number. A rejected payload must not add a bogus guard error. [Array bindings](../crates/floe-core/tests/array_pattern_coverage.rs) distinguish elements and rest.
- [x] **290. Verify coverage and reachability independently.** [The oracle](../crates/floe-cli/tests/semantic_runtime/pattern_coverage_oracle.rs) compares 157 nonempty ordered subsets against hand-authored value sets for booleans, pairs and nested tagged records. A guarded arm cannot complete coverage. With guards both on and off, compare the selected arm in both outputs, including shadowed cases. Ranges and arrays have explicit boundary witnesses, not a finite proof. Floe has no general unreachable-arm diagnostic; selection is the observable contract.
- [x] **291. Verify single evaluation and ordering.** [Runtime traces](../crates/floe-cli/tests/semantic_runtime.rs) cover effectful subjects, getters, placeholder argument order, updates, short circuits and abrupt exits. Strict TypeScript plus Bun and emitted JavaScript plus Node must agree. Earlier boolean arms must not make a later comparison fail TS2367.
- [x] **292. Verify failure and suspension paths.** [Confirmation and collection](../crates/floe-cli/tests/build_interop/effects.rs) check result tags, rejection identity and exact traces. A rejected lookup cannot save or become a missing account. [Collection boundaries](../crates/floe-core/tests/collect_boundaries.rs) keep dependent work behind successful results.
- [x] **293. Verify value and absence semantics.** [Runtime cases](../crates/floe-core/tests/stdlib_audit_runtime.rs) distinguish own keys, inherited entries, holes and falsy values. Native callback traversal is intentional. A nullable lookup payload needs a distinct wrapper. [Strict callers](../crates/floe-core/tests/optional_import_boundary.rs) distinguish omitted fields from explicit clear and retain `false` with a `Record` import.
- [x] **294. Compare clean, incremental and editor answers.** The [same five dependency edits](../crates/floe-cli/tests/fixtures/semantic_edits.json) drive [CLI and LSP diagnostics](../tests/lsp/test_project_state.py) before save, after notification, after close and after repair. [Watch](../crates/floe-cli/tests/watch.rs) preserves the prior tree on failure and compares repaired output against clean builds in both modes.
- [x] **295. Make the evidence permanent.** [Local verification](../scripts/verify.sh) runs the executable suites; the LSP gate runs the editor cases. See [upgrade and rollback](COMPATIBILITY.md#033-upgrade-and-rollback) and [measurements](BASELINE.md). New lowering or pattern changes must extend the corresponding row.

**Boundary for T:** optional booleans and strict generated comparisons are supported. Trusted foreign inputs still require caller validation. The packed SDK cases do not establish parity for arbitrary TypeScript; direct, adapted and unsupported cases belong in the [next matrix](README.md#t--move-a-module-across-the-typescript-boundary).

For a bounded local replay after installing dependencies, run from the repository root:

```sh
cargo test --locked -p floe-core --test pattern_admissibility --test array_pattern_coverage
cargo test --locked -p floe --test semantic_runtime
cargo test --locked -p floe --test build_interop effects:: -- --include-ignored
cargo test --locked -p floe-core --test optional_import_boundary --test stdlib_audit_runtime -- --include-ignored
cargo test --locked -p floe --test watch semantic_dependency -- --include-ignored
cargo build --locked -p floe
python3 -m pytest tests/lsp/ --floe-bin=./target/debug/floe -k 'semantic_dependency or pattern'
```

## 288 · Starting evidence (0.32.0-privfloe.1)

The [selection and call rules](../docs/site/src/content/docs/docs/reference/semantics.md#selection-and-coverage) govern expected behavior. Do not infer a rule from today's emitted text.

| Rule | Existing evidence | Missing comparison |
|---|---|---|
| Admissibility and coverage | [Checker cases](../crates/floe-core/src/checker/tests.rs) reject tuple arity, shape, range and guard errors. [Array cases](../crates/floe-core/tests/array_pattern_coverage.rs) distinguish exact and rest lengths. | Binding types and precise editor locations inside nested patterns; independently enumerate finite inputs and selected arms. |
| Evaluate once in source order | [Conditionals](../crates/floe-cli/tests/semantic_runtime.rs) cover branch selection, including async branches. | Trace projections, call arguments and record updates together, including an abrupt exit. |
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
