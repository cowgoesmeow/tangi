# Floe 0.37.0-privfloe.1 — from library contracts to deployment

[Previous plan and evidence](https://github.com/cowgoesmeow/privfloe/tree/v0.36.0-privfloe.2/floe-roadmap) · [Roadmap](README.md) · [Measurements](BASELINE.md) · [Compatibility](COMPATIBILITY.md)

One workspace, one draft release PR to `dev`, one candidate. Each task gets its own commit and independent review. Extend this list when the audit identifies distinct work. Keep evidence for decisions to retain existing behavior. Do not tag or publish at checkpoints.

The [source audit](#source-audit) adds tasks 49–69. IDs are stable, not execution order. Start with 65–66 so the controls are trustworthy. Run the other findings alongside their owning milestones, then finish with 44–48. No finding below counts as a completed implementation or a benchmark result.

## Start together

- [x] 1. Pin the 0.36.0-privfloe.2 control, record host, toolchains and raw observations, and capture API snapshots for the shared workloads.
- [x] 2. Compare library idioms in Rust, Lisette, Gleam and TypeScript against checkout, confirmation and readings. Identify repeated work in the playground and authorized consumer copies.
- [x] 3. Audit the registry against runtime tests, signatures, generated code and editor help. Assign every missing or contradictory contract an owner and regression case.
- [x] 4. Compare a representative operation in Floe, native JavaScript and a compiler template. Measure bootstrap requirements, type fidelity, tree shaking, bundle bytes and runtime before deciding what to self-host.
- [x] 5. Identify native hosts for #439 and a willing production owner for #440. Record missing access early. No production changes without separate authorization.

## S — [Core library](README.md#s--finish-the-core-library)

Admit additions for a broken contract or the same nontrivial need in two applications. The examples below are questions to settle, not a list of mandatory new methods.

- [x] 6. Derive a coverage report from the existing registry. List signature, generics, callback, supported call forms, failure behavior, runtime dependencies and runnable example for each operation or document exclusions.
- [x] 7. Check direct, piped and receiver calls for consistent argument order, inference, evaluation count and diagnostics, including callbacks with effects.
- [x] 8. Exercise array indexing, grouping, partitioning and folds on empty, sparse and repeated inputs. Specify order and mutation guarantees.
- [x] 9. Test Map and Set equality, duplicates, iteration order and absent keys versus stored undefined values.
- [x] 10. Test Record operations with inherited keys, unusual property names and optional fields; compare strict TypeScript callers.
- [x] 11. Verify Option mapping, flattening and lazy defaults with zero, false, empty strings, null, undefined and nested options.
- [x] 12. Verify Result recovery, traversal, first-error and accumulation behavior with ordered failures and callback counts.
- [x] 13. Settle Promise sequencing, concurrent work, rejection versus typed failure and callback execution on early exit.
- [x] 14. Check Unicode indexing, splitting, regex state and malformed patterns against documented JavaScript behavior.
- [x] 15. Check numeric parsing and conversions with invalid input, signed zero, non-finite values and rounding boundaries.
- [x] 16. Demonstrate JSON parsing versus validation on malformed and incomplete payloads. Keep schema validation in existing libraries.
- [x] 17. Document URL encoding, HTTP failures, time zones and unavailable host APIs with portable adapters where needed.
- [x] 18. Implement admitted gaps in separate reviewed commits. Require strict TS consumption, inference, editor examples and runtime edge cases for each.
- [x] 19. Apply the implementation decision from task 4 only where it improves measured results. Check emitted calls for accidental copies, repeated evaluation and unused runtime code.
- [x] 20. Align search, hover, completions, site examples and LLM reference. Publish a list of replacements, deliberate omissions and remaining exceptions in the candidate docs.

## P — [Build and watch](README.md#p--meet-build-and-watch-budgets)

- [x] 21. Attribute first-build time and file counts to discovery, resolution, checking, TypeScript probes, emission and writes. Optimize the dominant measured stage.
- [x] 22. Measure unchanged rebuilds and warm checks. Prove a no-op preserves artifact contents and modification times.
- [x] 23. Separate private-body edits from public signature changes. Record the dependency set read, checked and emitted for each.
- [x] 24. Reduce work for shared-dependency watch edits. Verify diagnostics and declarations reach every affected package without unrelated rebuilds.
- [x] 25. Replay rename, deletion, dependency, config and lockfile changes. Compare files, diagnostics, declarations and runtime results against a clean build.
- [x] 26. Inject a failed build, preserve the last successful output, then verify recovery removes obsolete artifacts.
- [x] 27. Measure emitted runtime, startup and bundle size independently of compiler throughput. Reject optimizations that shift cost or change effects.
- [x] 28. Report first and repeat 1,000-file builds, warm 50-file checks and shared watch edits against the [numerical targets](README.md#performance-targets). Record rejected tradeoffs.

## L — [Editor responsiveness and correctness](README.md#l--bound-editor-cost-and-stale-state)

- [x] 29. Profile 1, 16 and 64 open documents, typing bursts, churn and idle. Separate live trees, text, indexes and queued work from allocator retention.
- [x] 30. Reduce redundant analysis and cancellation lag. Measure time to correct diagnostics after a burst, not just request throughput.
- [x] 31. Bound retained state across repeated close, reopen and idle cycles without rechecking the whole workspace on every keystroke.
- [x] 32. Replay unsaved edits, dependency close, rename, delete, restart and nested roots. Check current completion, hover, definitions, references and CLI diagnostic parity on save.
- [x] 33. Reject obsolete formatting, quick fixes and late task results; exercise out-of-order responses and changed document versions.
- [x] 34. Verify actual Neovim attachment, parser, completion and tasks for standalone files, wrappers, sibling changes and different pins. Require one owning client.
- [x] 35. Repeat the workflow in VS Code with a fresh and upgraded VSIX profile. Verify restart and rollback.
- [x] 36. Report peak RSS, dependency churn, burst and worst-edit results against the same target policy as P. Record residual costs and reopening triggers.

## A — [Adoption and recovery](README.md#a--prove-adoption-and-recovery)

- [x] 37. Install with mise in a clean environment. Add one module to an existing TypeScript application and a library using only documented steps. Count manual steps and identify cache and output ownership.
- [x] 38. Verify imports, ESM exports, declaration lookup and opt-in `./helpers` without adding helpers to the root entry point.
- [x] 39. Debug a mixed-language failure through source maps and stack traces. Build in isolation and run the deployed artifact without compiler or producer source.
- [x] 40. Rehearse a breaking edit and compatible upgrade. Restore the previous compiler, lockfile, API snapshot and artifact and assert actual application behavior.
- [x] 41. Run playground, example apps and authorized disposable consumer rehearsals. Record supported combinations and limits, including existing framework and napi-rs ownership.
- [ ] 42. **Blocked on native ARM64 and Windows hosts.** For [#439](https://github.com/cowgoesmeow/privfloe/issues/439), capture staged native Linux x64, Linux ARM64 and Windows x64 install, upgrade and rollback. Record Kiri results separately; repeat published downloads only after release approval and publication.
- [ ] 43. **Blocked on a production owner and explicit authorization.** For [#440](https://github.com/cowgoesmeow/privfloe/issues/440), agree owner, success criteria, stop conditions and rollback before any authorized production rehearsal. Record real results separately from disposable tests.

## One integrated qualification

- [x] 44. Finalize version references, migration notes, generated docs, site playground and release notes. Check every example against the candidate.
- [x] 45. Run the [candidate gates](../.claude/skills/floe-release/references/candidate.md) on the combined head: compiler, LSP, grammars, editors, packages, browsers, examples and mixed consumers.
- [x] 46. Run all nine fast and 16 calibrated budgets on stripped binaries against 0.36. Retain raw results and first failures. Require two comparable runs for stretch claims and explicit disposition of misses.
- [x] 47. Verify all three archives, VSIX pins, compatibility and rollback. Compare locally packaged and clean-source hashes before tagging.
- [x] 48. Review the exact integrated head independently, resolve findings and reverify. Report evidence by milestone, unresolved external dependencies and upgrade risks. Stop for explicit release approval.

If native hosts or production authorization are missing, mark the affected work blocked and keep the issue open. Do not count simulations as native or production evidence. Neither a 0.37 release nor this plan authorizes an RC.

### Integrated review and release decision

Independent review of `51f24c1b` found five issues. The reviewer rechecked all five against `97446ac7`: explicit JSON utility arguments, startup with a broken package link, link retargeting, inherited JSONC settings and late external overlay membership. The subsequent installer hash update was checked against rebuilt binaries and a clean-source matrix. No open findings from that review.

- **Library:** the strict boundary and snapshot run passed 55 tests. Untyped JSON parsing yields unknown; an explicit parse type is an assertion, not input validation. Check downstream assumptions about callback results and optional values.
- **Build:** semantic checks, publication recovery, watch comparisons and strict emitted-body checks passed. Configured repeats may still perform full semantic work. See [measurements](BASELINE.md#037-qualification) for the initial timing miss and longer pass.
- **Editors:** 736 Python LSP tests, 237 server unit tests, four protocol checks and 32 VS Code checks passed. Installed profiles passed upgrade and rollback. Stale requests may need a fresh response after an edit.
- **Adoption:** [staged assets and consumers](COMPATIBILITY.md#037-staged-matrix) passed locally. The two remaining unchecked tasks need external participants. Neither native ARM64 and Windows signoff nor a production rollout is implied.

The 25 regression budgets passed; all eight stretch goals remain open. Accepting residual costs, merging and publishing require explicit approval.

## Source audit

Static review against `2a2c04ad` (compiler unchanged from 0.36.0-privfloe.2). Reproduce the suspected failures before changing behavior. Where an existing test already proves the contract, extend it only for the missing case.

### S: values crossing the JavaScript boundary

- [x] 49. **Callback values (7).** The checker instantiates stdlib callbacks (`crates/floe-core/src/checker/expr.rs:5069`); bare member emission is unresolved (`crates/floe-core/src/codegen/tests.rs:3749`). Compare `Array.map(xs, String.trim)` with a lambda, local function and callback factory in direct, piped and partial calls. Require strict TS and runtime parity or an explicit diagnostic. Count factory evaluations separately from invocations.
- [x] 50. **Regex captures (14).** `crates/floe-core/src/stdlib/regex.rs:32` promises strings for all slots. Preserve the unmatched slot in `/(a)?b/` on `"b"` and distinguish it from an empty capture and no match. Check declarations, both call forms and global regex state.
- [x] 51. **JSON output (16).** `crates/floe-core/src/stdlib/json.rs:8` promises a string for every input. Account for native `undefined` results and exceptions. Exercise `None`, `Some(0)`, functions, absent object and array entries, and circular foreign values. Verify the supported contract in a strict caller.
- [x] 52. **Sparse Result inputs (8, 12).** `crates/floe-core/src/stdlib/result.rs:24–28` mixes `for...of` and `forEach`. Compare all, any, values, partition and collect with leading and interior holes, inherited indices and an error before a hole. Specify visits and termination separately for each operation.
- [x] 53. **Pipe suggestions (7, 20).** The bare fallback uses the first registered name (`crates/floe-core/src/checker/expr.rs:4811`); LSP deduplicates names (`crates/floe-lsp/src/lib.rs:1672`). Apply actual `fromArray` completions to numbers and pairs. Require viable Map/Set qualification or clear ambiguity, preserve local shadowing and run the inserted expression.
- [x] 54. **Representable absence (9, 11).** Reconcile identity `Option.flatten` (`crates/floe-core/src/stdlib/option.rs:20`) with `check_erased_payload` (`crates/floe-core/src/checker/type_resolve.rs:366`). Test explicit and inferred nesting, flatMap, and membership versus lookup when a value is undefined. Remove unreachable recommendations; retain present null.

For 4 and 19 compare `Option.values` with a generic Floe `Array.filterMap` composition and a shared TS helper at zero, one and many call sites. Preserve null and count effects. For 2 use the [application traces](APPLICATIONS.md): checkout accumulates contact errors, readings stops at the first failure, and confirmation must not turn a rejected promise into a domain error. Keep these policies distinct.

### P: work done versus files written

- [x] 55. **Attribute cache and emit cost (21–23).** Time the actual 1,000-file JS fixture. Include cache inventory, bytes hashed, ownership checks and publication outside compiler phases (`crates/floe-cli/src/build_cache.rs:367`). Separate Floe rechecks from reverse-edge selection (`crates/floe-cli/src/emit.rs:170`), native project diagnostics, JS/declaration emission, maps and writes. Compare standalone hits, rejection reasons and configured projects. Report unattributed time.
- [x] 56. **Multi-package watch (24).** `scripts/performance-scale.ts:38–49` times a body edit and checks one executed dependent. Keep that calibration unchanged. Add a diamond with two packages, a transitive re-export and an unrelated package. Compare exact diagnostics, declarations, both consumers and unrelated work against clean builds for body edits, broken signatures and repairs.
- [x] 57. **Watch configuration (25).** Preserve startup scope (`crates/floe-cli/tests/watch.rs:655`). Compare a running session with its original explicit source, destination and emit mode. Assert no writes to the new destination until restart; then compare against the new implicit configuration. Test live dependency changes separately.
- [x] 58. **Publication recovery (26).** Go beyond the semantic failure at `crates/floe-cli/tests/watch.rs:507`. Rename into a destination containing a foreign file. Require unchanged foreign bytes, manifest and last good outputs. Resolve the collision and trigger recovery without restarting; verify pruning, maps, declarations and runtime.
- [x] 59. **Supplemental timing (27–28).** Reuse `scripts/performance-baseline.ts:110` for matched warm 50-file CLI checks without a daemon. The generated benchmark imports before timing (`scripts/generated-performance.mjs:41`). Measure fresh-process import and first call separately against an identical host control, including an effect trace.

### L: overlapping edits and project ownership

- [x] 60. **Reference snapshots (30–32).** `crates/floe-lsp/src/handlers.rs:267–308` resolves a span before awaiting discovery; `crates/floe-lsp/src/refactor.rs:80–122` analyzes with cancellation disabled. Pause a nonlocal scan, move the definition or change a closed importer, then require current locations or cancellation. Bound outstanding workers and retained trees after repeated cancellations.
- [x] 61. **Unimported providers (32).** Compare dependency waits (`crates/floe-lsp/src/lib.rs:1105`) with open export discovery (`crates/floe-lsp/src/completion/workspace.rs:410`). Hold analysis after an unsaved rename. Require current auto-import and pipe suggestions in a non-importing sibling, then close without saving and verify disk results.
- [x] 62. **Linked inputs (33–35).** Task invalidation is root-scoped (`editors/neovim/lua/floe/commands.lua:60`, `editors/vscode/src/extension.ts:305`). Delay a check and edit a linked sibling or closed dependency on disk. Neither editor may publish stale success, Problems or quickfix entries. An unrelated sibling must not discard a valid result.
- [x] 63. **Compiler ownership (35).** VS Code keys clients by folder, with one empty key for standalone files, but resolves tasks from the package (`editors/vscode/src/extension.ts:100,170,325`). Open two standalone projects and two nested packages with different compatible pins. Verify LSP and task path/version agreement after restart and rollback.
- [x] 64. **Fan-out and lifetime (29–31, 36).** Add an overlapping workload beside the separate calibrated runs (`scripts/qualify-performance.ts:37–46`). Alternate valid and invalid final edits during linked and unrelated TS/JSON writes at 1, 16 and 64 buffers. Count analyses and publications by root; time the correct final diagnostics. Sample workers, live allocations and RSS after repeated close/reopen and idle cycles.

### A: evidence that distinguishes real upgrades from migration

- [x] 65. **Current control (1, 40–41).** Advance the verified archive pins in `scripts/verify-compatibility.sh:6,36–41` to 0.36.0-privfloe.2. The starter already uses `struct Greeting`; `scripts/verify-deployment.sh:32` invokes a migration that rejects it (`crates/floe-cli/src/migrate_035.rs:55`). Update `scripts/verify-floe-test.sh:7,29` and `scripts/verify-wavelength.sh:7,122` for current sources. Prove a normal upgrade preserves structural aliases and source bytes. Keep the one-time conversion in a separate original-source fixture, including the legacy Kiri path. Exercise a frozen 0.36 package with methods, internal bindings and a strict external caller through rollback.
- [x] 66. **Authentic editor upgrade (35, 47).** Without explicit overrides `scripts/verify-vsix.ts:29–45` can label today's code as 0.34 and reuse the candidate CLI. Require the verified published 0.36.101 VSIX and matching 0.36.0-privfloe.2 CLI for release checks. Reject missing or mismatched controls. Distinguish a fresh candidate install from same-profile upgrade and rollback; check the running server version as well as extension metadata.
- [x] 67. **Clean matrix publication (47).** `scripts/build-matrix.sh:64–70` merges files into an existing directory before verification, while `scripts/verify-release-assets.ts:15–17` requires an exact set. Start with the prior versioned VSIX present. Validate the staged set before replacing owned artifacts; a failed check must leave the previous complete set and unrelated files intact.
- [x] 68. **Existing applications (37, 41).** Run the separate `verify:adoption` gate explicitly. `scripts/verify-refresh.ts:20–21` selects only new apps; cover existing React and TanStack apps created by `scripts/verify-react.ts:17–32` through their public imports, including edit, error and recovery. Keep the template and package checks.
- [x] 69. **Native staging (42).** Add staged checksummed install and failed-edit recovery alongside the published-only fresh builds in `scripts/verify-native.mjs:24–39`. Check the last good output after failure and repaired behavior before rollback. Record host provenance separately from Kiri.