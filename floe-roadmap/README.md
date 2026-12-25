# Floe roadmap

[Tasks](TASKS.md) · [Measurements](BASELINE.md) · [Previous release](https://github.com/cowgoesmeow/privfloe/tree/v0.15.0-privfloe.1/floe-roadmap)

## 0.16.0-privfloe.1 — stabilization before RC1

Focus on build and editor cost, representative consumers, migration safety and reliable release evidence. No new syntax. RC1 requires the [compatibility audit](COMPATIBILITY.md), native Windows evidence and a production consumer rollout with rollback. Wine and workspace checks do not replace those last two gates.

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

Compare with fresh 0.15 binaries and report both gains and regressions. Keep release budgets independent of stretch goals.
