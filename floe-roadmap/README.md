# Floe roadmap

[Tasks](TASKS.md) · [Measurements](BASELINE.md) · [Previous release](https://github.com/cowgoesmeow/privfloe/tree/v0.12.0-privfloe.1/floe-roadmap)

## 0.13.0-privfloe.1 — qualify the 1.0 contracts

Prioritize soundness at module and TypeScript boundaries, actionable diagnostics and production validation over new syntax. Exercise migration against real packages and an isolated downstream workload. Freeze features for 1.0-rc.1 only when compatibility, installation and production evidence support it. An unresolved correctness or platform gap blocks qualification; a missed stretch goal alone does not.

## Upgrading from 0.12

Keep the previous binary and generated application until the new build and consumer tests pass. See [compatibility and rollback](COMPATIBILITY.md) for the public contracts and remaining RC blockers.

- Use the exact version in mise. Rebuild generated declarations and check downstream callers, particularly projects with `exactOptionalPropertyTypes` and `noUncheckedIndexedAccess`. A missing field and a present `undefined` are different inputs.
- Rebuild record producers and consumers together. Omitting a defaulted field can load the defining module at runtime. Check browser builds for server-only dependencies; move shared defaults into a portable module or supply the field explicitly.
- If an imported result is unsupported, the diagnostic now names the construct. Convert it in a typed adapter; `trusted` does not change the type.
- `floe migrate` accepts unaliased local `export type { Name }` lists for supported declarations. Keep mixed or renamed exports in a TypeScript facade. See the [migration experiments](../experiments/terminal-width/README.md) for examples and limits.
- Treat compiler messages as guidance, not a string API. Named argument spelling suggestions now exclude occupied slots. Changes requiring an argument value or a decision about error handling remain manual.

## Performance targets

| Workload | 0.12 median | Stretch goal |
|---|---:|---:|
| First 50-file build | 52.23 ms | ≤ 45 ms |
| Repeat 50-file build | 11.85 ms | ≤ 10 ms |
| First 1,000-file build | 404.58 ms | ≤ 350 ms |
| Repeat 1,000-file build | 55.12 ms | ≤ 45 ms |
| Warm 50-file check | 10.20 ms | ≤ 8 ms |
| Default 50-file tests | 57.93 ms | ≤ 50 ms |
| Concurrent editor update | 1.04 ms | ≤ 0.75 ms |
| Editor burst peak RSS | 68.68 MiB | ≤ 55 MiB |
| Warm local edit (p95) | 2.08 ms | ≤ 1.75 ms |

Use a fresh 0.12 control on the same host for [release budgets](BASELINE.md#release-budgets). Compare service and standalone requests separately, including worker memory. Report regressions even when budgets pass.
