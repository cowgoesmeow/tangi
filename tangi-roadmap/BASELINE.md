# Local performance baseline

On Linux x64 (CPUs 0,1), packaged 0.53.0 vs installed 0.52.0 passed all nine fast budgets (18 alternating pairs) and 16 calibrated budgets (six pairs). Median cold build fell from 17.29 to 1.93 ms and peak RSS from 53,090 to 51,514 KiB. Checking 25 files rose from 17.86 to 19.74 ms. With 64 buffers open, peak memory was 0.995× and burst edit latency 1.069× the control after deferring background validation during workspace edits. [Release evidence](https://github.com/cowgoesmeow/tangi/pull/36).

On Linux x64, 0.47.0 vs 0.46.0 passed 9 fast budgets (18 pairs) and 16 calibrated budgets (six pairs). Median cold build: 16.83 vs 16.88 ms; median peak RSS: 50,214 vs 50,538 KiB. [Release evidence](https://github.com/cowgoesmeow/tangi/pull/23).

On Linux x64, 0.46.0 vs 0.45.0 passed 9 fast budgets (18 pairs) and 16 calibrated budgets (six pairs). Median cold build: 17.03 vs 17.02 ms; median peak RSS: 50,374 vs 50,212 KiB. [Release evidence](https://github.com/cowgoesmeow/tangi/pull/21).

On Linux x64, 0.45.0 vs 0.44.0 passed 9 fast budgets (18 pairs after a six-pair tail spike) and 16 calibrated budgets (six pairs). Median cold build: 17.28 vs 17.26 ms; median peak RSS: 50,306 vs 50,400 KiB. [Release evidence](https://github.com/cowgoesmeow/tangi/pull/19).

On Linux x64, 0.44.0 vs 0.43.0 passed 9 fast and 16 calibrated budgets (six alternating pairs, CPUs 0,1). Median cold build: 17.02 vs 17.35 ms; median peak RSS: 50,430 vs 50,026 KiB. [Release evidence](https://github.com/cowgoesmeow/tangi/pull/17).

On Linux x64, 0.43.0 vs 0.42.0 passed 9 fast and 16 calibrated budgets (six alternating pairs, CPUs 0,1). Median cold build: 16.95 vs 17.56 ms; median peak RSS: 50,480 vs 50,198 KiB. [Release evidence](https://github.com/cowgoesmeow/tangi/pull/15).

On Linux x64, 0.42.0 vs 0.41.0 passed 9 fast and 16 calibrated budgets (CPUs 0,1). Median cold build: 16.58 vs 17.01 ms; median peak RSS: 50,562 vs 49,978 KiB. Watch and churn exceeded the first six-pair limits. Across all twelve pairs they were +0.84% and +1.09% with unchanged limits. [Release evidence](https://github.com/cowgoesmeow/tangi/pull/13).

On Linux x64, 0.41.0 vs 0.40.0 passed 9 fast and 16 calibrated budgets (six alternating pairs, CPUs 0,1). Median cold build: 17.15 vs 16.82 ms. Median peak RSS: 50,364 vs 49,904 KiB. [Release evidence](https://github.com/cowgoesmeow/tangi/pull/11).

On Linux x64, the 0.40.0 archive vs 0.39.2 passed all 9 fast and 16 calibrated budgets (six alternating pairs, CPUs 0,1). Median cold build: 16.93 vs 16.83 ms. Median peak RSS: 50,278 vs 49,606 KiB. [Release evidence](https://github.com/cowgoesmeow/tangi/pull/9).

Run from the repository root on Linux with GNU `time`, `/proc` and Bun. Use the actual binary, not a mise shim: the harness changes project directories. Keep both runs on the same host and use optimized release binaries.

Run standalone and LSP probes from the matching checkout for each compiler. Run paired budgets and the generated-code comparison from the candidate checkout. Both 0.25 and 0.26 use the same declaration syntax.

```sh
bun install --frozen-lockfile
TANGI=/absolute/path/to/previous/tangi bun run bench:local > /tmp/previous.json
TANGI=/absolute/path/to/candidate/tangi bun run bench:local > /tmp/candidate.json
TANGI_BASELINE=/absolute/path/to/previous/tangi TANGI=/absolute/path/to/candidate/tangi bun run bench:generated
```

The fixture has 1, 10 or 50 independent files, each exporting a numeric function and testing it once. Setup is outside the timings. Cold check is the first process for each fixture, not a flushed OS cache. Warm check, build and test each start a new process per sample. The harness verifies output and test counts. Five rounds by default; set `TANGI_PERF_ROUNDS=30` for longer comparisons. The JSON includes raw samples and nearest-rank p95. With five samples, p95 is the maximum, not a reliable tail estimate.

For 0.8 and later, each round builds into a fresh output directory and then builds into that same directory again. `build_50_first_ms` measures initial publication; `build_50_repeat_ms` measures reuse. Neither includes the fixture setup or the time to verify the generated files.

`bench:generated` runs the tree-shaken ESM in Node 22 or later. Each timed batch filters and transforms 1,048,576 numbers in groups of 8 or 1,024. Twelve rounds alternate order after warm-up, checking the result against a JavaScript reference. The harness verifies that the unused export disappears and the bundle maps to Tangi. A separate V8 sampling pass includes garbage-collected objects: bytes per call are estimates of allocation volume, not object counts or retained memory. Small differences can be noise.

## Release budgets

Run `bun run verify:performance /absolute/path/to/previous/tangi /absolute/path/to/candidate/tangi` on an idle Linux host. Six paired rounds alternate the order of the binaries. The gate checks a cold module build, a 25-file check, emitted runtime, local and TypeScript-backed edits, hover and server peak RSS. From 0.9 it also gates default-host test wall time and peak RSS for 50 suites, verifying each distinct case passed exactly once. GNU `time` reports the maximum resident size, not the sum of concurrent processes. Missing or invalid observations fail the run.

From 0.16 the Linux gate uses `taskset` on the first two permitted CPUs (one if restricted), copies both binaries into one temporary directory and gives each a separate project and test cache. The gate disables `TANGI_SERVICE` and reports the affinity on stderr. Choose a quiet pair with `taskset -c 3,4 bun run verify:performance ...` if those CPUs are available. For a longer investigation use `TANGI_PERF_PAIRS=36 bun scripts/verify-performance.ts PREVIOUS CANDIDATE` without the short gate's timeout. Keep the same thresholds and report standalone scale results separately.

A median increase above 20% fails. Timings with at least 20 samples also fail when p95 rises by **both** more than 50% and more than 1 ms. Investigate failures using the reported baseline and candidate values; do not compare debug and optimized binaries.

From 0.31, run the scale gate separately on the same host. Calibrate with the previous release against itself **before** measuring the candidate. Keep the report fixed throughout investigation and retain both sets of raw observations.

```sh
bun run qualify:performance calibrate PREVIOUS controls.json > control-observations.json
bun run qualify:performance compare PREVIOUS CANDIDATE controls.json > qualification.json
```

Six alternating pairs cover the first and repeat builds of 1,000 files, a shared dependency watch edit, editor latency and peak RSS with many open documents and dependency churn, and eight generated workloads plus bundle size. Each workload uses the median candidate/control ratio. Its limit is the largest symmetric variation in the control pairs, capped at 1.20. Missing observations or an obsolete calibration fail the run.

Schema 3 keeps 15 rounds of 32,768 calls per generated workload. Each implementation gets a separate caller module. Every compiler runs the compiled/handwritten pair first, so an additional unoptimized build cannot change V8 feedback or garbage collection during the comparison. `bench:generated` also reports mixed-dispatch timings and allocation samples for each pair. Do not compare a schema 2 calibration with isolated callers.

## Archived Floe benchmarks

Run the historical commands from the corresponding Floe checkout.

## 0.38 qualification

Staged Linux x64 (`8acf15d543afc8a026e332cceae11f536c14cd780b852aeba12c9272d7ed9b06`) against published 0.37.0-privfloe.1, CPUs 0,1, Bun 1.4.5, Node 26.15.1. Fast rows use 6 alternating pairs, median / p95. See the [candidate decisions](TASKS.md#evidence-and-decisions) for cache eligibility and allocation experiments.

| Fast workload | 0.37 | 0.38 | Decision |
|---|---:|---:|---|
| cold build ms | 17.3185 / 19.0756 | 16.5203 / 18.089 | Pass |
| check 25 ms | 17.4523 / 19.4783 | 17.1763 / 18.9269 | Pass |
| runtime 250k ms | 0.6938 / 0.942 | 0.6131 / 0.8822 | Pass |
| warm edit ms | 0.1314 / 0.3404 | 0.1428 / 0.2599 | Pass |
| foreign edit ms | 0.3702 / 0.5777 | 0.3601 / 0.5423 | Pass |
| hover ms | 0.042 / 0.2433 | 0.0445 / 0.1849 | Pass |
| peak rss kib | 49672 / 50088 | 50154 / 50712 | Pass |
| test 50 ms | 158.1261 / 184.3681 | 158.2022 / 183.5858 | Pass |
| test 50 peak rss kib | 30712 / 30992 | 30710 / 31064 | Pass |

Six self-pairs of 0.37 established the scale limits before comparison. 6 candidate pairs; columns are medians (ranges). The ratio is the median of individual paired ratios, not the quotient of the medians.

| Scale workload | 0.37 | 0.38 | Ratio | Limit | Decision |
|---|---:|---:|---:|---:|---|
| directory first ms | 340.1459 (329.3989–385.723) | 339.0396 (334.437–346.7116) | 0.9901 | 1.052 | Pass |
| directory repeat ms | 22.6933 (20.4976–23.1973) | 22.8186 (20.6849–24.9318) | 1.04 | 1.1263 | Pass |
| incremental watch ms | 159.8691 (158.5781–164.7618) | 162.3735 (157.3925–163.048) | 1.0123 | 1.0524 | Pass |
| open documents peak kib | 540098 (520700–556400) | 550858 (542936–561596) | 1.0221 | 1.0229 | Pass |
| open documents edit ms | 32.6922 (31.7656–33.7767) | 33.6332 (32.1456–37.3848) | 1.043 | 1.1083 | Pass |
| dependency churn peak kib | 153086 (150144–160548) | 150962 (150804–155484) | 0.9933 | 1.2 | Pass |
| dependency churn ms | 80.0517 (78.0573–85.6939) | 80.0892 (78.8232–82.8715) | 1.0005 | 1.0841 | Pass |
| generated matching ms | 0.0898 (0.0878–0.105) | 0.1025 (0.0901–0.1176) | 1.1376 | 1.2 | Pass |
| generated nested ms | 0.1228 (0.1084–0.1273) | 0.1166 (0.1113–0.1279) | 0.9612 | 1.1016 | Pass |
| generated pipes ms | 0.1091 (0.1047–0.1131) | 0.1091 (0.104–0.1122) | 1.0008 | 1.1703 | Pass |
| generated partials ms | 0.1017 (0.0984–0.1095) | 0.1026 (0.0987–0.1063) | 1.0129 | 1.0908 | Pass |
| generated collections ms | 1.8795 (1.8338–1.9026) | 1.9157 (1.8339–2.1134) | 1.0277 | 1.0896 | Pass |
| generated records ms | 0.2461 (0.238–0.2485) | 0.2444 (0.2353–0.2478) | 0.9969 | 1.2 | Pass |
| generated propagation ms | 2.152 (2.0929–2.3905) | 2.1613 (2.0777–2.3741) | 0.9968 | 1.0804 | Pass |
| generated strings ms | 0.7843 (0.7518–1.0692) | 0.7884 (0.7485–0.8137) | 0.9999 | 1.0811 | Pass |
| generated bundle bytes | 723 (723–723) | 723 (723–723) | 1 | 1 | Pass |

All 25 budgets passed in six pairs against 0.37. Generated propagation was close to parity (0.997× elapsed time). Generated matching took 13.8% longer, the largest paired increase, within its calibrated limit.

## 0.37 qualification

Compared the staged Linux x64 executable (SHA-256 `df2dee2732d4d4defc6e6f612105697b7683835f5140a2d13de6928dc2647f26`) with the published 0.36.0-privfloe.2 control on CPUs 0 and 1, Bun 1.4.5, Node 26.15.1. Both independent six-pair runs passed all nine fast budgets. First-run values are median / p95. See the [control and library experiment](#037-control-and-library-experiment) for the host and toolchains.

| Fast workload | 0.36 | 0.37 | Decision |
|---|---:|---:|---|
| cold build ms | 16.7888 / 17.8571 | 16.6795 / 18.0909 | Pass |
| check 25 ms | 17.1909 / 18.3895 | 17.5376 / 18.2484 | Pass |
| runtime 250k ms | 0.7102 / 0.9883 | 0.6361 / 0.9988 | Pass |
| warm edit ms | 0.126 / 0.302 | 0.1355 / 0.2816 | Pass |
| foreign edit ms | 0.3626 / 0.6171 | 0.3536 / 0.4389 | Pass |
| hover ms | 0.0416 / 0.2345 | 0.0442 / 0.1667 | Pass |
| peak rss kib | 49240 / 49624 | 49546 / 49788 | Pass |
| test 50 ms | 164.2591 / 186.0927 | 161.1141 / 182.653 | Pass |
| test 50 peak rss kib | 30692 / 30960 | 30680 / 30980 | Pass |

Six previous-release self-pairs set the limits before comparison. The first six candidate pairs missed one: nested control flow was 1.0873× against 1.0844×. The isolated minified nested export and the complete 723-byte ESM bundle were each byte-identical across compilers. The twelve-pair run passed all 16 unchanged limits, including nested at 1.051×. No speedup claim. Values are medians (ranges); ratios are medians of individual pairs.

| Scale workload | 0.36 | 0.37 | Ratio | Limit | Decision |
|---|---:|---:|---:|---:|---|
| directory first ms | 336.45 (324.81–345.99) | 332.51 (319.41–345.04) | 0.987 | 1.063 | Pass |
| directory repeat ms | 22.73 (20.33–24.37) | 23.14 (21.11–24.37) | 1.019 | 1.091 | Pass |
| incremental watch ms | 161.89 (156.84–165.46) | 160.45 (156.72–164.47) | 0.992 | 1.064 | Pass |
| open documents peak kib | 546654 (535700–555772) | 542002 (516852–555504) | 0.990 | 1.069 | Pass |
| open documents edit ms | 33.34 (31.15–35.03) | 33.1 (30.41–35.28) | 0.995 | 1.087 | Pass |
| dependency churn peak kib | 153760 (151452–191820) | 157598 (150120–186496) | 1.003 | 1.200 | Pass |
| dependency churn ms | 81.01 (77.67–83.76) | 80.42 (77.99–86.02) | 1.002 | 1.200 | Pass |
| generated matching ms | 0.09 (0.09–0.12) | 0.09 (0.09–0.11) | 0.960 | 1.200 | Pass |
| generated nested ms | 0.12 (0.11–0.13) | 0.12 (0.11–0.14) | 1.051 | 1.084 | Pass |
| generated pipes ms | 0.11 (0.1–0.14) | 0.11 (0.1–0.11) | 0.988 | 1.096 | Pass |
| generated partials ms | 0.1 (0.1–0.11) | 0.1 (0.1–0.11) | 1.011 | 1.200 | Pass |
| generated collections ms | 1.87 (1.81–1.92) | 1.9 (1.8–2.14) | 1.000 | 1.136 | Pass |
| generated records ms | 0.24 (0.24–0.26) | 0.24 (0.23–0.25) | 1.005 | 1.048 | Pass |
| generated propagation ms | 2.15 (2.05–2.26) | 2.15 (2.05–2.22) | 0.998 | 1.048 | Pass |
| generated strings ms | 0.75 (0.74–0.8) | 0.76 (0.74–0.82) | 1.010 | 1.200 | Pass |
| generated bundle bytes | 723 (723–723) | 723 (723–723) | 1.000 | 1.000 | Pass |

### Startup and runtime

A second independent six-pair comparison passed all sixteen limits. The compiled eight-workload ESM bundle was 723 bytes versus 660 for handwritten TypeScript. In twelve rotating fresh processes per variant, the separate startup fixture produced these medians (ranges). The process column includes launching Node. Each run required the sequence source → make → 1 → 2 → 3 and result [2, 6].

| Variant | Bytes | Import ms | First call ms | Process ms |
|---|---:|---:|---:|---:|
| host | 113 | 0.2593 (0.2438–0.2879) | 0.0505 (0.0479–0.0541) | 19.9901 (18.1211–24.59) |
| floe 0.36.0-privfloe.2 | 135 | 0.2613 (0.2479–0.2895) | 0.0535 (0.0518–0.059) | 19.4 (17.764–22.0728) |
| floe 0.37.0-privfloe.1 | 135 | 0.2627 (0.2456–0.2722) | 0.0537 (0.052–0.0594) | 20.0856 (18.0688–25.3318) |

The 0.37 Option.values experiment reproduced the 0.36 size and evaluation traces. Template, composition and shared helper medians were 2.51, 2.45 and 2.46 ms within this run. These unpaired observations do not support replacing the intrinsic. All three shake out completely when unused.

### Build and watch stretch targets

The two six-pair runs below are independent of the longer decision run. Each warm check group used ten subsequent processes with no daemon, including the GNU time launcher; control order reversed for B. Medians (ranges) in ms.

| Workload | 0.36 A | 0.37 A | 0.36 B | 0.37 B | Target |
|---|---:|---:|---:|---:|---:|
| First, 1,000 files | 331.35 (326.24–361.38) | 331.8 (325.08–342.77) | 336.29 (330.65–344.03) | 337.07 (316.7–360.56) | <250 |
| Repeat | 22.84 (21.56–23.87) | 23.21 (21.19–24.14) | 22.48 (21.64–24.17) | 22.76 (21.26–25.13) | <20 |
| Shared watch edit | 160.71 (158.36–163.21) | 159.85 (157.61–165.96) | 161.66 (158.57–165.42) | 160.54 (159.63–162.68) | <100 |
| Warm check, 50 files | 4.42 (4.03–4.93) | 4.47 (4.25–4.91) | 4.51 (4.24–5.37) | 4.5 (4.09–4.98) | <4 |

A separate instrumented first build read, checked and emitted 1,000 modules. Main-thread exclusive time included discovery 0.77 ms, resolution 9.17, checking 23.03, native probes 0.48, codegen 15.00, native setup 38.00, combined native emit 47.69, publication 75.17, ownership 13.11 and staging writes 64.21. The combined native call does not expose a diagnostic/JS/declaration split. Sharing read-only ancestor inspection keeps the independent mutation checks. The unchanged run still read 1,000 sources and checked ownership of 3,000 outputs but performed no semantic checks, emits or writes. All artifact bytes and mtimes matched. An explicit runtime configuration bypassed that receipt; its repeat still checked and emitted 1,000 modules.

A private edit read 1,000 sources, checked and emitted one, and wrote two files. A public signature change checked and emitted all 1,000 and wrote three. The private edit still paid 40.37 ms native setup and 11.07 ms diagnostics. A 64-source traversal with eight common predecessors reduced allocations from 1,152 to 134; a first variant with an owned frontier was about 4% slower and was discarded. This is a traversal result, not a watch speedup.

All four stretch goals remain open. Proposed disposition, pending approval: preserve atomic recovery, ownership validation and complete native diagnostics rather than skipping checks. Revisit with a persistent native project or a safe receipt for configured projects, or if repeat exceeds 25 ms, watch 175 ms, first build 350 ms or warm check 5 ms in two comparable runs. These are investigation triggers, not replacement targets.

### Editor stretch targets

The full scale runs use 1,800 functions per document. Dependency latency is the median session maximum over 120 dependency changes. The separate burst rows use ten alternating 80-edit sessions per binary per run. Values are medians (ranges).

| Workload | 0.36 A | 0.37 A | 0.36 B | 0.37 B | Target |
|---|---:|---:|---:|---:|---:|
| 64 buffers, peak MiB | 534.19 (530.55–539.55) | 531.68 (518.86–537.2) | 531.62 (527.41–544.77) | 534.2 (522.13–539.91) | <400 |
| Worst dependency edit ms | 80.61 (77.94–85.85) | 80.97 (78.23–88.02) | 80.66 (78.22–86.32) | 79.37 (78.17–82.72) | <60 |
| Burst peak MiB | 57.58 (50.35–63.21) | 59.59 (54.66–71.96) | 56.8 (51.13–63.98) | 60.09 (57.2–70.29) | <50 |
| Churn peak MiB | 152.47 (147–157) | 152.58 (150.32–155.97) | 150.19 (146.77–186.38) | 152.39 (145.95–171.29) | <90 |
| Worst burst edit ms | 35.48 (31.27–61.01) | 35.27 (31.26–62.89) | 34.84 (25.97–48.88) | 34.18 (26.16–37.84) | — |

The smaller lifecycle probe used 120 functions per file and four close/reopen cycles with 16 edits each. It timed correct, version-matched final diagnostics while changing a TypeScript dependency and an unrelated package manifest. Columns show session peak MiB / median idle MiB / median final diagnostic ms. Only the candidate exposes live counters.

| Buffers | 0.36 | 0.37 |
|---|---:|---:|
| 1 | 75.96 / 57.83 / 31.26 | 55.72 / 44.32 / 10.88 |
| 16 | 82.43 / 61.12 / 40.69 | 78.81 / 57.09 / 14.25 |
| 64 | 116.06 / 96.87 / 38.87 | 101.78 / 87.93 / 12.68 |

At 64 buffers the target root had 64 trees, about 344 KB of text, 15,489 symbols, 68 analyses and 66 publications per cycle when the final answer arrived. Another 62 documents were pending. After close and 250 ms idle, every sample retained only the independent 20-byte document, one tree and one symbol, with zero pending documents, analysis snapshots or workspace workers. RSS did not fall to zero. The counters rule out retaining that open-root index in these cycles; they cannot identify every native allocation.

All four stretch goals remain open. Proposed disposition, pending approval: keep dependency freshness and current cross-file features rather than evict open indexes or return obsolete results. Revisit with per-root retained-heap attribution, any post-close growth in live roots or workers, or two comparable runs above 550 MiB for open documents, 165 MiB for churn, 65 MiB for bursts or 90 ms for dependency edits. Do not treat faster small-fixture diagnostics as closing the full-scale targets.

## 0.36 qualification

Compared the stripped Linux x64 candidate from compiler revision `0dfa512f` with the installed 0.35.0-privfloe.1 release on CPUs 0 and 1 (Bun 1.5.0). Six alternating pairs per run. A separate six-pair 0.35 versus 0.35 control set the scale limits before comparison. All nine fast budgets and all sixteen calibrated checks passed. These are local observations, not speedup claims.

| Fast workload | 0.35 median | 0.36 median |
| --- | ---: | ---: |
| cold build ms | 16.98 | 16.92 |
| check 25 ms | 17.21 | 17.43 |
| runtime 250k ms | 0.6284 | 0.6347 |
| warm edit ms | 0.1254 | 0.1330 |
| foreign edit ms | 0.3628 | 0.3611 |
| hover ms | 0.0399 | 0.0423 |
| peak rss kib | 49334 | 49612 |
| test 50 ms | 137.19 | 135.14 |
| test 50 peak rss kib | 20570 | 20592 |

The scale gate compares the median of paired ratios, not the ratio of the two medians shown here. The largest increase was the repeat build of 1,000 files (+4.0% paired); watch edits were 2.0% faster in this run. The generated benchmark bundle stayed at 723 bytes.

| Scale workload | 0.35 median | 0.36 median | Paired ratio | Limit |
| --- | ---: | ---: | ---: | ---: |
| directory first ms | 325.19 | 327.71 | 1.004 | 1.097 |
| directory repeat ms | 21.93 | 23.18 | 1.040 | 1.132 |
| incremental watch ms | 162.35 | 159.61 | 0.980 | 1.035 |
| open documents peak kib | 545824 | 548132 | 0.997 | 1.057 |
| open documents edit ms | 32.11 | 31.92 | 0.987 | 1.149 |
| dependency churn peak kib | 150428 | 159144 | 1.013 | 1.200 |
| dependency churn ms | 79.02 | 79.68 | 1.003 | 1.076 |
| generated matching ms | 0.0911 | 0.0903 | 1.022 | 1.200 |
| generated nested ms | 0.1262 | 0.1203 | 0.968 | 1.133 |
| generated pipes ms | 0.1089 | 0.1069 | 0.990 | 1.059 |
| generated partials ms | 0.1015 | 0.1031 | 0.995 | 1.141 |
| generated collections ms | 1.89 | 1.87 | 0.999 | 1.147 |
| generated records ms | 0.2450 | 0.2400 | 0.978 | 1.042 |
| generated propagation ms | 2.16 | 2.12 | 1.001 | 1.035 |
| generated strings ms | 0.7614 | 0.7719 | 1.002 | 1.150 |
| generated bundle bytes | 723.00 | 723.00 | 1.000 | 1.000 |

The release workspace retains the raw control observations, calibration, comparison and fast results under `target/` as `floe-control-observations.json`, `floe-controls.json`, `floe-qualification.json` and `fastperf.log`. See [application comparisons](APPLICATIONS.md) for source and migration costs.

## 0.35 qualification

### Generated JavaScript

Run `FLOE=PREVIOUS node scripts/output-quality.mjs --output baseline.json` and then `FLOE=CANDIDATE node scripts/output-quality.mjs --compare baseline.json`. Same five source hashes, Node 26.15.1. Raw bytes exclude inline map comments. Compression is the sum of individually gzipped bundles, not a single combined archive.

| Fixture | Raw JS, 0.34 → 0.35 | IIFEs | Generated temporaries | Gzip bytes |
|---|---:|---:|---:|---:|
| checkout | 432 → 414 | 2 → 0 | 0 → 0 | 127 → 127 |
| routing | 436 → 393 | 1 → 0 | 1 → 0 | 185 → 177 |
| validation | 857 → 839 | 1 → 0 | 3 → 3 | 198 → 192 |
| async | 304 → 273 | 0 → 0 | 2 → 1 | 106 → 106 |
| helpers | 357 → 357 | 0 → 0 | 3 → 3 | 147 → 147 |
| Total | 2386 → 2276 | 4 → 0 | 9 → 7 | 763 → 749 |

All four measured closures disappeared. The routing and async fixtures lost one temporary each; the total fell 22%, not 50%. The counter includes required single-evaluation bindings, so it cannot establish a percentage for redundant bindings alone. Raw JS fell 4.6%, short of the proposed 10%. Keep captures that preserve getters, failures and argument order. The checkout source emits direct returns and one shipping ternary; its gzip size is unchanged.

AST nodes fell from 457 to 404. Minified bytes went from 928 to 912, bundled bytes from 908 to 892, decoded map bytes from 3055 to 2983 and inline map comments from 4405 to 4309. These figures describe the examples, not application-wide reductions.

### Release budgets

Compared the Linux x64 0.34.0-privfloe.1 executable with the extracted 0.35.0-privfloe.1 qualification candidate before the final record-adapter review (SHA-256 `411267d322dcef361c4badcd9e49f72f5d04ae8d17121cbd234f179fdf87dcd1`). Both paired gates used CPUs 0 and 1, Bun 1.4.5 and Node 26.15.1.

All nine fast budgets passed at six and 36 alternating pairs. At 36 pairs, median cold build was 16.920 → 16.943 ms, 25-file check 17.423 → 17.298 ms, emitted runtime 0.666 → 0.662 ms, local edit 0.119 → 0.119 ms, TypeScript-backed edit 0.361 → 0.354 ms and hover 0.036 → 0.036 ms. Server peak RSS was 49,448 → 49,650 KiB. The 50-test run took 156.688 → 157.134 ms with peak RSS of 30,462 → 30,448 KiB.

Six 0.34 self-pairs calibrated the limits. All 16 scale and generated-code budgets passed at six alternating pairs. Values are medians (ranges) in ms unless labeled. Paired change is the median of individual ratios, not the ratio of the two medians. The three unbudgeted rows use 18 warm repeats per binary in opposite orders and ten alternating burst pairs.

| Workload | 0.34 | 0.35 | Paired change | Limit |
|---|---:|---:|---:|---:|
| First build, 1,000 files | 331.136 (319.397–337.065) | 328.634 (323.701–345.060) | 0.4% | 7.4% |
| Repeat build | 22.717 (22.195–23.217) | 22.748 (21.103–23.485) | 0.1% | 15.7% |
| Shared dependency watch edit | 160.853 (157.002–165.606) | 160.593 (156.181–163.856) | -1.1% | 3.0% |
| 64 buffers, peak RSS (MiB) | 533.955 (524.703–538.426) | 533.811 (526.922–541.844) | 0.0% | 3.2% |
| 64 buffers, worst edit tail | 33.540 (32.540–36.291) | 32.604 (29.391–33.504) | -5.4% | 11.9% |
| Churn, peak RSS (MiB) | 150.258 (144.832–187.902) | 149.646 (146.633–153.113) | -1.2% | 20.0% |
| Churn, worst dependency edit | 83.235 (79.318–90.068) | 79.897 (78.481–86.367) | -3.3% | 20.0% |
| Pattern matching | 0.091 (0.088–0.094) | 0.091 (0.088–0.112) | 1.9% | 20.0% |
| Nested | 0.118 (0.110–0.127) | 0.121 (0.110–0.128) | 2.3% | 13.4% |
| Pipes | 0.112 (0.110–0.118) | 0.110 (0.104–0.210) | -3.7% | 6.7% |
| Partials | 0.103 (0.099–0.108) | 0.105 (0.099–0.235) | 0.2% | 10.6% |
| Collections | 1.926 (1.802–2.230) | 1.896 (1.825–2.158) | 3.5% | 8.2% |
| Records | 0.241 (0.238–0.243) | 0.246 (0.238–0.258) | 1.9% | 5.9% |
| Propagation | 2.134 (2.071–2.176) | 2.177 (2.065–2.325) | 2.2% | 10.9% |
| Strings | 0.900 (0.875–0.925) | 0.796 (0.733–0.814) | -10.4% | 7.0% |
| Generated benchmark bundle (bytes) | 746 (746–746) | 723 (723–723) | -3.1% | 0.0% |
| Warm 50-file check | 4.294 (3.898–5.251) | 4.304 (4.015–5.004) | — | — |
| Service, disk cache cleared | 6.307 (6.046–7.266) | 6.408 (6.157–10.655) | — | — |
| Burst peak RSS (MiB) | 62.740 (43.137–79.969) | 66.832 (53.746–85.277) | — | — |

The largest paired runtime increase was collections (+3.5%, below the 8.2% limit); its individual medians moved in the opposite direction. Strings improved 10.4%. Burst RSS rose 4.1 MiB with overlapping ranges; the larger 64-buffer and churn memory checks stayed within their controls. These measurements do not support an across-the-board speedup.

After the review fixes for nested getters and shadowed names, the final Linux x64 archive (executable SHA-256 `888463744a8b23117a6723590563bc0fd109c0415147f68e654a796f164d3772`) passed all nine fast budgets again at six pairs. Median cold build was 17.111 → 16.921 ms, 25-file check 17.879 → 17.447 ms and local edit 0.132 → 0.143 ms. The five output examples were unchanged.

## 0.34 qualification

Compared published 0.33.0-privfloe.1 (byte-identical to the installed CLI) with the extracted Linux x64 0.34.0-privfloe.1 binary, SHA-256 `82a89e36e946bf422e089aeb95bd5750fbc3d1fa5434eecee964ce726486464d`. Bun 1.4.5, Node 26.15.1, CPU affinity `0,1` for both paired gates.

All nine fast budgets passed at six and 36 alternating pairs. At 36 pairs, cold build took 16.925 → 16.811 ms, 25-file check 17.566 → 17.452 ms, emitted runtime 0.672 → 0.669 ms, local edit 0.119 → 0.121 ms, TypeScript-backed edit 0.358 → 0.361 ms and hover 0.036 → 0.037 ms. Peak server RSS was 49,508 → 49,500 KiB. Fifty tests took 155.887 → 154.909 ms; peak RSS was 30,448 → 30,434 KiB.

Six 0.33 self-pairs calibrated the limits. All 16 scale and generated-code budgets passed. The first 16 rows show 6 alternating pairs. Values are medians (ranges) in ms unless labeled. Paired change is the median of individual ratios. The final three rows use 18 warm repeats per binary in opposite orders and ten alternating 80-edit sessions per binary.

| Workload | 0.33 | 0.34 | Paired change | Limit |
|---|---:|---:|---:|---:|
| First build, 1,000 files | 328.252 (319.647–344.807) | 334.886 (330.765–340.619) | 3.3% | 16.0% |
| Repeat build | 23.069 (20.802–23.701) | 23.848 (21.915–24.430) | 4.7% | 13.3% |
| Shared dependency watch edit | 160.116 (159.167–161.791) | 160.741 (159.272–166.873) | 0.3% | 3.3% |
| 64 buffers, peak RSS (MiB) | 537.578 (523.711–545.129) | 527.025 (514.406–536.414) | -1.4% | 2.5% |
| 64 buffers, worst edit tail | 32.721 (29.750–35.910) | 33.434 (31.529–34.349) | 3.4% | 10.3% |
| Churn, peak RSS (MiB) | 146.963 (145.801–151.168) | 148.973 (146.313–183.324) | 1.5% | 19.8% |
| Churn, worst dependency edit | 80.698 (77.492–88.551) | 80.156 (77.532–83.520) | -0.2% | 6.9% |
| Pattern matching | 0.092 (0.088–0.113) | 0.091 (0.088–0.114) | -1.8% | 20.0% |
| Nested | 0.116 (0.109–0.125) | 0.119 (0.110–0.128) | 2.1% | 4.4% |
| Pipes | 0.110 (0.110–0.115) | 0.110 (0.110–0.117) | 0.2% | 2.8% |
| Partials | 0.105 (0.099–0.108) | 0.103 (0.099–0.107) | -2.8% | 11.5% |
| Collections | 1.861 (1.820–1.917) | 1.832 (1.817–1.944) | -0.2% | 6.4% |
| Records | 0.242 (0.237–0.248) | 0.243 (0.238–0.369) | 1.4% | 6.9% |
| Propagation | 2.109 (2.072–2.201) | 2.112 (2.080–2.165) | -1.0% | 3.3% |
| Strings | 0.880 (0.853–0.933) | 0.890 (0.864–0.919) | 1.6% | 20.0% |
| Generated benchmark bundle (bytes) | 746 (746–746) | 746 (746–746) | 0.0% | 0.0% |
| Warm 50-file check | 4.827 (4.162–5.431) | 4.338 (3.879–5.808) | — | — |
| Service, disk cache cleared | 6.519 (6.094–7.585) | 6.626 (6.093–10.172) | — | — |
| Burst peak RSS (MiB) | 66.488 (57.352–72.121) | 64.236 (54.363–78.777) | — | — |

The 1,000-file build was slower on both first and repeat runs (+3.3% and +4.7% paired), while 64-buffer peak RSS fell 1.4%. These results clear the regression gates, not the [long-term targets](README.md#performance-targets).

## 0.33 qualification

Compared published 0.32.0-privfloe.1 (byte-identical to the installed CLI) with the extracted Linux x64 0.33.0-privfloe.1 binary, SHA-256 `3972b32834a80b6dc2d50d8cf439ed3016d86cc43c751c9231ebe7906f2b073c`. Bun 1.4.5, Node 26.15.1, CPUs 0 and 1 for the paired gates.

All nine fast budgets passed at six and 36 alternating pairs. At 36 pairs, cold build took 16.936 → 16.863 ms, 25-file check 17.471 → 17.472 ms, emitted runtime 0.630 → 0.611 ms, local edit 0.120 → 0.122 ms, TypeScript-backed edit 0.366 → 0.367 ms and hover 0.036 → 0.037 ms. Peak server RSS was 49,564 → 49,736 KiB. Fifty tests took 156.165 → 157.036 ms; peak RSS was 30,450 → 30,444 KiB.

Six 0.32 self-pairs calibrated the limits. All 16 scale and generated-code budgets passed at six alternating pairs. Values are medians (ranges) in ms unless labeled. Paired change is the median of individual ratios. The final three rows use 18 warm repeats per binary in opposite orders and ten alternating 80-edit sessions per binary.

| Workload | 0.32 | 0.33 | Paired change | Limit |
|---|---:|---:|---:|---:|
| First build, 1,000 files | 335.615 (333.773–344.905) | 340.478 (319.680–346.042) | 0.1% | 7.7% |
| Repeat build | 23.656 (22.488–24.367) | 23.174 (21.367–23.793) | -1.8% | 9.5% |
| Shared dependency watch edit | 162.404 (158.854–166.548) | 161.366 (158.738–165.795) | 0.3% | 6.0% |
| 64 buffers, peak RSS (MiB) | 534.861 (508.719–545.211) | 525.633 (518.898–540.313) | -0.9% | 2.5% |
| 64 buffers, worst edit tail | 31.321 (28.806–34.584) | 32.105 (30.342–33.490) | 0.5% | 7.2% |
| Churn, peak RSS (MiB) | 148.986 (146.141–155.926) | 148.951 (144.750–175.152) | -0.1% | 20.0% |
| Churn, worst dependency edit | 80.790 (78.844–82.065) | 81.684 (79.766–83.296) | 0.8% | 20.0% |
| Pattern matching | 0.091 (0.088–0.109) | 0.091 (0.088–0.093) | -2.4% | 7.2% |
| Nested | 0.119 (0.112–0.138) | 0.123 (0.117–0.126) | 4.1% | 7.0% |
| Pipes | 0.113 (0.111–0.116) | 0.114 (0.110–0.115) | -0.4% | 7.1% |
| Partials | 0.105 (0.099–0.110) | 0.107 (0.099–0.109) | 2.7% | 7.2% |
| Collections | 1.887 (1.855–2.076) | 1.903 (1.819–1.953) | -0.4% | 4.9% |
| Records | 0.241 (0.239–0.245) | 0.240 (0.233–0.245) | -0.2% | 2.6% |
| Propagation | 2.120 (2.082–2.224) | 2.092 (2.057–2.157) | -1.4% | 20.0% |
| Strings | 0.906 (0.872–0.934) | 0.872 (0.847–0.930) | -3.1% | 6.9% |
| Generated benchmark bundle (bytes) | 746 (746–746) | 746 (746–746) | 0.0% | 0.0% |
| Warm 50-file check | 4.467 (3.919–5.711) | 4.530 (4.045–5.224) | — | — |
| Service, disk cache cleared | 6.669 (6.176–7.642) | 6.465 (6.171–12.647) | — | — |
| Burst peak RSS (MiB) | 60.236 (42.078–81.465) | 59.895 (56.105–78.059) | — | — |

No broad speedup: repeat builds improved slightly while the nested runtime case was 4.1% slower by paired ratios. All eight [long-term targets](README.md#performance-targets) remain open.

## 0.32 qualification

Compared published 0.31.0-privfloe.1 (identical to the installed CLI) with the staged Linux x64 0.32.0-privfloe.1 archive from 974032fc357b. Executable SHA-256: `7b45cfe3c2df68feba9b5666ac690522e39b19e01bc09965f56deac9a7e0ba55`. Bun 1.4.5, Node 26.15.1, CPUs 0 and 1 for the paired gates.

All nine fast budgets passed at six and 36 alternating pairs. At 36 pairs, cold build took 17.358 → 17.272 ms, 25-file check 17.657 → 17.900 ms, emitted runtime 0.471 → 0.451 ms, local edit 0.122 → 0.122 ms, TypeScript-backed edit 0.367 → 0.367 ms and hover 0.037 → 0.037 ms. Peak server RSS was 49,438 → 49,628 KiB. Fifty tests took 159.002 → 159.450 ms; peak RSS stayed at 30,448 KiB.

Six 0.31 self-pairs calibrated the limits before comparison. The first six comparison pairs missed one limit: worst dependency edit rose 10.4% (83.206 → 91.339 ms; limit 5.3%). Three candidate maxima exceeded 100 ms. All 16 limits passed over 12 alternating pairs with the same binaries and thresholds. The longer run still had outliers, including a 203 ms dependency edit. Do not infer consistently faster tail latency.

Medians (ranges) in ms unless labeled otherwise. Paired change is the median of individual ratios, not the ratio of column medians. The three unbudgeted rows use 18 warm repeats per binary in opposite orders and ten alternating 80-edit sessions per binary.

| Workload | 0.31 | 0.32 | Paired change | Limit |
|---|---:|---:|---:|---:|
| First build, 1,000 files | 350.636 (332.643–404.522) | 338.333 (321.750–608.361) | -2.6% | 6.2% |
| Repeat build | 24.100 (21.248–28.008) | 23.729 (22.339–40.504) | 1.0% | 20.0% |
| Shared dependency watch edit | 174.134 (161.775–193.715) | 163.582 (160.782–307.405) | -3.0% | 6.4% |
| 64 buffers, peak RSS (MiB) | 569.859 (544.750–595.176) | 533.480 (503.008–546.102) | -6.8% | 7.4% |
| 64 buffers, worst edit tail | 34.416 (30.140–44.832) | 34.312 (29.878–46.973) | -5.6% | 7.9% |
| Churn, peak RSS (MiB) | 151.500 (148.086–189.105) | 149.143 (144.852–186.086) | -2.7% | 20.0% |
| Churn, worst dependency edit | 84.219 (77.958–102.341) | 82.463 (77.197–202.661) | -1.7% | 5.3% |
| Pattern matching | 0.095 (0.088–0.138) | 0.092 (0.088–0.117) | -3.6% | 3.0% |
| Nested | 0.122 (0.109–0.148) | 0.120 (0.110–0.137) | -1.0% | 13.6% |
| Pipes | 0.115 (0.110–0.118) | 0.113 (0.110–0.119) | 0.6% | 3.9% |
| Partials | 0.105 (0.101–0.112) | 0.107 (0.101–0.112) | 0.6% | 4.3% |
| Collections | 1.924 (1.822–2.005) | 1.908 (1.831–2.172) | 0.3% | 9.4% |
| Records | 0.248 (0.234–0.426) | 0.244 (0.237–0.257) | -2.3% | 11.9% |
| Propagation | 2.185 (2.072–2.886) | 2.197 (2.087–4.489) | 0.5% | 5.4% |
| Strings | 0.920 (0.861–1.021) | 0.931 (0.862–1.145) | -0.3% | 11.6% |
| Generated benchmark bundle (bytes) | 746 (746–746) | 746 (746–746) | 0.0% | 0.0% |
| Warm 50-file check | 5.639 (4.659–7.686) | 5.294 (4.372–7.481) | — | — |
| Service, disk cache cleared | 8.234 (6.918–13.272) | 8.373 (7.533–10.727) | — | — |
| Burst peak RSS (MiB) | 61.736 (54.984–81.938) | 63.174 (43.172–91.910) | — | — |

Peak memory fell with 64 open buffers and during dependency churn, but rose slightly in the shorter burst test. All eight [stretch targets](README.md#performance-targets) remain open. The repeat build was 1.0% slower by paired ratios despite its lower column median.

## 0.31 qualification

Compared published `0.30.0-privfloe.1` with `0.31.0-privfloe.1` built from `83727e95287e` on Linux x64 (Bun 1.4.5, Node 26.15.1). Candidate executable SHA-256: `a353400696bd049ed09ce79aab1603339324478c9a5c0df2c4dee8867778772a`.

All nine fast budgets passed at six and 36 alternating pairs on CPUs 0 and 1. Across 36 pairs, cold build median was 16.850 → 16.899 ms, 25-file check 17.411 → 17.452 ms, emitted runtime 0.666 → 0.664 ms, local edit 0.121 → 0.120 ms, TypeScript-backed edit 0.360 → 0.366 ms and hover 0.036 → 0.036 ms. Server peak RSS was 49,132 → 49,424 KiB. The 50-test run took 154.852 → 155.778 ms and used 30,448 → 30,454 KiB.

All 16 scale limits passed. The first calibration showed unstable short generated workloads. Before measuring the candidate, we increased the batch and round counts, capped timing and memory allowances at 20%, and recalibrated with six 0.30 self-pairs. The table uses six alternating comparison pairs on the same CPUs. Values are medians (ranges) in milliseconds unless labeled otherwise. Change is the median of paired ratios, so its sign can differ from the change between column medians. The limit is the maximum permitted increase.

| Scale workload | 0.30 | 0.31 | Paired change | Limit |
|---|---:|---:|---:|---:|
| First build, 1,000 files | 339.200 (328.723–350.323) | 339.909 (328.036–347.823) | -1.1% | 20.0% |
| Repeat build | 30.356 (29.208–30.904) | 21.946 (21.331–23.472) | -26.7% | 20.0% |
| Shared dependency watch edit | 166.781 (162.240–168.556) | 162.835 (160.807–164.845) | -1.8% | 8.8% |
| 64 buffers, peak RSS (MiB) | 569.584 (539.328–575.152) | 563.514 (555.590–573.809) | -0.8% | 3.8% |
| 64 buffers, worst edit tail | 34.316 (31.304–35.854) | 33.639 (32.680–33.935) | -2.4% | 20.0% |
| Churn, peak RSS (MiB) | 147.053 (145.230–149.465) | 150.529 (146.617–159.215) | 2.5% | 19.4% |
| Churn, worst dependency edit | 80.418 (76.849–82.562) | 80.952 (78.453–82.666) | 0.1% | 20.0% |
| Pattern matching | 0.092 (0.088–0.095) | 0.093 (0.088–0.094) | 0.1% | 20.0% |
| Nested | 0.120 (0.110–0.129) | 0.120 (0.111–0.128) | 0.4% | 16.0% |
| Pipes | 0.114 (0.111–0.115) | 0.111 (0.110–0.117) | -1.0% | 15.4% |
| Partials | 0.105 (0.103–0.108) | 0.103 (0.101–0.108) | -1.5% | 17.8% |
| Collections | 1.856 (1.824–2.217) | 1.847 (1.810–2.091) | -0.3% | 7.3% |
| Records | 0.245 (0.236–0.249) | 0.243 (0.238–0.251) | 0.2% | 6.5% |
| Propagation | 2.171 (2.107–2.207) | 2.133 (2.050–2.180) | -2.2% | 20.0% |
| Strings | 1.325 (1.256–1.349) | 0.904 (0.879–0.914) | -31.8% | 11.0% |
| Generated benchmark bundle (bytes) | 807 (807–807) | 746 (746–746) | -7.6% | 0.0% |

Separate stretch checks: 18 warm repeats per binary in opposite orders, and ten alternating 80-edit sessions per binary.

| Workload | 0.30 | 0.31 |
|---|---:|---:|
| Warm 50-file check | 4.45 (4.05–5.74) | 4.20 (3.98–4.73) |
| Service, disk cache cleared | 6.60 (6.11–12.77) | 6.69 (6.13–12.33) |
| Burst peak RSS (MiB) | 64.99 (58.38–78.51) | 60.76 (51.45–78.78) |

The repeat build met the 22 ms stretch target. First build, watch edit, warm check, burst memory and 1,920-edit churn memory missed their targets. Peak churn memory rose 2.5% in paired runs; the overlapping ranges do not establish a general memory improvement. Compare within this run: the new scale gate pins CPU affinity and interleaves binaries, unlike earlier standalone measurements.

## 0.30 qualification

Compared published `0.29.0-privfloe.1` with `0.30.0-privfloe.1` from `4b4ec476f4df` on Linux x64 (Bun 1.4.5, Node 26.15.1). Candidate executable SHA-256: `0d280177f02f57a43ee086d428fe9f75d6c81660d351bccad0fca1fbb625320d`.

All nine budgets passed at six and 36 alternating pairs on CPUs 0 and 1. Across 36 pairs, cold build median was 17.200 → 16.985 ms, 25-file check 17.758 → 17.499 ms, emitted runtime 0.675 → 0.667 ms, local edit 0.120 → 0.124 ms, TypeScript-backed edit 0.370 → 0.362 ms and hover 0.036 → 0.037 ms. Server peak RSS was 49,072 → 49,180 KiB. The 50-test run took 159.946 → 158.299 ms and used 30,454 → 30,404 KiB.

The scale probes below report medians (ranges). Shared edits and warm checks improved. Repeat builds and dependency churn memory regressed; none of the six stretch targets was met.

| Workload | 0.29 | 0.30 |
|---|---:|---:|
| First 1,000-file build, ms | 268.39 (260.48–282.32) | 264.60 (258.03–282.82) |
| Repeat build, ms | 22.92 (21.35–25.53) | 24.51 (22.08–26.41) |
| Shared dependency watch edit, ms | 121.61 (111.66–126.37) | 113.13 (109.38–123.59) |
| Warm 50-file check, ms | 4.39 (3.92–5.36) | 4.21 (4.09–4.86) |
| Warm service, disk cache cleared, ms | 6.57 (6.25–10.54) | 7.07 (6.15–13.83) |
| 80-edit peak RSS, MiB | 60.40 (56.42–78.16) | 58.08 (43.65–64.46) |
| 1,920-edit dependency churn peak RSS, MiB | 104.63 (100.93–158.12) | 111.60 (102.23–156.70) |

Scale builds used ten rounds. The 50-file check combines two ten-round runs in opposite orders, excluding each first check. Editor measurements used ten fresh sessions per compiler per workload, alternating order. Churn used ambient types, dependency changes and 120 trials per session.

The first candidate passed the paired budgets but slowed the generated collection workload from 0.63 to 1.90 ms per 8,192 calls. Direct primitive equality removed the structural helper from the hot loop. The first optimized run still measured 0.66 → 1.02 ms. Across eight runs alternating compiler order, the median of run medians was 0.65 (0.64–0.67) → 0.48 (0.44–1.02) ms. The tree-shaken workload bundle fell from 868 to 569 bytes. The separate inline filter-map benchmark over 1,048,576 values took 2.68 → 2.28 ms in groups of eight and 1.29 → 1.03 ms in groups of 1,024; its bundle fell from 549 to 250 bytes.

## 0.29 qualification

Compared published `0.28.0-privfloe.1` with `0.29.0-privfloe.1` from `6dc0d928193d` on Linux x64 (Bun 1.4.5, Node 26.15.1). Candidate executable SHA-256: `4c86f07820cc63d21f83632638abda8630473b9c423ad654a8b26d7c7daf4469`.

All nine release budgets passed at six and 36 alternating pairs on CPUs 0 and 1. In the longer run, cold build median was 17.17 → 17.07 ms, 25-file check 17.61 → 17.65 ms, local edit 0.120 → 0.122 ms, TypeScript-backed edit 0.365 → 0.370 ms and hover 0.036 → 0.037 ms. Server peak RSS was 48,696 → 49,062 KiB. Emitted runtime was 0.614 → 0.604 ms. The 50-suite run took 157.42 → 157.48 ms with peak RSS of 30,448 → 30,424 KiB.

Separate scale measurements below show medians (ranges). None of the six stretch targets was met. The initial build improved, but repeat builds and shared dependency edits were effectively flat.

| Workload | 0.28 | 0.29 |
|---|---:|---:|
| First 1,000-file build, ms | 273.88 (257.81–314.42) | 257.15 (255.67–286.07) |
| Repeat build, ms | 25.98 (23.27–26.78) | 26.06 (22.48–26.26) |
| Shared dependency edit, ms | 122.55 (117.10–123.95) | 123.15 (118.91–125.43) |
| Warm 50-file check, ms | 4.26 (3.98–5.13) | 4.67 (4.11–5.21) |
| Warm service, disk cache cleared, ms | 6.56 (6.15–8.53) | 6.41 (6.14–7.19) |
| 80-edit peak RSS, MiB | 67.03 (50.52–78.61) | 73.68 (54.59–84.13) |
| 1,920-edit dependency churn peak RSS, MiB | 112.84 (102.28–152.92) | 104.62 (101.49–146.95) |

`performance-baseline.ts --scale` ran five rounds. The first three-round `compiler-performance.ts` run suggested a warm service slowdown (7.07 → 11.75 ms). Two ten-round runs in opposite orders did not reproduce it: the table pools 18 repeat samples per binary. Ordinary cached checks were slower.

`bench_edits.ts` ran ten fresh sessions per binary per workload, alternating order. Churn used `FLOE_LSP_AMBIENT=1 FLOE_LSP_DEPENDENCY_CHANGES=1 FLOE_LSP_TRIALS=120`. Median final RSS fell from 111.52 to 100.21 MiB with churn but rose from 63.48 to 73.68 MiB in short bursts. Median worst tail per session was 48.42 → 51.03 ms with churn and 31.76 → 29.18 ms for bursts. The ranges overlap; these results do not establish a general memory reduction.

## RC2 qualification

Published `1.0.0-privfloe.1` versus stripped `1.0.0-privfloe.2` from `37c10187c303`, Linux x64, Bun 1.4.5, Node 26.15.1. The initial six alternating pairs failed one budget: 25-file check p95 rose from 21.97 to 36.26 ms. With 36 pairs on the same CPUs (0,1), independent workspaces and unchanged thresholds, all nine passed. The larger sample had 144 checks per binary and p95 of 19.59 → 19.44 ms.

| Paired median | RC1 | RC2 |
|---|---:|---:|
| Cold build (ms) | 17.04 | 17.32 |
| 25-file check (ms) | 18.01 | 17.71 |
| 250k runtime (ms) | 0.661 | 0.680 |
| Warm edit (ms) | 0.119 | 0.125 |
| Foreign edit (ms) | 0.368 | 0.368 |
| Hover (ms) | 0.036 | 0.037 |
| Server peak (KiB) | 48,754 | 48,656 |
| 50 suites (ms) | 161.73 | 161.46 |
| Test peak (KiB) | 30,392 | 30,448 |

Separate sequential measurements below are directional, not paired release budgets. Five fresh 64-file builds per case excluded setup and removed outputs and disk caches, without flushing the OS cache. Pure median fell from 89.23 to 84.80 ms and configured from 71.17 to 64.95 ms. On the 40-file service fixture the repeat check went from 6.29 to 5.94 ms, but a body-edit build went from 30.30 to 30.96 ms. Generated output stayed at 2,797 bytes (549 bundled).

| Scale or editor workload | RC1 | RC2 | Stretch target |
|---|---:|---:|---:|
| 50-file warm check (ms) | 4.64 | 5.12 | <4 |
| 1,000-file first build (ms) | 273.05 | 269.27 | <250 |
| 1,000-file repeat build (ms) | 22.87 | 26.51 | <30 |
| 1,000-file shared body watch edit (ms) | 126.02 | 128.22 | — |
| 80-edit peak (MiB) | 58.1 | 42.0 | <50 |
| 1,920 edits with dependency changes, peak (MiB) | 102.8 | 104.0 | <90 |

Each editor workload used one session per binary. Maximum burst tail fell from 29.22 to 27.64 ms over five bursts and from 62.62 to 47.93 ms over 120 bursts with ambient types and changing dependencies. Long-session peak memory still needs work. Avoiding duplicate reads and emitted-body copies did not produce a general watch speedup.

## RC1 qualification

Published `0.27.0-privfloe.2` versus stripped `1.0.0-privfloe.1` from `467dcf12195a`, Linux x64, Bun 1.4.5, Node 26.15.1. All nine budgets passed six alternating pairs on CPUs 0,1. Median cold build 16.60 → 16.93 ms, 25-file check 17.56 → 17.44 ms, runtime 0.732 → 0.625 ms, warm edit 0.130 → 0.141 ms, foreign edit 0.385 → 0.364 ms, hover 0.041 → 0.044 ms, server peak 48,896 → 48,596 KiB, 50-suite run 149.79 → 151.02 ms and test peak 30,314 → 30,370 KiB.

| Separate workload, median (min–max) | 0.27 | RC1 |
|---|---:|---:|
| First build, 1 file (ms) | 25.80 (23.15–30.63) | 25.15 (24.17–38.99) |
| First build, 50 files (ms) | 40.16 (36.99–59.32) | 40.32 (38.03–41.59) |
| First build, 1,000 files (ms) | 267.57 (261.69–284.71) | 292.26 (270.16–315.50) |
| Repeat build, 1,000 files (ms) | 25.44 | 24.96 |
| Body edit, 40 files (ms) | 31.74 (28.57–31.94) | 31.12 (30.06–32.27) |
| Vite HMR (ms) | 2.70 (1.85–7.08) | 1.95 (1.60–3.62) |
| Editor burst tail (ms) | 25.79 (22.98–41.58) | 27.02 (23.16–49.71) |
| Burst peak / final RSS (MiB) | 60.91 (42.78–77.61) / 59.70 | 63.25 (57.02–88.93) / 61.53 |
| Dependency edit (ms) | 47.80 (44.29–58.47) | 50.31 (44.32–77.92) |
| Dependency peak / final RSS (MiB) | 134.80 (100.40–139.54) / 132.94 | 99.88 (96.47–104.80) / 99.34 |

Five standalone rounds, three service rounds, twelve paired 80-edit bursts and six paired 384-edit runs with 24 dependency changes. The first large build took 9% longer, ordinary bursts used more memory and dependency edits slowed even though peak RSS fell in the six short dependency runs. Neither memory stretch target was met.

With `FLOE_LSP_AMBIENT=1 FLOE_LSP_DEPENDENCY_CHANGES=1 FLOE_LSP_TRIALS=120 bun tests/lsp/bench_edits.ts CLI`, a single 1,920-edit session per compiler ended at 100.80 → 101.21 MiB. The last 20 samples had median RSS 100.92 → 100.85 MiB. Median dependency latency was 52.90 → 47.36 ms. The short-run memory advantage did not persist.

### Generated output

`bun run bench:generated` stayed at 2,797 JS bytes and 549 bundled. The seven-case bundle remained 868 bytes versus 508 handwritten. Using unchanged 0.27 store sources, `floe build src --emit js` and `bun build --minify` produced identical sizes for `checkout.js` (10,008 bytes, 1,255 bundled). The `emitted_simplification` fixture with repeated `filterMap` and dynamic updates fell from 2,610 to 2,317 bytes and from 575 to 465 bundled. Node and Bun agreed on values, omission and evaluation order. Node mapped the thrown error to the Floe line; Bun running the TypeScript fixture directly reported the generated TypeScript location.

## 0.27 qualification

Published 0.26 versus the stripped 0.27 Linux x64 CLI from `3c5603971a96`. All nine budgets passed six alternating pairs on CPUs 0,1. Median cold build 16.72 → 16.59 ms, 25-file check 17.39 → 17.23 ms, runtime 0.681 → 0.625 ms, warm edit 0.126 → 0.131 ms, foreign edit 0.366 → 0.358 ms, hover 0.039 → 0.042 ms, server peak 49,050 → 48,984 KiB, 50-suite run 151.67 → 153.34 ms and test peak 30,334 → 30,332 KiB.

| Separate workload (median) | 0.26 | 0.27 |
|---|---:|---:|
| First / repeat 1,000-file build | 273.70 / 24.95 ms | 266.56 / 25.55 ms |
| First / repeat 50-file build | 37.64 / 5.02 ms | 41.52 / 5.57 ms |
| Warm 50-file check | 4.33 ms | 4.72 ms |
| Watch edit / Vite HMR | 46.35 / 2.29 ms | 44.82 / 2.94 ms |
| Editor burst peak | 59.45 MiB | 62.77 MiB |
| Ambient dependency peak | 100.84 MiB | 106.96 MiB |
| Dependency edit | 49.86 ms | 50.48 ms |
| 40-file uncached / repeat service check | 8.95 / 6.89 ms | 8.85 / 6.67 ms |
| 40-file body-edit build | 29.57 ms | 33.92 ms |

Five standalone rounds, twelve paired bursts, six paired ambient runs of 24 edits and three service rounds. The larger initial build improved, but small builds, HMR and editor memory rose. These are separate probes, not a change to the budgets. The generated benchmark stayed at 2,797 JS bytes and 549 bundled; the lookup fixture emitted a direct nullish fallback without a continuation.

## 0.26 qualification

Published 0.25 versus optimized Linux x64 archive from `cee4b46bd89e`. Medians (min–max) for five standalone rounds, twelve alternating editor pairs and six dependency-change pairs using the commands above.

| Workload | 0.25 | 0.26 | Stretch target |
|---|---:|---:|---:|
| First 1,000-file build | 263.34 ms (258.25–287.51) | 260.21 ms (255.70–274.41) | < 250 ms |
| Repeat 1,000-file build | 32.30 ms (28.76–32.91) | 25.44 ms (24.81–26.57) | < 30 ms |
| Warm 50-file CLI check | 4.40 ms (4.08–4.92) | 4.24 ms (4.11–5.78) | < 4 ms |
| Editor burst peak RSS | 59.99 MiB (51.25–85.25) | 62.67 MiB (42.46–85.50) | < 50 MiB |
| Dependency churn peak RSS | 93.81 MiB (82.50–102.78) | 95.10 MiB (80.14–103.13) | < 90 MiB |
| First 50-file build | 40.23 ms (38.08–40.88) | 38.51 ms (36.27–43.15) | — |
| Repeat 50-file build | 5.21 ms (5.07–6.73) | 5.16 ms (4.97–5.67) | — |

Skipping redundant cache reads brought repeat large builds below 30 ms, a 21.2% improvement. The other four stretch targets remain open. Both editor RSS medians increased, with wide overlapping ranges. Neither fixture demonstrates a memory saving.

All nine mandatory budgets passed at six pairs on CPUs 0 and 1. Cold build went from 17.18 to 16.57 ms, 25-file check from 17.51 to 17.17 ms, runtime from 0.718 to 0.495 ms and foreign edit from 0.384 to 0.365 ms. Local edit increased from 0.127 to 0.139 ms and hover from 0.041 to 0.043 ms; both p95s decreased. Server peak rose from 48,950 to 49,000 KiB. The 50-suite run went from 149.88 to 152.98 ms and peak RSS from 30,328 to 30,334 KiB. Standalone versus service-backed 0.26 checks took 22.96 versus 4.64 ms; builds took 42.44 versus 24.44 ms.

A separate 100-file CLI comparison used six alternating pairs and checked recovered output against a clean build. Reuse helps unchanged builds more than edits that invalidate the graph. Deletion showed the largest slowdown (+2.19 ms).

| Step | 0.25 median ms | 0.26 median ms |
|---|---:|---:|
| first | 64.98 | 63.16 |
| repeat | 6.87 | 6.36 |
| single | 50.18 | 50.81 |
| same-size | 37.05 | 36.33 |
| dependency | 38.60 | 37.31 |
| config | 50.47 | 51.43 |
| rename | 51.07 | 51.87 |
| delete | 48.75 | 50.94 |
| failed | 6.90 | 6.16 |
| repair | 50.85 | 51.37 |

`bun run bench:generated` reports median batch time in ms (sampled bytes per call; sampling is approximate). The direct filterMap loop reduced the collection export from 456 to 424 bytes and the bundle from 900 to 868 bytes. Handwritten TS still bundled to 508 bytes. Matching, nested matching and partial application timings rose despite unchanged retained export sizes; the absolute differences were under 0.06 ms per batch. Do not extrapolate these microbenchmarks to whole applications.

| Workload | 0.25 | 0.26 | Handwritten TS |
|---|---:|---:|---:|
| matching | 0.036 (0.13) | 0.067 (0.40) | 0.066 (0.00) |
| nested | 0.030 (0.00) | 0.084 (0.39) | 0.082 (0.15) |
| pipes | 0.071 (1.20) | 0.069 (0.14) | 0.068 (0.13) |
| partials | 0.028 (0.13) | 0.071 (0.40) | 0.069 (0.14) |
| collections | 0.732 (547.59) | 0.658 (498.17) | 0.595 (493.18) |
| records | 0.066 (35.05) | 0.061 (37.83) | 0.058 (43.30) |
| propagation | 0.622 (771.61) | 0.676 (746.34) | 0.689 (774.23) |

## 0.25 qualification

Linux x64, published 0.24 versus the optimized archive from `cc29b7b584e8`. Medians (min–max) for five standalone rounds, twelve alternating editor pairs and six dependency-change pairs.

| Workload | 0.24 | 0.25 | Stretch target |
|---|---:|---:|---:|
| First 1,000-file build | 270.60 ms (262.49–296.13) | 261.86 ms (249.99–266.23) | < 250 ms |
| Repeat 1,000-file build | 30.54 ms (28.57–32.41) | 32.27 ms (31.54–32.46) | < 30 ms |
| Warm 50-file CLI check | 4.90 ms (4.79–5.87) | 4.49 ms (3.98–4.72) | < 4 ms |
| Editor burst peak RSS | 64.61 MiB (44.36–96.00) | 61.78 MiB (42.27–83.87) | < 50 MiB |
| Dependency churn peak RSS | 96.35 MiB (88.57–119.80) | 92.71 MiB (81.02–101.98) | < 90 MiB |
| First 50-file build | 39.23 ms (34.95–50.68) | 40.59 ms (39.07–42.46) | — |
| Repeat 50-file build | 5.57 ms (5.51–6.32) | 5.17 ms (5.04–5.65) | — |

None of the five stretch medians met the target. The first large build and warm check improved, but the repeat large build slowed by 1.73 ms. Keep these targets for the next round. Both editor medians fell with overlapping ranges. The 128-call snapshot fixture released at least 17,424 bytes of resolution entries; that is retained data, not a process RSS guarantee. For 100 sibling imports, parent configuration lookups fell from 312 to 212 on build and 105 to 5 on check.

All nine mandatory budgets passed on CPUs 0 and 1 at six pairs. Cold build fell from 17.28 to 16.71 ms, the 25-file check from 17.66 to 17.29 ms, runtime from 0.750 to 0.572 ms and foreign edit from 0.397 to 0.367 ms. Local edit rose from 0.127 to 0.131 ms, hover from 0.041 to 0.043 ms and server peak from 48,636 to 48,894 KiB. The 50-suite run went from 149.90 to 150.38 ms and its peak from 30,234 to 30,308 KiB. On 0.25, standalone versus long-lived TypeScript-backed checks took 23.36 versus 4.21 ms; builds took 43.02 versus 24.93 ms.

### Generated JavaScript versus handwritten TypeScript

`bench:generated` workload medians in ms per batch, with V8 sampled allocation bytes per call in parentheses. Small differences are noisy; a zero sample does not prove zero allocation.

| Workload | 0.24 | 0.25 | TypeScript |
|---|---:|---:|---:|
| Matching | 0.099 (95.14) | 0.071 (0.81) | 0.067 (2.42) |
| Nested matching | 0.032 (0.27) | 0.027 (0.15) | 0.025 (0.13) |
| Pipes | 0.031 (0.13) | 0.027 (0.14) | 0.025 (0.00) |
| Partials | 0.038 (0.13) | 0.025 (0.00) | 0.024 (0.13) |
| Collections | 0.750 (557.87) | 0.739 (561.29) | 0.588 (501.58) |
| Records | 0.083 (40.37) | 0.057 (39.75) | 0.055 (43.44) |
| Propagation | 0.621 (757.74) | 0.643 (771.95) | 0.667 (754.41) |

The workload bundle shrank from 914 to 900 bytes versus 508 for TypeScript. Matching retained 77 bytes instead of 91. Collections account for most of the remaining gap (456 versus 94 retained bytes). Propagation slowed relative to 0.24.

## 0.24 qualification

Linux x64, published 0.23 versus the optimized archive from `1145f65ca8ef`. Medians (min–max) for five standalone rounds, twelve alternating editor pairs and six dependency-change pairs.

| Workload | 0.23 | 0.24 | Stretch target |
|---|---:|---:|---:|
| First 1,000-file build | 259.96 ms (255.67–281.72) | 263.51 ms (257.01–269.36) | < 250 ms |
| Repeat 1,000-file build | 33.72 ms (33.61–36.04) | 31.66 ms (28.20–33.99) | < 32 ms |
| Warm 50-file CLI check | 5.01 ms (5.00–5.20) | 4.78 ms (4.56–5.52) | < 4 ms |
| Editor burst peak RSS | 68.46 MiB (55.43–83.03) | 75.98 MiB (58.89–95.86) | < 50 MiB |
| Dependency churn peak RSS | 90.53 MiB (87.70–109.40) | 94.08 MiB (81.12–110.99) | < 90 MiB |
| First 50-file build | 38.15 ms (37.23–41.42) | 39.08 ms (37.99–42.60) | — |
| Repeat 50-file build | 5.89 ms (5.70–7.00) | 5.72 ms (5.64–6.74) | — |

Only repeat build met its stretch goal. Both editor memory medians rose despite overlapping ranges. The dependency run was restarted after updating the benchmark to recognize the native TypeScript diagnostic for the same string-to-number error.

All nine mandatory budgets passed on CPUs 0 and 1 at six pairs. Cold build rose from 16.74 to 17.21 ms, the 25-file check from 17.22 to 17.60 ms, local edit from 0.125 to 0.133 ms and hover from 0.040 to 0.042 ms. The 50-suite run went from 149.38 to 150.50 ms and its peak from 30,300 to 30,302 KiB. Runtime fell from 0.688 to 0.635 ms, foreign edit from 0.363 to 0.356 ms and server peak from 48,690 to 48,334 KiB.

Seven alternating TypeScript-backed runs on 0.24 took 21.90 ms standalone versus 4.41 ms through the service for checks, and 44.00 versus 25.44 ms for builds. The filterMap fixture stayed at 2,211 emitted and 581 bundled bytes. For batches of 8 and 1,024 the inline medians were 3.146 → 2.984 and 1.278 → 1.294 ms; factory medians were 1.803 → 1.787 and 1.167 → 1.155 ms.

## 0.23 qualification

Linux x64, published 0.22 versus the stripped 0.23 archive from `2357cf8cbea4`. Medians (min–max) for five standalone rounds, twelve alternating editor pairs and six dependency-change pairs. The repeat-build and dependency targets below use the tighter 0.23 goals.

| Workload | 0.22 | 0.23 | Stretch target |
|---|---:|---:|---:|
| First 1,000-file build | 264.52 ms (257.97–273.81) | 252.62 ms (251.05–265.78) | < 250 ms |
| Repeat 1,000-file build | 37.60 ms (34.42–38.17) | 33.64 ms (33.11–36.84) | < 35 ms |
| Warm 50-file CLI check | 5.84 ms (5.11–6.01) | 4.62 ms (4.38–5.11) | < 4 ms |
| Editor burst peak RSS | 74.61 MiB (52.63–95.37) | 69.12 MiB (58.25–100.70) | < 50 MiB |
| Dependency churn peak RSS | 96.13 MiB (90.40–119.03) | 95.88 MiB (87.89–102.85) | < 90 MiB |
| First 50-file build | 43.21 ms (38.19–43.78) | 39.69 ms (37.00–42.13) | — |
| Repeat 50-file build | 6.52 ms (6.09–7.70) | 5.50 ms (5.33–6.25) | — |

All nine mandatory budgets passed on CPUs 0 and 1 at six pairs. Cold build rose from 16.61 to 16.71 ms, local edit from 0.127 to 0.132 ms, server peak RSS from 48,268 to 48,800 KiB, 50-suite time from 150.40 to 150.53 ms and test peak RSS from 30,254 to 30,282 KiB. The 25-file check fell from 17.28 to 17.16 ms, runtime from 0.704 to 0.651 ms and foreign edit from 0.351 to 0.347 ms. Hover stayed at 0.041 ms. Only the repeat build met its stretch goal. Editor ranges overlap; the dependency-churn difference is too small to claim a memory gain.

Seven alternating TypeScript-backed runs on 0.23 took 21.96 ms standalone versus 4.53 ms through the service for checks, and 44.52 versus 27.16 ms for builds. A fixture path collision invalidated an earlier run; the results above use a separate directory.

On Node v22.23.5, counting positive numbers with `Array.count` took 0.240 ms versus 1.510 ms for filter then length. Each batch visited 1,024 alternating-sign numbers 1,024 times, varying the first item and verifying the total, over twelve alternating rounds after four warm-ups. An initial JS build exposed a generic-arrow ambiguity in the module rewriter. These numbers use the corrected archive and both implementations compiled by 0.23.

The filterMap fixture stayed at 2,211 emitted and 581 bundled bytes. For batches of 8 and 1,024 the inline medians were 3.159 → 2.655 and 1.271 → 1.275 ms; factory medians were 1.863 → 1.834 and 1.133 → 1.140 ms. Sampled bytes per call were 236 → 234 and 10,532 → 10,655 inline, 181 → 179 and 10,520 → 10,570 for factories.

## 0.22 qualification

Linux x64, published 0.21 versus the stripped archive from `144a7dfddd34`. Medians (min–max) for five standalone rounds, twelve alternating editor pairs and six dependency-change pairs. Each version uses its own source syntax.

| Workload | 0.21 | 0.22 | Stretch target |
|---|---:|---:|---:|
| First 1,000-file build | 267.73 ms (262.17–272.71) | 257.14 ms (251.61–269.19) | < 250 ms |
| Repeat 1,000-file build | 33.57 ms (32.82–36.85) | 37.42 ms (33.90–38.35) | < 40 ms |
| Warm 50-file CLI check | 4.91 ms (4.48–5.04) | 5.33 ms (5.06–5.71) | < 4 ms |
| Editor burst peak RSS | 60.24 MiB (44.98–86.32) | 68.25 MiB (55.89–92.30) | < 50 MiB |
| Dependency churn peak RSS | 88.91 MiB (81.47–91.35) | 90.26 MiB (79.88–97.34) | < 100 MiB |
| First 50-file build | 38.12 ms (36.54–39.63) | 38.41 ms (37.18–40.45) | — |
| Repeat 50-file build | 5.46 ms (5.11–5.87) | 6.01 ms (5.87–6.41) | — |

All nine mandatory budgets passed on CPUs 0 and 1 at six pairs. Median cold build (16.60 → 16.78 ms), 25-file check (17.22 → 17.38 ms), local edit (0.128 → 0.145 ms), foreign edit (0.364 → 0.366 ms), hover (0.041 → 0.043 ms), 50-suite run (144.35 → 146.49 ms) and test peak RSS (30,246 → 30,292 KiB) rose. Runtime (0.623 → 0.619 ms) and server peak RSS (48,508 → 48,422 KiB) fell slightly. Two of five stretch targets passed. The large first build improved by 4%, but repeat builds and standalone checks slowed and editor memory did not improve.

On 0.22 alone, seven measured alternating TypeScript-backed runs took 22.82 ms standalone versus 5.16 ms with the service for checks, and 43.95 versus 24.15 ms for builds (medians). An initial run with a fixture-directory collision was discarded and repeated in isolation.

Node v22.23.5 filterMap emitted 2,231 → 2,211 bytes; the bundle stayed at 581 bytes. Inline batches of 8 and 1,024 took 2.172 → 2.149 and 1.302 → 1.301 ms; factory batches took 1.818 → 1.812 and 1.160 → 1.175 ms. Sampled bytes per call were 235 → 234 and 10,677 → 10,566 inline, 180 → 181 and 10,485 → 10,496 for factories. Small differences are not evidence of a general speedup.

The in-process probe in `crates/floe-core/tests/project_state.rs` compares fresh analysis with a clean check in the same project. With five samples in the unoptimized CI profile, 50 independent files took 6,632 → 21 µs (median); 50 files sharing a dependency took 9,339 → 3,111 µs. A synthetic large-body dependency probe reduced serialized data from 7,387,950 to 10,300 bytes and RSS growth from 7,840 to 576 KiB. These are isolated results, not standalone CLI or editor timings.

## 0.21 qualification

Linux x64, published 0.20 versus the optimized archive from `b13939f3`. Five standalone rounds, twelve paired editor bursts and six paired dependency runs. Ranges for builds and editor bursts show the minimum and maximum.

| Median workload | Fresh 0.20 | 0.21 | Target |
|---|---:|---:|---:|
| First 1,000-file build | 265.69 ms (261.37–269.71) | 270.05 ms (260.35–297.85) | < 250 ms |
| Repeat 1,000-file build | 41.05 ms (37.16–43.32) | 37.03 ms (33.61–37.68) | < 40 ms |
| Warm 50-file check | 4.44 ms (4.25–4.73) | 5.02 ms (4.62–5.04) | < 4 ms |
| Editor burst peak RSS | 72.13 MiB (60.01–98.36) | 68.08 MiB (59.09–97.77) | < 50 MiB |
| Dependency churn peak RSS | 105.35 MiB | 114.00 MiB | < 100 MiB |
| First 50-file build | 38.23 ms (37.52–49.94) | 38.67 ms (37.29–40.92) | — |
| Repeat 50-file build | 5.60 ms (5.34–5.91) | 6.18 ms (5.66–6.81) | — |

All nine mandatory budgets passed at six and 36 pairs. Only repeat builds cleared the five stretch targets. The 1,000-file repeat improved 9.8%, but small repeat builds and warm checks slowed, dependency churn used more memory, and first builds did not improve overall. Keep those misses visible for 0.22.

In separate CI-profile probes, a consumer of a 300-function module dropped from 22,542 to 12,638 allocations. A 128-file first publication made 10,761 statx calls instead of 12,821 with identical output. These local reductions are not end-to-end speedups.

### Generated JavaScript

Node v22.23.5, minified tree-shaken filterMap bundle; 12 alternating timed batches of 1,048,576 values per input size. The separate sampling pass includes collected objects.

| Metric | 0.20 | 0.21 |
|---|---:|---:|
| ESM bytes | 2400 | 2231 |
| Bundle bytes | 600 | 581 |
| inline, 8 items, median ms per batch | 3.57 | 3.15 |
| inline, 8 items, sampled bytes per call | 329 | 236 |
| inline, 1024 items, median ms per batch | 1.28 | 1.28 |
| inline, 1024 items, sampled bytes per call | 10580 | 10631 |
| factories, 8 items, median ms per batch | 3.05 | 2.98 |
| factories, 8 items, sampled bytes per call | 412 | 181 |
| factories, 1024 items, median ms per batch | 1.20 | 1.18 |
| factories, 1024 items, sampled bytes per call | 10656 | 10527 |

A shared loop initially slowed the large factory case from 1.27 to 2.96 ms. Separate loops per call site eliminated that regression. Small inputs benefited most; large-input differences are marginal. Both bundles preserved mappings and eliminated an unused export.

2,859 Rust tests, 557 Python tests, strict consumers, real package integrations, editors, browser examples and nine platform install, upgrade and rollback stages passed.

## 0.20 qualification

Linux x64, published 0.19 versus the optimized archive from `18234785`. Five standalone rounds, twelve paired editor bursts and six paired dependency runs. Ranges for builds and editor bursts show the minimum and maximum.

| Median workload | Fresh 0.19 | 0.20 | Target |
|---|---:|---:|---:|
| First 1,000-file build | 268.85 ms (258.82–277.35) | 269.29 ms (254.25–294.51) | < 250 ms |
| Repeat 1,000-file build | 38.60 ms (37.81–38.98) | 38.35 ms (37.65–38.69) | < 40 ms |
| Warm 50-file check | 5.67 ms (5.47–6.52) | 5.21 ms (4.92–5.75) | < 4 ms |
| Editor burst peak RSS | 65.75 MiB (53.14–86.16) | 62.27 MiB (44.63–88.77) | < 50 MiB |
| Dependency churn peak RSS | 101.85 MiB | 100.76 MiB | < 100 MiB |
| First 50-file build | 40.11 ms (38.81–44.32) | 38.29 ms (37.32–41.82) | — |
| Repeat 50-file build | 6.62 ms (6.27–7.99) | 6.36 ms (6.18–6.60) | — |

The initial six pairs flagged runtime p95 and warm edit latency. Both passed at 36 pairs (warm edits 0.118 → 0.125 ms median) and in a new six-pair run with unchanged thresholds. All nine budgets passed. First large builds were flat; only repeat builds cleared the five stretch targets.

2,855 Rust tests, 557 Python tests, strict Node and Bun consumers, editor actions, Neovim, store and browser examples, and all three platforms passed. Includes the rest-only array and named payload corrections (#272, #273); missing-arm fixes now distinguish partial coverage.

## 0.19 qualification

Linux x64, published 0.18 versus the optimized archive from `b8e5b62c`. Five standalone rounds, twelve paired editor bursts and six paired dependency runs. Ranges for builds and editor bursts show the minimum and maximum.

| Median workload | Fresh 0.18 | 0.19 | Target |
|---|---:|---:|---:|
| First 1,000-file build | 267.59 ms (260.87–270.63) | 259.94 ms (247.33–268.44) | < 250 ms |
| Repeat 1,000-file build | 41.48 ms (38.37–42.81) | 42.49 ms (38.01–43.52) | < 40 ms |
| Warm 50-file check | 4.69 ms (4.37–4.88) | 5.40 ms (5.27–5.58) | < 4 ms |
| Editor burst peak RSS | 61.97 MiB (45.46–79.36) | 70.58 MiB (44.74–80.13) | < 50 MiB |
| Dependency churn peak RSS | 109.36 MiB | 103.26 MiB | < 100 MiB |
| First 50-file build | 37.93 ms (36.07–40.01) | 40.88 ms (37.83–41.98) | — |
| Repeat 50-file build | 5.68 ms (5.48–5.99) | 6.51 ms (6.33–7.13) | — |

All nine budgets passed at six and 36 paired rounds. The first large build and dependency memory improved. Warm checks, repeat builds, small first builds and editor burst memory regressed. None of the five stretch targets was met.

2,846 Rust tests, 550 Python tests and all nine platform stages passed. Strict consumers exercised utilities with installed TypeScript, label edits under Node and Bun, and boolean tags. The downstream migration check now identifies overloads before attempting unsafe conversion. Unconstrained generic `Pick` sources and keys need a concrete shape or a TypeScript boundary.

## 0.18 qualification

Linux x64, published 0.17 versus the optimized archive from `dc5e3b25`. Five standalone rounds, twelve paired editor bursts and six paired dependency runs. Ranges for builds and editor bursts show the minimum and maximum.

| Median workload | Fresh 0.17 | 0.18 | Target |
|---|---:|---:|---:|
| First 1,000-file build | 264.93 ms (252.27–272.19) | 268.86 ms (259.48–272.34) | < 250 ms |
| Repeat 1,000-file build | 42.86 ms (42.59–47.53) | 41.89 ms (41.57–42.99) | < 40 ms |
| Warm 50-file check | 5.94 ms (5.47–6.33) | 4.94 ms (4.81–5.15) | < 4 ms |
| Editor burst peak RSS | 62.21 MiB (44.52–95.26) | 68.09 MiB (44.89–92.38) | < 50 MiB |
| Dependency churn peak RSS | 100.59 MiB | 107.01 MiB | < 100 MiB |
| First 50-file build | 40.69 ms (38.69–41.85) | 38.65 ms (37.45–40.93) | — |
| Repeat 50-file build | 6.95 ms (6.64–7.81) | 6.28 ms (6.02–6.96) | — |

All nine budgets passed at six and 36 paired rounds. Repeat builds and warm checks improved. The first large build slowed slightly and both editor memory medians rose. None of the five stretch targets was met.

2,834 Rust and 550 Python tests passed, including the unchanged optional-key contract. The downstream relationship migration passed 18 caller tests and an isolated rollback. TypeScript callers that require `undefined` rather than `null` still need a small adapter. All nine platform stages passed.

## Performance and polish qualification: 0.17.0-privfloe.1 candidate

Linux x64, installed 0.16 versus the stripped archive from `c7fda2f9`. Two of three roadmap targets passed. The repeat build improved but missed 40 ms in every round. The other four rows track earlier workloads for comparison.

| Median workload | Fresh 0.16 | Candidate | Target |
|---|---:|---:|---:|
| First 50-file build | 46.71 ms | 39.22 ms | — |
| Repeat 50-file build | 6.30 ms | 6.82 ms | — |
| First 1,000-file build | 424.23 ms | 266.04 ms | < 350 ms |
| Repeat 1,000-file build | 53.05 ms | 46.49 ms | < 40 ms |
| Warm 50-file check | 4.37 ms | 5.08 ms | — |
| Editor burst peak RSS | 69.04 MiB | 59.65 MiB | — |
| Dependency churn peak RSS | 150.34 MiB | 104.06 MiB | < 130 MiB |

**Builds.** Across five unrestricted rounds, first builds of 1,000 files took 420–446 ms before and 262–291 ms after. Repeat builds took 52–56 ms and 44–50 ms respectively. Smaller repeat builds and warm checks slowed by less than a millisecond. A shared-body change under watch took 138.62 ms before and 139.86 ms after.

**Editor.** Across six paired runs of 384 edits with alternating TypeScript signatures and checked diagnostics, peak RSS ranged from 150–164 MiB before and 94–152 MiB after. The median time from dependency write to diagnostics fell from 73.81 to 48.66 ms. Across twelve paired bursts, the median peak fell but the highest observed peak rose from 79.76 to 81.94 MiB.

**Budgets.** All nine passed at six pairs. The first 36-pair run failed cold module build p95 (26.82 → 50.05 ms) despite similar medians (19.02 → 19.53 ms). The failure did not recur in two further 36-pair runs with unchanged thresholds. All nine passed on CPUs 0–1 (cold p95 19.32 → 19.46 ms) and 4–5 (21.57 → 21.63 ms). The cause of the original spike is unresolved.

## Stabilization qualification: 0.16.0-privfloe.1 candidate

Linux x64, installed 0.15 versus the stripped archive from `9b737316`. The repeat build and warm check met their 50-file targets. The other five targets remain open. Local and scale medians use five rounds with unrestricted affinity. Editor memory uses twelve paired bursts and six paired dependency runs.

| Median workload | Fresh 0.15 | Candidate | Target |
|---|---:|---:|---:|
| First 50-file build | 50.37 ms | 49.38 ms | ≤ 45 ms |
| Repeat 50-file build | 9.36 ms | 6.78 ms | ≤ 7 ms |
| First 1,000-file build | 405.03 ms | 410.04 ms | ≤ 350 ms |
| Repeat 1,000-file build | 53.35 ms | 53.45 ms | ≤ 40 ms |
| Warm 50-file check | 7.55 ms | 5.02 ms | ≤ 6 ms |
| Editor burst peak RSS | 68.19 MiB | 59.55 MiB | ≤ 50 MiB |
| Dependency churn peak RSS | 167.50 MiB | 154.06 MiB | ≤ 140 MiB |

**Builds.** The 1,000-file first build regressed by 1.2% and the repeat was nearly flat. A shared-body change under watch improved from 142.30 to 134.29 ms. Faster filesystem probes did not translate into a faster full build.

**Editor.** Run `FLOE_LSP_AMBIENT=1 FLOE_LSP_DEPENDENCY_CHANGES=1 FLOE_LSP_TRIALS=24 bun tests/lsp/bench_edits.ts BINARY`. Each run includes 384 edits and alternates compatible and incompatible TypeScript signatures, requiring the matching diagnostic. Median time from dependency write to publication fell from 73.52 to 72.68 ms, and from final edit to publication from 54.39 to 53.66 ms. Peak memory varied widely: 162–188 MiB before and 150–201 MiB after. The lower median does not establish a lower worst case.

**Service.** The 40-file compiler workload's first service request took 15.36 → 32.48 ms in one run. Six additional alternating fresh-process pairs did not reproduce that slowdown (medians 14.72 → 12.57 ms). Repeat service checks in the original run took 15.23 → 13.87 ms. On a separate TypeScript-backed fixture, using the candidate service instead of a fresh candidate process cut checks from 21.78 to 4.95 ms and builds from 43.28 to 25.17 ms, with a 40.57 MiB service peak.

**Release gate.** All nine budgets passed at six and 36 pairs on CPUs 0 and 1. In the longer run, TypeScript-backed edits were nearly flat (0.435 → 0.433 ms), local edits rose from 0.209 to 0.212 ms and 50-suite test time rose from 140.45 to 141.27 ms. These controlled measurements use staged binaries and independent projects, unlike the unrestricted scale runs above.

## Adoption qualification: 0.15.0-privfloe.1 candidate

Linux x64, CPUs 0–15 unrestricted, installed 0.14 against the extracted release binary from `5ed13bd6`. Five local and scale rounds, twelve paired editor bursts, six paired dependency runs and 36 alternating budget rounds for TypeScript edits. None of the eight [stretch targets](README.md#performance-targets) passed in this comparison.

| Median workload | Fresh 0.14 | Candidate | Target |
|---|---:|---:|---:|
| First 50-file build | 49.43 ms | 51.26 ms | ≤ 45 ms |
| Repeat 50-file build | 8.18 ms | 9.84 ms | ≤ 8 ms |
| First 1,000-file build | 398.29 ms | 403.00 ms | ≤ 350 ms |
| Repeat 1,000-file build | 51.84 ms | 54.70 ms | ≤ 45 ms |
| Warm 50-file check | 6.30 ms | 8.35 ms | ≤ 7 ms |
| Editor burst peak RSS | 62.08 MiB | 60.20 MiB | ≤ 50 MiB |
| Dependency churn peak RSS | 176.62 MiB | 172.65 MiB | ≤ 150 MiB |
| TypeScript-backed edit | 0.63 ms | 0.95 ms | ≤ 0.55 ms |

**Budget investigation.** The six-round unrestricted gate failed on hover (0.262 → 0.425 ms) and a colocated repeat also failed (0.042 → 0.087 ms). Over 36 rounds hover was nearly flat (0.041 → 0.042 ms) but TypeScript edits exceeded the median limit. With both binaries freshly copied and byte-checked, all nine six-round budgets passed. Over 36 rounds those copies showed faster TypeScript edits (0.73 → 0.56 ms) but a runtime p95 failure (1.03 → 2.14 ms). Both compilers emitted identical code for that hot loop.

With `taskset -c 3,4` all nine budgets passed at both six and 36 rounds, with unchanged thresholds. The longer control measured 0.423 → 0.426 ms per TypeScript edit and 0.035 → 0.035 ms per hover. The unrestricted results are sensitive to run conditions; the controlled pass does not establish an editor latency improvement.

**Dependency changes.** Run `tests/lsp/bench_edits.ts` with `FLOE_LSP_AMBIENT=1 FLOE_LSP_DEPENDENCY_CHANGES=1 FLOE_LSP_TRIALS=24`. Across 384 edits per run, median final-edit latency fell from 54.32 to 53.77 ms. A shared-body change under watch in the 1,000-file fixture fell from 147.41 to 139.99 ms.

**Startup and reuse.** Avoiding an unused compiler fingerprint helps only when no cache entry needs reading or writing. In a separate 30-pair control with fresh copies, independent warm caches and 50 simple functions, checks took 5.31 → 5.30 ms and builds 7.10 → 7.05 ms. The standalone slowdown above did not reproduce consistently. In a two-file TypeScript project, the candidate service reduced median checks from 21.65 to 8.20 ms and builds from 46.47 to 28.14 ms, at 40.28 MiB peak worker RSS. For 40 nested modules, removing the disk check cache each time, local and resumed checks took 16.53 and 15.92 ms. Measure the actual project before keeping a worker resident.

## Freeze qualification: 0.14.0-privfloe.1 candidate

Linux x64, CPUs 0–15 unrestricted, installed 0.13 versus the stripped archive from `e6bf7a9c`. All nine budgets passed in both six and 36 alternating rounds. None of the eight [stretch targets](README.md#performance-targets) passed. Local and scale rows use five rounds, burst memory uses twelve pairs and TypeScript-backed edits use the longer budget run.

| Median workload | Fresh 0.13 | Candidate | Target |
|---|---:|---:|---:|
| First 50-file build | 48.65 ms | 51.21 ms | ≤ 45 ms |
| Repeat 50-file build | 8.63 ms | 9.99 ms | ≤ 8 ms |
| First 1,000-file build | 403.82 ms | 413.53 ms | ≤ 350 ms |
| Repeat 1,000-file build | 53.13 ms | 55.07 ms | ≤ 45 ms |
| Warm 50-file check | 6.65 ms | 8.23 ms | ≤ 7 ms |
| Concurrent editor update | 1.42 ms | 1.43 ms | ≤ 0.75 ms |
| Editor burst peak RSS | 68.94 MiB | 60.31 MiB | ≤ 50 MiB |
| TypeScript-backed edit | 0.71 ms | 0.84 ms | ≤ 0.55 ms |

The smaller editor memory footprint did not carry over to dependency churn. With `FLOE_LSP_AMBIENT=1 FLOE_LSP_DEPENDENCY_CHANGES=1 FLOE_LSP_TRIALS=24` on `tests/lsp/bench_edits.ts`, median peak RSS across six pairs of 384 edits was 179.56 versus 181.38 MiB. Median final-edit latency was 54.01 versus 54.41 ms. In the short TypeScript-backed budget fixture, p95 fell from 2.35 to 2.30 ms despite the slower median.

The CI-profile signature microbenchmark fell from 225.99 to 0.68 ms for 30 signatures over a function with 500 locals. That gain does not predict standalone build time. The unoptimized executable fingerprint alone took 153 ms on first use; the cache still checks the entire binary. With both optimized binaries copied side by side, separate warm caches and 30 alternating pairs of 50 simple functions, checks took 5.87 versus 5.83 ms and builds 7.77 versus 7.61 ms. That smaller control did not reproduce the slowdown above.

On the seven-round nested fixture, first builds improved from 51.25 to 49.54 ms, repeat builds rose from 7.93 to 9.53 ms and body edits rose from 33.38 to 34.75 ms. The 1,000-file shared-body watch update fell from 147.38 to 144.50 ms. For one TypeScript import, standalone → service medians on the candidate were 28.25 → 8.29 ms for checks and 45.99 → 28.43 ms for builds. The extra worker peaked at 40.35 MiB and resumed 15 of 16 requests.

## Compatibility qualification: 0.13.0-privfloe.1 candidate

Linux x64, Bun 1.4.5, installed 0.12 versus the stripped archive from `e613c6ab`. Two of nine [stretch goals](README.md#performance-targets) passed: repeat 50-file build and warm edit p95. The biggest improvement was in a separate workload with parent-relative imports.

| Median workload | Fresh 0.12 | Candidate | Target |
|---|---:|---:|---:|
| First 50-file build | 49.17 ms | 52.16 ms | ≤ 45 ms |
| Repeat 50-file build | 8.92 ms | 9.98 ms | ≤ 10 ms |
| First 1,000-file build | 407.30 ms | 406.24 ms | ≤ 350 ms |
| Repeat 1,000-file build | 53.21 ms | 53.96 ms | ≤ 45 ms |
| Warm 50-file check | 6.85 ms | 8.34 ms | ≤ 8 ms |
| Concurrent editor update | 0.82 ms | 0.95 ms | ≤ 0.75 ms |
| Editor burst peak RSS | 60.54 MiB | 64.16 MiB | ≤ 55 MiB |
| Default 50-file tests | 57.69 ms | 60.23 ms | ≤ 50 ms |

Five-round local and scale measurements include process startup. A 1,000-file check rose from 16.55 to 18.12 ms. Shared-body watch updates took 138.89 versus 139.21 ms. Twelve paired editor bursts ranged from 44.82–71.76 versus 44.63–86.33 MiB. The median slowest publication fell from 35.79 to 30.05 ms. Retiring stale project roots did not reduce peak memory in this single-document workload.

The six-round release gate flagged TypeScript-backed edit medians (0.85 → 1.12 ms). All nine budgets passed with both binaries pinned to CPUs 3 and 4 and separately with 36 alternating rounds on the unrestricted host. The longer run retained the thresholds and showed a smaller slowdown (0.595 → 0.703 ms, p95 1.81 → 2.04 ms). Warm local edit p95 fell from 1.63 to 1.60 ms against a 1.75 ms target. Cold builds rose from 21.09 to 21.43 ms, 25-file checks from 23.60 to 23.91 ms and 50-suite runs from 61.42 to 62.39 ms.

In the seven-round nested compiler fixture, repeat builds fell from 20.86 to 9.62 ms and body edits from 43.72 to 36.17 ms. First builds rose from 45.05 to 52.44 ms, repeat checks from 6.51 to 8.31 ms and repeat service checks from 14.57 to 16.96 ms. On a separate one-module TypeScript import, standalone → service medians for the candidate were 9.94 → 8.43 ms for checks and 28.69 → 28.16 ms for builds. The worker resumed 15 of 16 requests and peaked at 27.51 MiB.

## Language stabilization: 0.12.0-privfloe.1 candidate

Linux x64, Bun 1.4.5, installed 0.11 versus the optimized `8c6a6d55` build on the same host. All nine paired budgets passed. None of the eight [stretch targets](README.md#performance-targets) were reached. The clearest gain was faster editor feedback, not faster large builds.

| Median workload | Fresh 0.11 | Candidate | Target |
|---|---:|---:|---:|
| First 50-file build | 53.65 ms | 52.23 ms | ≤ 40 ms |
| Repeat 50-file build | 11.45 ms | 11.85 ms | ≤ 10 ms |
| First 1,000-file build | 397.06 ms | 404.58 ms | ≤ 300 ms |
| Repeat 1,000-file build | 54.90 ms | 55.12 ms | ≤ 50 ms |
| Warm 50-file check | 10.05 ms | 10.20 ms | ≤ 8 ms |
| Concurrent editor update | 1.99 ms | 1.04 ms | ≤ 0.50 ms |
| Editor burst peak RSS | 68.40 MiB | 68.68 MiB | ≤ 45 MiB |
| Default 50-file tests | 59.51 ms | 57.93 ms | ≤ 45 ms |

Five-round local and scale samples include process startup. A 1,000-file check improved from 21.40 to 20.16 ms, while watch updates to the shared body rose from 149.11 to 152.72 ms. One-file tests rose from 10.42 to 11.60 ms. Vite HMR fell from 3.07 to 2.91 ms. Concurrent diagnostics p95 fell from 2.57 to 2.03 ms over 20 observations per binary.

In the separate six-pair gate, cold build medians fell from 22.02 to 21.47 ms and 25-file checks from 24.66 to 23.87 ms. The 50-suite medians were essentially flat (63.76 → 63.88 ms, 29,932 → 29,880 KiB). TypeScript-backed edit medians fell from 1.14 to 0.61 ms and p95 from 2.33 to 1.75 ms. Warm local edit p95 rose from 1.70 to 2.08 ms. Server peak RSS rose from 48,412 to 49,142 KiB.

Twelve pairs of `bun tests/lsp/bench_edits.ts /path/to/floe` produced wide peak RSS ranges (44.57–80.29 versus 45.14–100.11 MiB). The median slowest publication rose from 32.03 to 33.38 ms. This single-document burst does not demonstrate a memory reduction.

For a module calling a local TypeScript function with explicit ES2022 libraries, the candidate service resumed 15 of 16 requests. Seven alternating pairs after warmup measured standalone → service medians of 9.95 → 10.18 ms for check and 27.27 → 30.30 ms for build. The separate worker peaked at 27.80 MiB.

## Compiler hardening: 0.11.0-privfloe.1 candidate

Linux x64, Bun 1.4.5, installed 0.10 versus the optimized candidate built from `cd9a2fb0`. All nine paired release budgets passed. Repeat builds at 1,000 files and warm edit p95 met their [stretch targets](https://github.com/cowgoesmeow/privfloe/blob/v0.11.0-privfloe.1/floe-roadmap/README.md#performance-targets).

| Workload | Fresh 0.10 | Candidate | Target |
|---|---:|---:|---:|
| First 50-file build | 50.27 ms | 52.36 ms | ≤ 40 ms |
| Repeat 50-file build | 22.48 ms | 12.39 ms | ≤ 12 ms |
| Repeat 1,000-file build | 243.44 ms | 55.73 ms | ≤ 150 ms |
| Watch shared body, 1,000 files | 146.31 ms | 136.29 ms | ≤ 100 ms |
| Default 50-file tests | 59.71 ms | 58.05 ms | ≤ 50 ms |
| Default 50-file tests, peak RSS | 29.21 MiB | 29.25 MiB | ≤ 25 MiB |
| Warm edit p95 | 2.06 ms | 0.83 ms | ≤ 1 ms |
| Editor burst, peak RSS | 60.06 MiB | 67.04 MiB | ≤ 50 MiB |

Builds and tests use five `bench:local` rounds and report medians. On the shared-dependency `--scale` fixture, repeat builds were 72% faster at 500 files (138.50 → 38.75 ms) and 77% faster at 1,000. First builds took longer: 205.82 → 218.33 ms and 360.98 → 395.11 ms respectively. The 1,000-file check rose from 20.62 to 22.90 ms. Watch includes debounce.

The six-pair gate measured 50-suite tests at 63.43 → 64.19 ms and peak RSS at 29,922 → 29,924 KiB. Warm edits use 180 observations per binary. TypeScript-backed edit p95 fell from 2.50 to 2.11 ms, hover p95 from 1.67 to 0.69 ms. Paired server peak RSS was nearly flat (48,798 → 48,842 KiB).

Outside those budgets, `bench:local` recorded slower foreground diagnostics while a second, larger project was active. Across 20 observations per binary, the median rose from 0.33 to 1.38 ms and p95 from 1.16 to 2.43 ms. Warm standalone checks also took about 24% longer at 10 files (8.54 → 10.60 ms) and 50 files (8.82 → 10.96 ms). The one-file repeat build rose from 9.96 to 10.49 ms; Vite HMR rose from 3.10 to 3.42 ms.

The larger `tests/lsp/bench_edits.ts` workload varied enough to extend the original three pairs to twelve, alternating order for the additional runs. Peak RSS ranged from 44.67–81.19 MiB on 0.10 and 44.90–103.73 MiB on the candidate. Median peak increased 12%, and the median slowest publication per run rose from 30.74 to 37.55 ms. Releasing unused dependency trees helps when imports change; the burst fixture edits one 1,800-function document without imports.

For a single module calling a local TypeScript function with explicit ES2022 libraries, the candidate’s warm service resumed 15 of 16 requests. After one warmup pair per command, seven alternating pairs measured median standalone → service times of 9.61 → 11.54 ms for check and 36.54 → 31.89 ms for build. The separate worker peaked at 28.05 MiB.

## Production adoption: 0.10.0-privfloe.1 candidate

Linux x64, Bun 1.4.5, installed 0.9.0-privfloe.1 versus the optimized Linux x64 archive from `405d09dc`. All nine paired budgets passed. Only warm edit p95 met its [stretch target](README.md#performance-targets).

| Workload | Fresh 0.9 | Candidate | Target |
|---|---:|---:|---:|
| First 50-file build, median | 44.07 ms | 47.02 ms | ≤ 40 ms |
| Repeat 50-file build, median | 19.82 ms | 21.79 ms | ≤ 15 ms |
| Default 50-file tests, median | 66.49 ms | 58.87 ms | ≤ 55 ms |
| Default 50-file tests, median peak RSS | 32.11 MiB | 29.46 MiB | ≤ 25 MiB |
| Warm edit p95 | 1.64 ms | 0.90 ms | ≤ 2 ms |
| Editor burst, median peak RSS | 73.98 MiB | 80.54 MiB | ≤ 50 MiB |

Builds and tests use five `bench:local` rounds. The separate six-pair test budget measured 67.98 → 61.46 ms and 32,876 → 30,160 KiB. One shared test took 80 ms on Bun, 140 ms on Node, 360 ms in Chromium, 350 ms in a worker and 600 ms across all four (median of three processes, including startup).

Warm edit p95 uses 180 observations per binary. TypeScript-backed edit p95 rose from 2.19 to 2.57 ms. Paired server peak RSS fell from 49,274 to 48,488 KiB. The larger burst above uses three alternating runs per binary of `bun tests/lsp/bench_edits.ts /path/to/floe` with 80 edits each. Its memory cost rose 9%.

### Shared dependency scaling

Run `FLOE=/absolute/path/to/floe bun run bench:local --scale` for each release. Each fixture has one shared function imported by every other file. These are five-round medians in milliseconds, without the service. Watch measures a body-only change through publication, including debounce, not a signature change.

| Workload | 500 files, 0.9 | 500 files, 0.10 | 1,000 files, 0.9 | 1,000 files, 0.10 |
|---|---:|---:|---:|---:|
| Check | 17.65 | 13.75 | 17.33 | 19.44 |
| First build | 184.49 | 185.60 | 320.31 | 321.26 |
| Repeat build | 134.21 | 139.94 | 246.35 | 246.21 |
| Watch shared body | 197.54 | 90.30 | 362.72 | 132.28 |

The watch improvement did not extend to an isolated one-file edit (45.10 → 46.67 ms). The 1,000-file check was 12% slower.

### Service and migration

For one Floe module calling a local TypeScript function, alternate fresh CLI processes with and without `FLOE_SERVICE` against the same candidate. After one warmup pair per command, seven pairs measured median check time of 24.47 → 9.77 ms and build time of 44.12 → 29.92 ms. The worker resumed 15 of 16 requests and peaked at 40.82 MiB RSS, separate from the CLI. This measures a warm package, not startup.

`FLOE=/absolute/path/to/floe bun run bench:migration` passed strict consumer, declaration compatibility, runtime result, rejection and async ordering checks. One run took 7.01 s for the TypeScript baseline, 9.77 s and 9.92 s for the two mixed stages and 10.01 s for three converted modules with a TypeScript consumer. These totals include validation, not just compilation. Original implementations were outside the active build tree after conversion.

## Performance and everyday tooling: 0.9.0-privfloe.1 candidate

Linux x64, Bun 1.4.5. Installed 0.8.0-privfloe.1 versus the optimized Linux x64 archive from `7dd32176`. All nine paired release budgets passed. Only warm edit p95 met its [stretch target](README.md#performance-targets).

| Workload | Fresh 0.8 | Candidate | Target |
|---|---:|---:|---:|
| First 50-file build, median | 44.08 ms | 47.61 ms | ≤ 40 ms |
| Repeat 50-file build, median | 20.35 ms | 21.84 ms | ≤ 15 ms |
| Default 50-file tests, median | 92.22 ms | 67.47 ms | ≤ 55 ms |
| Default 50-file tests, median peak RSS | 31.96 MiB | 32.11 MiB | ≤ 25 MiB |
| Warm edit p95 | 20.72 ms | 1.43 ms | ≤ 20 ms |
| Editor burst, median peak RSS | 75.27 MiB | 68.47 MiB | ≤ 50 MiB |

Builds and tests use five `bench:local` rounds. The pure Floe build medians rose 8% and 7%. A separate mixed JavaScript build improved from 210.71 to 186.68 ms: ten Floe modules, each importing a separate local TypeScript function, seven alternating repeats after initial publication, no tsconfig or installed packages. The two output trees were byte-identical.

The new six-round test budgets independently measured 91.55 → 67.50 ms and 32,582 → 32,800 KiB. Tests got faster but did not reduce peak memory. A single shared case took 80 ms on Bun, 140 ms on Node, 360 ms in Chromium, 350 ms in a dedicated worker and 620 ms across all four (median of three processes each, including startup).

Warm edit p95 uses 180 paired observations per binary. TypeScript-backed edit p95 fell from 23.36 to 2.52 ms. Hover p95 rose from 0.63 to 1.09 ms, below the absolute regression threshold. Paired server peak RSS fell from 92,890 to 48,044 KiB. The larger burst above uses three alternating runs per binary of `bun tests/lsp/bench_edits.ts /path/to/floe` with 80 edits each; its memory target is separate.

## Incremental adoption: 0.8.0-privfloe.1 candidate

Linux x64, Bun 1.4.5. Installed 0.7.0-privfloe.1 versus the optimized Linux x64 archive from `f622b030`. All seven paired release budgets passed. None of the four more ambitious [roadmap targets](README.md#performance-targets) were met. The fresh baseline differs from the planning run.

| Workload | 0.7.0 | Candidate | Target |
|---|---:|---:|---:|
| First 50-file build, median | 48.65 ms | 49.26 ms | ≤ 40 ms |
| Repeat 50-file build, median | 21.97 ms | 21.82 ms | ≤ 19 ms |
| Warm edit p95, 180 observations each | 21.36 ms | 30.23 ms | ≤ 21 ms |
| Editor burst, median peak RSS | 70.4 MiB | 59.3 MiB | ≤ 58 MiB |

Builds and tests use five rounds. Burst RSS uses three alternating runs per binary of `bun tests/lsp/bench_edits.ts /path/to/floe`. Warm edit median fell from 18.19 to 17.91 ms, but p95 rose 42%, below the 50% regression threshold. TypeScript-backed edit p95 fell from 31.16 to 23.82 ms. The burst fixture is distinct from the paired server memory budget (median 94,054 → 95,604 KiB).

The 50-file test run on the default host took **57.59 → 88.81 ms** (+54%) and median peak RSS increased from **24,120 → 32,704 KiB** (+36%). This cost is visible without enabling additional environments. Test throughput is not one of the seven release budgets.

For one shared `test "shared" { assert 1 + 1 == 2 }` in `shared.test.fl`, configure one environment per runtime and run `floe test --environment <name>` or omit the flag for all four. Median wall times across three fresh processes, including host startup: Bun 90 ms, Node 140 ms, Chromium page 360 ms, dedicated worker 360 ms, all four 600 ms. Browser dependencies were already installed. These are startup measurements, not per-test costs.

## Scalability: 0.7.0-privfloe.1 candidate

Linux x64, Bun 1.4.5, installed 0.6.0-privfloe.1 versus the optimized Linux x64 archive from `69b443f8`. Times in milliseconds, memory in KiB. All seven paired release budgets passed. These comparisons use a fresh same-host baseline, not the planning run.

| Workload | 0.6.0 | Candidate |
|---|---:|---:|
| Compile 150 declarations | 3.82 | 2.74 |
| Compile 600 declarations | 25.12 | 5.74 |
| Compile 1,200 declarations | 73.09 | 10.24 |
| First build of 50 files (one observation) | 40.02 | 44.84 |
| Repeat build of 50 files | 38.24 | 21.46 |
| Repeat build peak RSS | 42,148 | 12,404 |
| Test 50 files | 162.95 | 52.97 |
| Watch one edit | 43.84 | 44.70 |
| Editor burst: median of maximum diagnostic delays | 1,049.93 | 24.69 |
| Editor burst: median peak RSS | 72,128 | 62,244 |

Compile medians use six alternating pairs of `build --module-json` runs per size, checking the last export in the [source position fixture](#source-position-scaling). The large case took 86% less time. `bench:local` supplied the file workloads: five samples for test and watch, and four repeat builds after the first. The repeat build saved 44%, short of the 50% target; it still checks sources. The first build was slower. Running test files concurrently saved 67%.

For the burst, run `bun tests/lsp/bench_edits.ts /absolute/path/to/floe` three times per binary, alternating order. Each process receives five bursts of 16 edits to a file containing 1,800 functions. Measure from the final change to diagnostics for that version. The integrated result includes faster lexing, not just cancellation. Peak RSS fell 13.7%, short of 15%, with overlapping ranges (59,900–76,800 versus 60,128–68,880 KiB).

Small edits did not uniformly improve. In the paired release gate, warm edit median was 17.44 → 17.32 ms but p95 rose from 20.68 to 30.44 ms. Peak RSS there was 91,872 → 92,472 KiB. In `bench:local`, isolated error publication rose from 0.30 to 1.23 ms and Vite HMR from 1.94 to 3.13 ms. A separate single-function probe (`FLOE_LSP_FUNCTIONS=1 FLOE_LSP_BURST=1 taskset -c 0-5 bun tests/lsp/bench_edits.ts /absolute/path/to/floe`, ten alternating pairs, 50 edits per binary) measured 0.56 → 0.36 ms median and 1.02 → 0.79 ms p95. This probe changes a valid binding; it does not measure error publication.

## Compiler correctness: 0.6.0-privfloe.1

Linux x64, Bun 1.4.5, optimized release binaries on the same host. All seven release budgets passed. Times in milliseconds; memory in KiB.

| Workload | 0.5.0-privfloe.1 median | Candidate median | Previous p95 | Candidate p95 |
| --- | ---: | ---: | ---: | ---: |
| Cold build | 21.31 | 21.14 | 22.74 | 23.60 |
| Check 25 files | 23.48 | 24.19 | 26.15 | 26.77 |
| 250k emitted calls | 0.84 | 0.63 | 1.22 | 1.16 |
| Warm edit | 17.96 | 17.63 | 20.95 | 20.74 |
| Edit with TypeScript import | 18.83 | 18.52 | 20.14 | 22.38 |
| Hover | 0.176 | 0.160 | 0.732 | 0.648 |
| Language server peak RSS | 88,828 | 91,222 | — | — |

The small isolated editor fixture was sensitive to scheduling. The default five-round `bench:local` run showed slower error publication (0.32 → 0.68 ms) and clearing (0.34 → 0.62 ms). To separate that result from core selection, the LSP portion ran four times per binary, alternating pair order, with `taskset -c 0-5` and 20 rounds per run. Across 160 observations of each kind, median error publication went from 0.267 to 0.224 ms and clearing from 0.315 to 0.229 ms. Error publication p95 rose from 1.10 to 1.46 ms. Peak RSS on this smaller fixture fell from 18,194 to 17,778 KiB (median of four processes). These results do not establish a uniform latency or memory improvement.

Editing one of 16 independent modules left untouched output timestamps unchanged. Five edits after warmup measured 46.09 → 46.16 ms for TypeScript and 49.68 → 49.79 ms for JavaScript, including file notification and debounce. The watch benefit here is avoiding unnecessary emission, not a measurable wall-clock speedup.

## Developer feedback: 0.5.0-privfloe.1

Linux x64, Bun 1.4.5, five rounds per optimized binary on the same host. Times in milliseconds. Each concurrent pair submits a 300-declaration document in a separate project first, then times the small foreground document until matching versioned diagnostics arrive. Both publications must complete before the next pair.

| Measurement | 0.4.0-privfloe.3 | 0.5.0-privfloe.1 |
|---|---:|---:|
| Concurrent foreground edit p95 (20 samples) | 5.94 | 1.98 |
| Isolated error diagnostics median (10 samples) | 0.26 | 0.94 |
| Isolated clear diagnostics median (10 samples) | 0.29 | 0.93 |
| LSP peak RSS (KiB, one process) | 15,284 | 17,168 |
| Vite startup median | 27.86 | 28.14 |
| Vite HMR median | 4.23 | 3.04 |
| Watch edit median | 45.90 | 45.02 |

Foreground diagnostics under contention and warm Vite updates improved in this run. Isolated edits were slower and the server used more memory. The single-file watch case does not measure reuse across modules; watch still emits the full graph. Treat small differences as noise, not release thresholds.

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

## 0.37 control and library experiment

Linux x64, Core Ultra 9 285H, affinity 0–15, Rust 1.100.1, Bun 1.4.5, Node 26.15.1, mise 2026.12.20. The published 0.36.0-privfloe.2 x64 archive matched its checksum and the extracted executable matched the installed binary byte for byte.

Run `node scripts/option-values.mjs /path/to/floe`. The generic `Array<Option<T>>` wrapper is rejected: unconstrained T can itself encode absence. For a fair runtime comparison both Floe versions specialize to nullable numbers. Strict consumers accept null and reject assigning numeric results to strings. These are exploratory medians over eight 1,048,576-element batches, not thresholds.

| 0.36 implementation | Unused / one / eight exports, minified bytes | Median ms |
|---|---:|---:|
| Option.values template | 0 / 109 / 809 | 1.87 |
| Floe Array.filterMap composition | 0 / 102 / 753 | 1.86 |
| Shared generic TS helper | 0 / 115 / 374 | 1.98 |

All three read an indexed getter once and respect a custom iterator. The composition still bootstraps through a compiler primitive and cannot express the general public signature. Sharing pays for repeated sites, but adds bytes for one. Keep the intrinsic unless actual use justifies sharing; the timing differences alone are inconclusive.
