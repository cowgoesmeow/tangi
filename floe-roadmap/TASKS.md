# Floe 0.37.0-privfloe.1 — from library contracts to deployment

[Previous plan and evidence](https://github.com/cowgoesmeow/privfloe/tree/v0.36.0-privfloe.2/floe-roadmap) · [Roadmap](README.md) · [Measurements](BASELINE.md) · [Compatibility](COMPATIBILITY.md)

One workspace, one draft release PR to `dev`, one candidate. Each task gets its own commit and independent review. Extend this list when the audit identifies distinct work. Keep evidence for decisions to retain existing behavior. Do not tag or publish at checkpoints.

## Start together

- [ ] 1. Pin the 0.36.0-privfloe.2 control, record host, toolchains and raw observations, and capture API snapshots for the shared workloads.
- [ ] 2. Compare library idioms in Rust, Lisette, Gleam and TypeScript against checkout, confirmation and readings. Identify repeated work in the playground and authorized consumer copies.
- [ ] 3. Audit the registry against runtime tests, signatures, generated code and editor help. Assign every missing or contradictory contract an owner and regression case.
- [ ] 4. Compare a representative operation in Floe, native JavaScript and a compiler template. Measure bootstrap requirements, type fidelity, tree shaking, bundle bytes and runtime before deciding what to self-host.
- [ ] 5. Identify native hosts for #439 and a willing production owner for #440. Record missing access early. No production changes without separate authorization.

## S — [Core library](README.md#s--finish-the-core-library)

Admit additions for a broken contract or the same nontrivial need in two applications. The examples below are questions to settle, not a list of mandatory new methods.

- [ ] 6. Derive a coverage report from the existing registry. List signature, generics, callback, supported call forms, failure behavior, runtime dependencies and runnable example for each operation or document exclusions.
- [ ] 7. Check direct, piped and receiver calls for consistent argument order, inference, evaluation count and diagnostics, including callbacks with effects.
- [ ] 8. Exercise array indexing, grouping, partitioning and folds on empty, sparse and repeated inputs. Specify order and mutation guarantees.
- [ ] 9. Test Map and Set equality, duplicates, iteration order and absent keys versus stored undefined values.
- [ ] 10. Test Record operations with inherited keys, unusual property names and optional fields; compare strict TypeScript callers.
- [ ] 11. Verify Option mapping, flattening and lazy defaults with zero, false, empty strings, null, undefined and nested options.
- [ ] 12. Verify Result recovery, traversal, first-error and accumulation behavior with ordered failures and callback counts.
- [ ] 13. Settle Promise sequencing, concurrent work, rejection versus typed failure and callback execution on early exit.
- [ ] 14. Check Unicode indexing, splitting, regex state and malformed patterns against documented JavaScript behavior.
- [ ] 15. Check numeric parsing and conversions with invalid input, signed zero, non-finite values and rounding boundaries.
- [ ] 16. Demonstrate JSON parsing versus validation on malformed and incomplete payloads. Keep schema validation in existing libraries.
- [ ] 17. Document URL encoding, HTTP failures, time zones and unavailable host APIs with portable adapters where needed.
- [ ] 18. Implement admitted gaps in separate reviewed commits. Require strict TS consumption, inference, editor examples and runtime edge cases for each.
- [ ] 19. Apply the implementation decision from task 4 only where it improves measured results. Check emitted calls for accidental copies, repeated evaluation and unused runtime code.
- [ ] 20. Align search, hover, completions, site examples and LLM reference. Publish a list of replacements, deliberate omissions and remaining exceptions in the candidate docs.

## P — [Build and watch](README.md#p--meet-build-and-watch-budgets)

- [ ] 21. Attribute first-build time and file counts to discovery, resolution, checking, TypeScript probes, emission and writes. Optimize the dominant measured stage.
- [ ] 22. Measure unchanged rebuilds and warm checks. Prove a no-op preserves artifact contents and modification times.
- [ ] 23. Separate private-body edits from public signature changes. Record the dependency set read, checked and emitted for each.
- [ ] 24. Reduce work for shared-dependency watch edits. Verify diagnostics and declarations reach every affected package without unrelated rebuilds.
- [ ] 25. Replay rename, deletion, dependency, config and lockfile changes. Compare files, diagnostics, declarations and runtime results against a clean build.
- [ ] 26. Inject a failed build, preserve the last successful output, then verify recovery removes obsolete artifacts.
- [ ] 27. Measure emitted runtime, startup and bundle size independently of compiler throughput. Reject optimizations that shift cost or change effects.
- [ ] 28. Report first and repeat 1,000-file builds, warm 50-file checks and shared watch edits against the [numerical targets](README.md#performance-targets). Record rejected tradeoffs.

## L — [Editor responsiveness and correctness](README.md#l--bound-editor-cost-and-stale-state)

- [ ] 29. Profile 1, 16 and 64 open documents, typing bursts, churn and idle. Separate live trees, text, indexes and queued work from allocator retention.
- [ ] 30. Reduce redundant analysis and cancellation lag. Measure time to correct diagnostics after a burst, not just request throughput.
- [ ] 31. Bound retained state across repeated close, reopen and idle cycles without rechecking the whole workspace on every keystroke.
- [ ] 32. Replay unsaved edits, dependency close, rename, delete, restart and nested roots. Check current completion, hover, definitions, references and CLI diagnostic parity on save.
- [ ] 33. Reject obsolete formatting, quick fixes and late task results; exercise out-of-order responses and changed document versions.
- [ ] 34. Verify actual Neovim attachment, parser, completion and tasks for standalone files, wrappers, sibling changes and different pins. Require one owning client.
- [ ] 35. Repeat the workflow in VS Code with a fresh and upgraded VSIX profile. Verify restart and rollback.
- [ ] 36. Report peak RSS, dependency churn, burst and worst-edit results against the same target policy as P. Record residual costs and reopening triggers.

## A — [Adoption and recovery](README.md#a--prove-adoption-and-recovery)

- [ ] 37. Install with mise in a clean environment. Add one module to an existing TypeScript application and a library using only documented steps. Count manual steps and identify cache and output ownership.
- [ ] 38. Verify imports, ESM exports, declaration lookup and opt-in `./helpers` without adding helpers to the root entry point.
- [ ] 39. Debug a mixed-language failure through source maps and stack traces. Build in isolation and run the deployed artifact without compiler or producer source.
- [ ] 40. Rehearse a breaking edit and compatible upgrade. Restore the previous compiler, lockfile, API snapshot and artifact and assert actual application behavior.
- [ ] 41. Run playground, example apps and authorized disposable consumer rehearsals. Record supported combinations and limits, including existing framework and napi-rs ownership.
- [ ] 42. For [#439](https://github.com/cowgoesmeow/privfloe/issues/439), capture staged native Linux x64, Linux ARM64 and Windows x64 install, upgrade and rollback. Record Kiri results separately; repeat published downloads only after release approval and publication.
- [ ] 43. For [#440](https://github.com/cowgoesmeow/privfloe/issues/440), agree owner, success criteria, stop conditions and rollback before any authorized production rehearsal. Record real results separately from disposable tests.

## One integrated qualification

- [ ] 44. Finalize version references, migration notes, generated docs, site playground and release notes. Check every example against the candidate.
- [ ] 45. Run the [candidate gates](../.claude/skills/floe-release/references/candidate.md) on the combined head: compiler, LSP, grammars, editors, packages, browsers, examples and mixed consumers.
- [ ] 46. Run all nine fast and 16 calibrated budgets on stripped binaries against 0.36. Retain raw results and first failures. Require two comparable runs for stretch claims and explicit disposition of misses.
- [ ] 47. Verify all three archives, VSIX pins, compatibility and rollback. Compare locally packaged and clean-source hashes before tagging.
- [ ] 48. Review the exact integrated head independently, resolve findings and reverify. Report evidence by milestone, unresolved external dependencies and upgrade risks. Stop for explicit release approval.

If native hosts or production authorization are missing, mark the affected work blocked and keep the issue open. Do not count simulations as native or production evidence. Neither a 0.37 release nor this plan authorizes an RC.