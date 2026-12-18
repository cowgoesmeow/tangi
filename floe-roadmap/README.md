# Floe roadmap

[Task list](TASKS.md) · [Measurements](BASELINE.md) · [Previous release](https://github.com/cowgoesmeow/privfloe/tree/v0.8.0-privfloe.1/floe-roadmap)

## 0.9.0-privfloe.1 — performance and everyday tooling

Measure build, check and test phases first. Use those observations to reduce repeated work without changing language syntax, generated application behavior, diagnostic accuracy or test isolation. Make project migration and common fixes previewable, and expose test selection and results without requiring scripts to parse human output.

| Workload | 0.8 planning baseline | 0.9 target |
|---|---:|---:|
| First 50-file build, median | 49.26 ms | ≤ 40 ms |
| Repeat 50-file build, median | 21.82 ms | ≤ 15 ms |
| Default 50-file tests, median | 88.81 ms | ≤ 55 ms |
| Default 50-file tests, median peak RSS | 31.9 MiB | ≤ 25 MiB |
| Warm edit p95 | 30.23 ms | ≤ 20 ms |
| Editor burst, median peak RSS | 59.3 MiB | ≤ 50 MiB |

Compare optimized binaries against a fresh same-host 0.8 baseline. Report target misses separately from mandatory regression budgets. Add default test duration and memory to the existing release gate. Keep fresh and repeated work separate and verify that the expected tests actually ran.

## How a change ships

1. Branch each task from the draft release in its own Floe workspace. Include focused regressions and user documentation.
2. Have a separate reviewer inspect the proposed change. Resolve blockers and re-review changed work before merging the reviewed head into the draft.
3. Run local compiler, examples, editor, consumer, documentation and performance checks. Verify Linux x64 and Kiri-built Linux ARM64 and Windows x64 archives. Keep hosted CI off. Use mise for distribution.
4. Review the integrated candidate independently. Report results and remaining risks. Wait for explicit approval before merging to `dev`, promoting to `main`, tagging or publishing.
