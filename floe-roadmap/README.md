# Floe roadmap

[Current tasks](TASKS.md) · [Measurements](BASELINE.md) · [Compatibility](COMPATIBILITY.md) · [0.25 results](https://github.com/cowgoesmeow/privfloe/tree/v0.25.0-privfloe.1/floe-roadmap)

Prioritize readable application code, predictable inference, TypeScript adoption and fast feedback. There is no 1.0 deadline. A missed stretch target guides the next round; it does not justify weakening compatibility or performance gates.

All fifteen tasks are integrated. The [qualification record](COMPATIBILITY.md#026-candidate) distinguishes local release checks from steps that require public assets. See [measurements](BASELINE.md#026-qualification) for the comparison with 0.25.

## Release sequence

| Release | Focus | Evidence to collect |
|---|---|---|
| 0.18 | Everyday usability | Migrate business logic, reduce annotations, improve records, error handling, editor feedback and repeat builds. Compare diagnostics and behavior on both valid and invalid inputs. |
| 0.19 | TypeScript interop and migration | Exercise real declarations, optional and nullable inputs, generic utilities, discriminated unions and actionable migration diagnostics. Compile strict callers and compare Node and Bun behavior. |
| 0.20 | Expressiveness and standard library | Audit pattern matching, guards and collection operations against application examples. Prefer existing syntax when it works. Check exhaustiveness, evaluation order, editor grammars and runtime parity. |
| 0.21 | Compiler and emitted JavaScript performance | Profile first and incremental work separately. Measure generated size, allocations and execution on representative programs. Preserve side effects, source maps and tree shaking. |
| 0.22 | Everyday usability and inference | Migrate application logic, reduce annotations and adapters, improve matching, diagnostics and warm checks. |
| 0.23 | Language ergonomics | Audit real programs; improve async, records, composition, collections and domain modelling across editor tools. |
| 0.24 | TypeScript ecosystem | Delegate JSX to existing tooling. Check typed boundaries, validation, framework integration, migration and runtime testing. |
| 0.25 | Semi-production readiness | Compare generated code with handwritten TypeScript, qualify cache safety, upgrade and rollback, and document support limits. |
| 0.26 | Everyday language and release reliability | Check inference, interop, failure handling and tools together in real applications. Rehearse clean installation and recovery. |

## 0.26 release decision

Plan for a long interval before the next release. A developer should be able to pin 0.26, build and debug an application, deploy its JavaScript and recover from a failed upgrade without needing an unreleased compiler. This is not a 1.0 freeze or a promise of ongoing support.

Start the [Wavelength rehearsal](https://github.com/cowgoesmeow/privfloe/issues/379) early. Use friction in real code to decide whether to improve inference, a standard-library operation, a diagnostic or an example. Prefer existing syntax and keep JSX and routing with framework tooling. Repeat the rehearsal on the final archives.

### Before approval

- **Correctness:** block on reproducible wrong code, crashes, hangs, lost edits, stale output or unexplained changes to accepted 0.25 source, public declarations or runtime behavior. Test feature combinations and rejected inputs, not just individual constructs. Check values, effects, failure identity and evaluation order through both JS and strict TS consumers.
- **Daily use:** build, format, test, edit, debug and recover a mixed project from a clean checkout. Check CLI and editor agreement, real dependency changes, stack traces and bounded memory during repeated edits. Run the website tutorials with the candidate.
- **Performance:** compare with the published 0.25 binary on the same host. Require all nine budgets; explain regressions and report all five stretch targets separately. Reject optimizations that change behavior.
- **Distribution:** test the packaged extension and all three CLI archives with checksums. Rehearse 0.25 → 0.26 → 0.25 with empty initial caches, a failed edit and an offline deployment rollback. Keep the old manifest, lockfile, compiler and application artifact together. Record guest and native evidence separately.
- **Decision:** record exact versions, commands, results, remaining limits and working alternatives in [compatibility](COMPATIBILITY.md) and [measurements](BASELINE.md). Require independent review of the final integrated head and explicit approval before publishing. Do not rely on a later patch to complete a supported workflow.

### After publication

Download the public assets afresh. Verify checksums, mise selection, VSIX installation and the live getting-started instructions. Keep a versioned recovery guide so the release can be used without following the development branch.

### Generic interop and editor distribution

Compile an unannotated identity function and an inferred generic variant wrapper with strict TypeScript callers ([#361](https://github.com/cowgoesmeow/privfloe/issues/361)). Check a generic variant wrapping a TypeScript call without losing its payload type or rejecting valid source ([#367](https://github.com/cowgoesmeow/privfloe/issues/367)). Verify both paths together, including incompatible payloads and qualified enum access.

Starting with 0.26, publish a versioned, platform-independent [VS Code extension](https://github.com/cowgoesmeow/privfloe/issues/371) with the three CLI archives on every public GitHub release. Include the VSIX in `SHA256SUMS`. Verify a clean install and upgrade against the mise-installed CLI, and document the `floe.serverPath` override. No marketplace account or bundled compiler should be required.

## Performance targets

| Median workload | Published 0.17 reference | Stretch target |
|---|---:|---:|
| First 1,000-file build | 266.04 ms | < 250 ms |
| Repeat 1,000-file build | 46.49 ms | < 30 ms |
| Warm 50-file check | 5.08 ms | < 4 ms |
| Editor burst peak RSS | 59.65 MiB | < 50 MiB |
| Dependency churn peak RSS | 104.06 MiB | < 90 MiB |

Each release uses a fresh previous-version control on the same host. Record ranges, regressions and failed attempts alongside gains in [measurements](BASELINE.md). Keep all nine mandatory budgets. The [0.26 comparison](BASELINE.md#026-qualification) met the repeat-build target at 25.44 ms. Keep the four remaining targets and watch both editor memory workloads.

## Recurring checks

Use a real downstream workspace and record what still requires workarounds. Check generated declarations with strict TypeScript and run consumers. Keep native installation evidence separate from Wine and QEMU. Production rollout and rollback require separate authorization.

For upgrades, keep the previous pin, lockfile, API snapshot and deployable output together. Install the published version with `mise install github:cowgoesmeow/floe-releases@VERSION`, verify the active `floe --version`, restart the language server and rebuild. Compare public APIs and run callers before switching. Restore application and compiler together if a check fails.
