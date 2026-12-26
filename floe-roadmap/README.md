# Floe roadmap

[Current tasks](TASKS.md) · [Measurements](BASELINE.md) · [Compatibility](COMPATIBILITY.md) · [0.25 results](https://github.com/cowgoesmeow/privfloe/tree/v0.25.0-privfloe.1/floe-roadmap)

Prioritize readable application code, predictable inference, TypeScript adoption and fast feedback. There is no 1.0 deadline. A missed stretch target guides the next round; it does not justify weakening compatibility or performance gates.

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
| 0.26 | TypeScript interop and editor distribution | Preserve generic types across TypeScript boundaries and ship the VS Code extension with every public release. |

## 0.26 acceptance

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

Each release uses a fresh previous-version control on the same host. Record ranges, regressions and failed attempts alongside gains in [measurements](BASELINE.md). Keep all nine mandatory budgets. The [0.25 comparison](BASELINE.md#025-qualification) missed all five stretch targets. Retain them, with repeat large builds and collection overhead as priorities.

## Recurring checks

Use a real downstream workspace and record what still requires workarounds. Check generated declarations with strict TypeScript and run consumers. Keep native installation evidence separate from Wine and QEMU. Production rollout and rollback require separate authorization.

For upgrades, keep the previous pin, lockfile, API snapshot and deployable output together. Install the published version with `mise install github:cowgoesmeow/floe-releases@VERSION`, verify the active `floe --version`, restart the language server and rebuild. Compare public APIs and run callers before switching. Restore application and compiler together if a check fails.
