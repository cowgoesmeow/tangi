# Floe roadmap

[Tasks](TASKS.md) · [Measurements](BASELINE.md) · [Previous release](https://github.com/cowgoesmeow/privfloe/tree/v0.16.0-privfloe.1/floe-roadmap)

## 0.17.0-privfloe.1 — performance and polish

Keep syntax stable. Focus on the cost of large builds and editor updates, diagnostic quality, real consumers and readable examples. Audit the [1.0 contracts](COMPATIBILITY.md) before proposing RC1. Native installs and production upgrade and rollback are separate from archive emulation and local consumer checks.

## Performance targets

| Median workload | 0.16 reference | Target |
|---|---:|---:|
| First 1,000-file build | 410.04 ms | < 350 ms |
| Repeat 1,000-file build | 53.45 ms | < 40 ms |
| Dependency churn peak RSS | 154.06 MiB | < 130 MiB |

Use a fresh 0.16 control on the same host. Report regressions and ranges as well as improvements. These goals do not replace the nine mandatory release budgets.
