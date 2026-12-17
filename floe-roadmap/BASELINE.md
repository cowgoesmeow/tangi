# Local performance baseline

Run from the repository root on Linux with GNU `time`, `/proc` and Bun. Use the actual binary, not a mise shim: the harness changes project directories. Keep both runs on the same host and use optimized release binaries.

```sh
bun install --frozen-lockfile
FLOE=/absolute/path/to/previous/floe bun run bench:local > /tmp/previous.json
FLOE=/absolute/path/to/candidate/floe bun run bench:local > /tmp/candidate.json
```

The fixture has 1, 10 or 50 independent files, each exporting a numeric function and testing it once. Setup is outside the timings. Cold check is the first process for each fixture, not a flushed OS cache. Warm check, build and test each start a new process per sample. The harness verifies output and test counts. Five rounds by default; set `FLOE_PERF_ROUNDS=30` for longer comparisons. The JSON includes raw samples and nearest-rank p95. With five samples, p95 is the maximum, not a reliable tail estimate.

## Released CLI: 0.4.0-privfloe.2

Linux x64, Intel Core Ultra 9 285H, Bun 1.4.5, five rounds. Times in milliseconds, medians except the single cold observations. RSS is the median of per-run peak values in KiB from GNU `time`, not the sum of concurrent processes.

| Files | Cold check | Warm check | Build | Test | Warm check RSS | Build RSS | Test RSS |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 35.32 | 11.55 | 59.05 | 17.96 | 8,760 | 40,104 | 24,328 |
| 10 | 24.23 | 18.59 | 43.82 | 104.24 | 8,848 | 40,620 | 24,464 |
| 50 | 50.47 | 10.02 | 42.50 | 356.24 | 9,148 | 40,560 | 24,500 |

| Single-file operation | Median ms | p95 ms |
| --- | ---: | ---: |
| Watch edit to rebuilt output | 50.58 | 69.95 |
| LSP publish error | 0.70 | 1.50 |
| LSP clear error or initial clean publication | 0.67 | 2.18 |
| Vite listen through first transform | 36.57 | 141.58 |
| Vite websocket update through fresh transform | 6.04 | 9.50 |

The editor alternates valid and invalid versions, matching each publication to the sent version (10 observations per row; LSP peak RSS 13,008 KiB). Vite measures the server, not browser paint. These are comparison points, not acceptance thresholds.

## Source position scaling

On the same host, generate one `main.fl` with one `export let xN = N + 1` per line, numbering from zero. Run `floe build --module-json main.fl` four times per binary and size, checking that the final export is present. Median wall time includes startup, compilation and JSON output. The indexed build is release-branch revision `7e3a10ec`, before the template and test-runner changes.

| Declarations | Released .2 (ms) | Indexed build (ms) |
| ---: | ---: | ---: |
| 150 | 4.80 | 4.14 |
| 600 | 37.59 | 25.53 |
| 1,200 | 118.36 | 77.03 |

The improvement grows with file size. This does not isolate lowering or establish linear scaling for the entire compiler.
