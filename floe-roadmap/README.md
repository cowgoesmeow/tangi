# Floe roadmap

[Tasks](TASKS.md) · [Measurements](BASELINE.md) · [Previous release](https://github.com/cowgoesmeow/privfloe/tree/v0.13.0-privfloe.1/floe-roadmap)

## 0.14.0-privfloe.1 — qualify the 1.0 freeze

**Decision: stabilization release, not RC1.** Native Linux x64 and ARM64 hosts installed, upgraded and restored public mise releases. Windows ran under Wine only. The consumer upgrade, caller checks and rollback ran in a development workspace. Native Windows qualification and a production rollout with rollback evidence remain [freeze blockers](COMPATIBILITY.md#rc-blockers).

### Upgrading from 0.13

Keep the previous binary, API snapshot and deployable output together. Rebuild from source and run the downstream tests. Close any unterminated strings the previous parser accepted. Parenthesized arrays, records, matches and JSX now stay grouped when their contents include commas. No package configuration change is required. See the [upgrade procedure](COMPATIBILITY.md#upgrade-and-rollback).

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
