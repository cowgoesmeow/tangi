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

The probe enters TSRS directly. It records zero Tangi source-graph reads, not zero filesystem operations. Single-run [Phase 10 controls](semantic-baseline.md) on this revision recorded one cold and ten warm graph reads each, no declaration emits, 201.628 / 6.115 ms cold / warm for direct calls and 159.115 / 0.908 ms for imported values. The control fixtures do not toggle imports; compare them only to the same workload.

## Reproduction

```sh
(cd experiments/tsrs-interop && bun install --frozen-lockfile)
for run in 1 2 3; do
  for mode in shared_session isolated_sessions; do
    cargo test --locked --profile ci -p tangi-core --lib "profile::environments::$mode" -- --ignored --nocapture
  done
done
for mode in direct value; do
  cargo test --locked --profile ci -p tangi-core --lib "profile::profile_$mode" -- --ignored --nocapture
done
```

## Task 63 — release comparison

Seven runs per case on Linux x64, pinned to CPU 3, with separate CI-profile
builds at task 54 (`017ee565`) and the `.5` candidate. Alternate the order of
the control, unconfigured and single-ES runs. Each process checks a fresh
project once and then edits the same Tangi caller ten times. Values are medians
across processes; each warm sample is the median of those ten edits.

| Caller and profile | Cold ms | Warm ms | Peak KiB |
|---|---:|---:|---:|
| Direct call, task 54 | 155.442 | 4.6430 | 64,968 |
| Direct call, unconfigured | 155.461 | 4.7255 | 65,772 |
| Direct call, ES | 45.971 | 3.9565 | 53,788 |
| Direct call, shared ES/browser/worker | 254.475 | 12.4845 | 78,812 |
| Imported value, task 54 | 153.937 | 0.834 | 62,972 |
| Imported value, unconfigured | 153.755 | 0.854 | 64,112 |
| Imported value, ES | 44.646 | 0.914 | 52,480 |

Unconfigured edits cost 1.8% and 2.4% more. Single ES cuts warm direct-call
time by 14.8%, but the value-only edit costs 80 µs more (+9.6%). The extra
work is on the configured path: it checks runtime reachability even for a
value import. We removed repeat root config discovery and skipped alias
loading on foreign leaves. The remaining difference does not involve extra
TSRS requests: both value cases recorded 10 graph reads and 20 requests for
ten edits, with no declaration emits. Shared direct calls recorded 30 reads
and 180 requests versus 10 and 60 for one target. These are tiny local
fixtures, not whole-project throughput estimates.

To reproduce, build each checkout with `cargo test --locked --profile ci -p
tangi-core --lib --no-run` and use the printed executable as `$bin`. Run
`taskset -c 3 "$bin" "profile::profile_$mode" --ignored --nocapture` for
`direct` and `value` on both revisions, plus `single_direct`, `single_value`
and `shared_direct` on the candidate. Choose an available CPU on other hosts.
