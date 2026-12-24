# Floe roadmap

[Task list](TASKS.md) · [Measurements](BASELINE.md) · [Previous release](https://github.com/cowgoesmeow/privfloe/tree/v0.11.0-privfloe.1/floe-roadmap)

## 0.12.0-privfloe.1 — preparing the 1.0 contracts

Specify what Floe programs mean, reconcile the library and TypeScript boundaries with that contract, and exercise the result on a second real package. Document any necessary breaking changes here before an RC freezes features. RC qualification still requires compatibility testing, production validation and resolution of release blockers.

### Upgrading from 0.11

- **Breaking:** `Array.from` takes an array and passes each element and its index to the mapper. For strings, use `text |> String.toArray |> Array.from(mapper)` to preserve code points. Convert other iterables with a [typed adapter](../docs/site/src/content/docs/docs/reference/stdlib/array.md).
- `Array.zip` stops at the shorter input. `Array.chunk` returns `[]` for invalid sizes. Check code that depended on padding or fractional chunks.
- A required `Settable` field initialized with `Unchanged` now has an own key with value `undefined`. A defaulted field still permits omission. Check key enumeration and spread overrides, not just JSON output.

## Performance targets

| Workload | 0.11 planning baseline | 0.12 target |
|---|---:|---:|
| First 50-file build | 52.36 ms | ≤ 40 ms |
| Repeat 50-file build | 12.39 ms | ≤ 10 ms |
| First 1,000-file build | 395.11 ms | ≤ 300 ms |
| Repeat 1,000-file build | 55.73 ms | ≤ 50 ms |
| Warm 50-file check | 10.96 ms | ≤ 8 ms |
| Concurrent editor update | 1.38 ms | ≤ 0.50 ms |
| Editor burst peak RSS | 67.04 MiB | ≤ 45 MiB |
| Default 50-file tests | 58.05 ms | ≤ 45 ms |

These are median stretch goals. Compare optimized binaries on the same host for the [release budgets](BASELINE.md#release-budgets); report regressions separately.
