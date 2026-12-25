# Floe roadmap

[Tasks](TASKS.md) · [Measurements](BASELINE.md) · [Previous release](https://github.com/cowgoesmeow/privfloe/tree/v0.14.0-privfloe.1/floe-roadmap)

## 0.15.0-privfloe.1 — adoption and performance

Prioritize real consumers, predictable builds and editor responsiveness over new syntax. Exercise the public 0.14 release and the candidate separately. Wine and workspace rollback provide rehearsal evidence only. Native Windows and a production consumer rollout remain [RC1 requirements](COMPATIBILITY.md#rc-blockers).

## Upgrading from 0.14

After publication, change the existing `github:cowgoesmeow/floe-releases` mise pin to `0.15.0-privfloe.1`, refresh the lock if used, and run `mise install`. Check `mise exec -- floe --version`, then rebuild generated files and run your normal TypeScript and runtime checks. No new syntax or configuration is required.

If a regression blocks adoption, restore the previous pin and lock together, run `mise install`, and regenerate with `0.14.0-privfloe.1`. Keep the old deployment artifact until the upgrade is verified. See the [platform and production checks](COMPATIBILITY.md#release-evidence).

## Performance targets

| Workload | 0.14 | Target |
|---|---:|---:|
| First 50-file build | 51.21 ms | ≤ 45 ms |
| Repeat 50-file build | 9.99 ms | ≤ 8 ms |
| First 1,000-file build | 413.53 ms | ≤ 350 ms |
| Repeat 1,000-file build | 55.07 ms | ≤ 45 ms |
| Warm 50-file check | 8.23 ms | ≤ 7 ms |
| Editor burst peak RSS | 60.31 MiB | ≤ 50 MiB |
| Dependency churn peak RSS | 181.38 MiB | ≤ 150 MiB |
| TypeScript-backed edit | 0.84 ms | ≤ 0.55 ms |

Use a fresh 0.14 control and the extracted candidate on one host. Report medians and regressions even when all release budgets pass. Stretch targets do not override compatibility requirements.
