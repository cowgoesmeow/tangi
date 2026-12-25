# Floe roadmap

[Tasks](TASKS.md) · [Measurements](BASELINE.md) · [Previous release](https://github.com/cowgoesmeow/privfloe/tree/v0.13.0-privfloe.1/floe-roadmap)

## 0.14.0-privfloe.1 — qualify the 1.0 freeze

Keep syntax and integrations stable. Target RC1 only with [compatibility evidence](COMPATIBILITY.md), native end-to-end installation on all three platforms and a real consumer upgrade with rollback. A successful emulated build or disposable migration does not replace those checks. Otherwise ship 0.14 as a stabilization release. A change of candidate version requires fresh verification and review.

## Performance targets

| Workload | 0.13 | RC target |
|---|---:|---:|
| First 50-file build | 52.16 ms | ≤ 45 ms |
| Repeat 50-file build | 9.98 ms | ≤ 8 ms |
| First 1,000-file build | 406.24 ms | ≤ 350 ms |
| Repeat 1,000-file build | 53.96 ms | ≤ 45 ms |
| Warm 50-file check | 8.34 ms | ≤ 7 ms |
| Concurrent editor update | 0.95 ms | ≤ 0.75 ms |
| Editor burst peak RSS | 64.16 MiB | ≤ 50 MiB |
| TypeScript-backed edit | 0.70 ms | ≤ 0.55 ms |

Compare the extracted candidate and a fresh 0.13 control on the same host. Report regressions and worker memory separately. Missing a stretch target alone does not block RC1.
