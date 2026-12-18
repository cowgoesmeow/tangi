# Floe roadmap

[Task list](TASKS.md) · [Measurements](BASELINE.md) · [Previous release](https://github.com/cowgoesmeow/privfloe/tree/v0.9.0-privfloe.1/floe-roadmap)

## 0.10.0-privfloe.1 — production adoption

All seven tasks are in the [draft release](https://github.com/cowgoesmeow/privfloe/pull/130). All nine release budgets passed. Shared function-body edits reached rebuilt output 54% sooner at 500 files and 64% sooner at 1,000 files. Standalone 50-file builds and editor burst memory regressed. Only warm edit latency met its stretch goal.

## Performance targets

| Workload | 0.9 planning baseline | 0.10 target |
|---|---:|---:|
| First 50-file build, median | 47.61 ms | ≤ 40 ms |
| Repeat 50-file build, median | 21.84 ms | ≤ 15 ms |
| Default 50-file tests, median | 67.47 ms | ≤ 55 ms |
| Default 50-file tests, median peak RSS | 32.11 MiB | ≤ 25 MiB |
| Warm edit p95 | 1.43 ms | ≤ 2 ms |
| Editor burst, median peak RSS | 68.47 MiB | ≤ 50 MiB |

See the [same-host comparison](BASELINE.md#production-adoption-0100-privfloe1-candidate) for fresh measurements, service memory costs and migration results. The planning baseline is historical, not the control used for this run.

## How a change ships

1. Branch each task from the draft release in its own Floe workspace. Include focused regressions and user documentation.
2. Have a separate reviewer inspect the proposed change. Resolve blockers and re-review changed work before merging the reviewed head into the draft.
3. Run local compiler, examples, editor, consumer, documentation and performance checks. Verify Linux x64 and Kiri-built Linux ARM64 and Windows x64 archives. Keep hosted CI off. Use mise for distribution.
4. Review the integrated candidate independently. Report results and remaining risks. Wait for explicit approval before merging to `dev`, promoting to `main`, tagging or publishing.
