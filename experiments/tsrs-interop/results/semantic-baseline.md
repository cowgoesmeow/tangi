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
