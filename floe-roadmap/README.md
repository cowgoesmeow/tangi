# Floe roadmap

[Task list](TASKS.md) · [Measurements](BASELINE.md) · [Previous release](https://github.com/cowgoesmeow/privfloe/tree/v0.8.0-privfloe.1/floe-roadmap)

## 0.9.0-privfloe.1 — performance and everyday tooling

[Draft release #116](https://github.com/cowgoesmeow/privfloe/pull/116) focuses on repeated builds, isolated tests, editor responsiveness, and previewable migration and fixes. The [task list](TASKS.md) links each change and its review.

## Performance targets

| Workload | 0.8 planning baseline | 0.9 target |
|---|---:|---:|
| First 50-file build, median | 49.26 ms | ≤ 40 ms |
| Repeat 50-file build, median | 21.82 ms | ≤ 15 ms |
| Default 50-file tests, median | 88.81 ms | ≤ 55 ms |
| Default 50-file tests, median peak RSS | 31.9 MiB | ≤ 25 MiB |
| Warm edit p95 | 30.23 ms | ≤ 20 ms |
| Editor burst, median peak RSS | 59.3 MiB | ≤ 50 MiB |

The targets above are stretch goals. The [release budgets and results](BASELINE.md) use a fresh, same-host 0.8 comparison. They include default test duration and peak RSS and verify that each of the 50 cases actually ran.

## How a change ships

1. Branch each task from the draft release in its own Floe workspace. Include focused regressions and user documentation.
2. Have a separate reviewer inspect the proposed change. Resolve blockers and re-review changed work before merging the reviewed head into the draft.
3. Run local compiler, examples, editor, consumer, documentation and performance checks. Verify Linux x64 and Kiri-built Linux ARM64 and Windows x64 archives. Keep hosted CI off. Use mise for distribution.
4. Review the integrated candidate independently. Report results and remaining risks. Wait for explicit approval before merging to `dev`, promoting to `main`, tagging or publishing.
