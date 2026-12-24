# Floe roadmap

[Task list](TASKS.md) · [Measurements](BASELINE.md) · [Previous release](https://github.com/cowgoesmeow/privfloe/tree/v0.10.0-privfloe.1/floe-roadmap)

## 0.11.0-privfloe.1 — language ergonomics and compiler hardening

This candidate adds [pipe projections](../docs/site/src/content/docs/docs/guide/pipes.md), strengthens record inference and reuses work across standalone builds and editor updates. The [package migration](../experiments/terminal-width/README.md) shows where TypeScript still needs a handwritten boundary: optional public properties and module initialization. The converter rejected all three original files; the port keeps the scanner and public adapter in TypeScript.

Before freezing the 1.0 contracts, resolve [required Settable fields](https://github.com/cowgoesmeow/privfloe/issues/157) and [implicit NodeNext library selection](https://github.com/cowgoesmeow/privfloe/issues/162), and extend the differential checks beyond the bounded inference corpus. The migration demonstrates compatibility for one package, not general automatic conversion.

The [TypeScript-only store example](https://github.com/cowgoesmeow/privfloe/issues/163) needs Vite’s CSS declarations under TypeScript 6. Until the example includes them, run `bun run tsc --noEmit --types vite/client` and `bun run vite build` in `examples/store-ts`.

## Performance targets

| Workload | 0.10 planning baseline | 0.11 target |
|---|---:|---:|
| First 50-file build, median | 47.02 ms | ≤ 40 ms |
| Repeat 50-file build, median | 21.79 ms | ≤ 12 ms |
| Repeat 1,000-file build, median | 246.21 ms | ≤ 150 ms |
| Watch shared body, 1,000 files | 132.28 ms | ≤ 100 ms |
| Default 50-file tests, median | 58.87 ms | ≤ 50 ms |
| Default 50-file tests, median peak RSS | 29.46 MiB | ≤ 25 MiB |
| Warm edit p95 | 0.90 ms | ≤ 1 ms |
| Editor burst, median peak RSS | 80.54 MiB | ≤ 50 MiB |

These are stretch goals. Compare optimized binaries on the same host for the [release budgets](BASELINE.md#release-budgets); report regressions separately.

## How a change ships

Branch tasks from the draft release in separate Floe workspaces. Independently review each PR and re-review corrections before merging the reviewed head. Verify the integrated compiler, examples, editors, docs, consumers, performance and distribution locally. Test Linux x64 and Kiri-built Linux ARM64 and Windows x64. Keep hosted CI off. After independent candidate review, report remaining risks and wait for explicit approval before promotion to `dev`, `main`, tagging or publication through mise.
