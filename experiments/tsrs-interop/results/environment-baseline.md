# Task 54 — TSRS project isolation

Use one lazy session per package revision with a configured project per applicable environment when the overlay is identical. Keep handles and projected types inside their owning snapshot and project. A different virtual source at the same path requires a different overlay, not a second project pretending to have independent file contents. Never query an unrelated checker for a single-target edit.

## Evidence

Three paired runs, each in a fresh Linux process, TSRS 7.1.0-rc.1, Cargo `ci` profile. Median cold time, median of ten-edit run medians and median process high-water mark. Timings cover all three environments together, not a single-file latency promise.

| Layout | Cold ms | Warm ms | Peak KiB | Cold / warm requests | Warm diagnostic queries |
|---|---:|---:|---:|---:|---:|
| Three projects in one session | 332.770 | 92.619 | 95,740 | 1 / 20 | 30 |
| Three independent sessions | 436.665 | 133.363 | 136,444 | 3 / 60 | 30 |

Both layouts gave the expected diagnostic spans across 11 revisions per run. Each used the same unsaved `query.ts`, inherited project settings, a source-first peer mapping, and three conflicting `bridge` export conditions. Bun accepted `Bun.serve`; Node rejected `Bun`; the browser accepted `document` and rejected `Bun`. Every odd edit introduced an imported global declaration and a Node type reference; removing it removed both augmentations.

**A browser project with `types: []` still accepts `process.pid` when an imported declaration references Node types.** Separate sessions do not prevent this. Check runtime capabilities against the profile's allowed declaration sources, not merely symbol visibility in the import program. Do not reject an entire package just because its declarations mention Node.

The probe enters TSRS directly. It records zero Floe source-graph reads, not zero filesystem operations. Single-run [Phase 10 controls](semantic-baseline.md) on this revision recorded one cold and ten warm graph reads each, no declaration emits, 201.628 / 6.115 ms cold / warm for direct calls and 159.115 / 0.908 ms for imported values. The control fixtures do not toggle imports; compare them only to the same workload.

## Reproduction

```sh
(cd experiments/tsrs-interop && bun install --frozen-lockfile)
for run in 1 2 3; do
  for mode in shared_session isolated_sessions; do
    cargo test --locked --profile ci -p floe-core --lib "profile::environments::$mode" -- --ignored --nocapture
  done
done
for mode in direct value; do
  cargo test --locked --profile ci -p floe-core --lib "profile::profile_$mode" -- --ignored --nocapture
done
```
