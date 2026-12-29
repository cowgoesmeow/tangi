# E1/E2: use native TSRS for the Task 03 comparison

Use `tsrs_api::Session` in the next experiment. Keep the persistent `tsrs --api --async` adapter as an explicit alternative for process isolation. Do not silently retry a failed query on another engine. Neither this result nor the timings decide who owns Tangi inference; that requires E3/E4. No production compiler dependency changed.

## Reproduce

From `experiments/tsrs-interop` on Linux x86-64 GNU:

```sh
bun install --frozen-lockfile
cargo build --release --locked
cargo fmt --check
cargo clippy --release --locked --no-deps -- -D warnings
timeout 20 target/release/tsrs-interop > /tmp/compatibility.json
diff -u results/compatibility.json /tmp/compatibility.json
bun bench.ts
```

Tangi base `030dae86` (Oxc 0.129.0 in the parent Cargo.lock, not used by the spike). Rust `1.100.1 (20ddd0171 2026-11-25)`, Bun 1.4.5. The isolated Cargo.lock pins all 31 TSRS crates to `7.1.0-rc.1` (MSRV 1.100, [source](https://github.com/oxc-project/tsrs/tree/44941eafaae0f862c47d99bc37908b2f20fdb53f/crates/tsrs_api)). The isolated bun.lock pairs that CLI with official TypeScript `7.1.1-rc`, matching [the upstream revision](https://github.com/microsoft/TypeScript/commit/75280642094620aaa7fa01077be1f456d0178655) in TSRS's `UPSTREAM.json`. Neither uses `--fast`. The repository's 6.0.3 baseline remains separate.

## Evidence

[Compatibility results](compatibility.json) compare structured responses on three paths. Run the binary with `native`, `process` or `reference` to isolate one. Native dispatch uses `Handler::handle_request` with JSON and the bundled standard library over the OS filesystem. It requires neither Node nor Go at runtime. The process adapters use one JSON-RPC server per fixture, not one process per request. No hover text is parsed.

- E1: the exported identity signature returns its own type parameter. The inferred record has `id: number` and `name: string`; the overloads return number and string respectively. A missing export returns null. A malformed position fails without poisoning the session. All three report only TS2769 on `true` at UTF-16 `[41,45)`. An updated file rejects the old symbol, while the retained snapshot still answers type queries. Releasing it rejects queries using its old handle. Scope handles to the session, snapshot and project; never cache a bare numeric ID across updates.
- E2: a virtual project extends a disk config and imports local, alias, npm and generated declarations. Each independent edit creates the expected TS2322 and correcting the virtual consumer clears it. The npm fixture changes both version and declaration entry point. The Unicode case maps UTF-16 `[363,375)` through generated UTF-8 `[366,378)` to Tangi bytes `[18,30)`. This is a single known source segment, not a general source map. Production program membership and in-memory emission exclude the virtual files. Only disposable real inputs are copied to disk.

## Measurements

[Raw summary and RSS samples](benchmarks.json), Intel Core Ultra 9 285H, Linux 7.0.0-44-generic. Five fresh processes per adapter, each with 30 warm updates alternating inferred number/string through an imported generic. Cold load includes session or server creation and the first snapshot, not Rust driver startup or a flushed OS cache. Warm totals time update plus checked type query, excluding release and RSS sampling. Percentiles use nearest rank. Native is a local release build; process is the published binary, so differences are not purely IPC cost.

| Latency (µs, p50 / p95) | Native | Persistent TSRS |
|---|---:|---:|
| Cold load | 17282 / 18647 | 18327 / 29758 |
| First query | 590 / 701 | 1065 / 1304 |
| Warm update | 93 / 114 | 135 / 179 |
| Warm query | 154 / 215 | 201 / 349 |
| Warm combined | 246 / 329 | 336 / 493 |

Linux `VmRSS` covers the native driver or the server alone, excluding the separate RPC client. From update 15 to 30, native grew by at most 116 KiB and process by at most 16 KiB. After the last release all five runs dropped below first-query RSS. This short run cannot establish long-session memory bounds. Existing Tangi interop uses disk probes, declaration parsing and cached hover strings, not equivalent virtual snapshot updates; these numbers do not estimate a Tangi speedup.

The published API marks some checker methods partial. Keep the pins, run the differential corpus before upgrading and test real package inference in E3. Prefer the process path if compiler isolation becomes necessary; it has the same answers here, at the cost of a separate binary and transport. To roll back, stop using the experiment; the current Tangi resolver is unchanged.
