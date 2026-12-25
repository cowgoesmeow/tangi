# Floe roadmap

[Tasks](TASKS.md) · [Measurements](BASELINE.md) · [Previous release](https://github.com/cowgoesmeow/privfloe/tree/v0.15.0-privfloe.1/floe-roadmap)

## 0.16.0-privfloe.1 — stabilization before RC1

This release fixes conditional code generation and targets repeated builds, dependency edits and safer TypeScript migration. No new syntax. The [compatibility audit](COMPATIBILITY.md) separates archive rehearsals from native installation and a production rollout.

## Upgrading from 0.15

1. Keep the 0.15 binary, lockfile and last good package output together. Capture `floe api snapshot` before changing the compiler pin.
2. With 0.16, run `floe check`, rebuild generated TypeScript and JavaScript and run `floe api check floe-api.json` and the package's own tests. The first build can refresh old cache receipts. No cache deletion is needed.
3. Check conditionals that pipe an optional boolean into `Option.unwrapOr`. With a present value the old output could return the boolean instead of evaluating the chosen branch. A separate local binding remains valid on both versions.
4. Preview `floe migrate input.ts --dry-run`. A returning guard needs a final fallback return. If a generic argument can carry both `null` and `undefined`, keep the check in TypeScript or pass an explicit tagged value.

To roll back, restore the pinned toolchain and matching package output together. Keep the local binding workaround when rebuilding affected code with 0.15. [Earlier upgrade guide](https://github.com/cowgoesmeow/privfloe/blob/v0.15.0-privfloe.1/floe-roadmap/README.md#upgrading-from-014).

## Performance targets

| Workload | 0.15 | Target |
|---|---:|---:|
| First 50-file build | 51.26 ms | ≤ 45 ms |
| Repeat 50-file build | 9.84 ms | ≤ 7 ms |
| First 1,000-file build | 403.00 ms | ≤ 350 ms |
| Repeat 1,000-file build | 54.70 ms | ≤ 40 ms |
| Warm 50-file check | 8.35 ms | ≤ 6 ms |
| Editor burst peak RSS | 60.20 MiB | ≤ 50 MiB |
| Dependency churn peak RSS | 172.65 MiB | ≤ 140 MiB |

The 0.15 column records the original targets' reference run. [Measurements](BASELINE.md) compare both binaries on the same host. Release budgets are independent of stretch goals.
