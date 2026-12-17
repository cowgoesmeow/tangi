# Task 42 — Semantic baseline

Linux x86-64, Intel Core Ultra 9 285H, Rust 1.100.1, unoptimized `ci` profile, TSRS 7.1.0-rc.1. Baseline `e3c0a5c1`. Run from the repository root:

```sh
bun install --frozen-lockfile
(cd experiments/tsrs-interop && bun install --frozen-lockfile)
cargo build --locked --profile ci -p floe
FLOE="${CARGO_TARGET_DIR:-target}/ci/floe" bun run verify:packages
for case in direct value; do
  cargo test --locked --profile ci -p floe-core --lib "interop::native::profile::profile_$case" -- --ignored --nocapture
done
```

Each process checks one file against the same small local SDK. Cold includes `PackageCompiler` construction, parsing and analysis, not CLI startup or a cold OS cache. Ten edits change a literal on the same compiler with no persistent cache. Peak RSS is Linux `VmHWM` after all edits. Timing is descriptive, not a threshold. Compare the same fixture before and after a change, not the two different programs as if they were equivalent.

| Fixture | Cold ms | Warm median ms | Warm range ms | Peak KiB | Graph reads | Requests | Probe emits |
|---|---:|---:|---:|---:|---:|---:|---:|
| `twice(n)` | 164.415 | 6.883 | 6.732–7.260 | 65,328 | 2 / 2 | 7 / 8 | 0 / 0 |
| `base + n` | 173.459 | 162.448 | 153.378–191.767 | 92,524 | 1 / 1 | 2 / 2 | 1 / 1 |

Counts are cold / mean per edit. Graph reads count source loads and fingerprint reads in `SourceGraph`, not TSRS VFS, manifest discovery or all syscalls. Requests count in-process `Session` calls including lifecycle operations; emit is the `emitToString` subset during check, not consumer publishing. Test-only counters run on the calling thread. The value import takes the declaration path on every edit despite fewer requests. Count round trips separately from request volume.

## Compatibility controls

`fixtures/verify.ts` runs five suites. Consumers select `.d.fl.ts` explicitly, separate from runtime imports of generated implementations. Check invalid arguments and spans as well as successful output. Keep the handwritten foreign and Oxc controls in [the audit](semantic-audit.md) for recursive receivers, caught calls and strict runtime parity.

- `language`: linked Bun package, constraints, overloads, contextual callbacks, conditional types, nullability and unknown results.
- `consumers`: Drizzle, Effect, Kysely, AI SDK and Zustand via typed projections.
- `frameworks`: direct Zod and Bun calls plus typed adapters including TanStack Query/Router and Hono.
- `react19`: refs, children, props, events and SSR.
- `schemas`: direct aliased ArkType schema and field selection, typed tRPC caller, runtime validation and error codes. This does not claim direct inference of tRPC router builders.

## Task 52 — Release comparison

Repeated the profiles above in three alternating baseline (`0b13f0a0`) and
`0.3.0-privfloe.4` runs with separate Cargo targets on the same machine.
Each row reports the median cold time, median of the three ten-edit medians,
and median process high-water mark. Counts are per warm edit. Requests count
TSRS API messages, not native checker operations.

| Expression | Build | Cold ms | Warm ms | Peak KiB | Graph reads | Requests | Declaration emits |
|---|---|---:|---:|---:|---:|---:|---:|
| `twice(n)` | 42 | 178.996 | 8.024 | 65,392 | 2 | 8 | 0 |
| `twice(n)` | 52 | 171.841 | 6.081 | 66,004 | 1 | 6 | 0 |
| `base + n` | 42 | 180.547 | 179.224 | 94,024 | 1 | 2 | 1 |
| `base + n` | 52 | 169.267 | 0.949 | 63,796 | 1 | 2 | 0 |

Warm medians by run (ms): direct 6.830, 8.067, 8.024 → 6.098, 6.081,
5.998; imported value 179.224, 173.872, 180.587 → 0.949, 0.827, 0.950.
Cold startup still dominates a one-shot check. Direct-call peak memory rose
by 612 KiB. These timings describe small fixtures, not a latency guarantee.

TSRS resolves packages, checks calls, supplies editor symbols and emits public
declarations. Native diagnostics use the virtual file's UTF-8 byte ranges
directly. Oxc handles syntax and the preview backend. Floe maps spans, limits
foreign type expansion and checks its own language rules. The old declaration
reader runs only in tests. Reusing the live project avoids emitting declarations
on each edit without maintaining a second on-disk package cache.

Use explicit file exports, not directory targets. Unsupported method checks
now fail rather than accepting arbitrary arguments. The adapter cases above
still need typed boundaries; they are not tests of unrestricted builder inference.
The Linux x64 CLI and five integration archives reproduced byte-for-byte.
Isolated installs, strict consumers, watches, Node/Bun deployment, upgrade
and rollback passed locally.
