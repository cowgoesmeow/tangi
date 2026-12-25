# Floe roadmap

[Tasks](TASKS.md) · [Measurements](BASELINE.md) · [Previous release](https://github.com/cowgoesmeow/privfloe/tree/v0.16.0-privfloe.1/floe-roadmap)

## 0.17.0-privfloe.1 — performance and polish

Keep syntax stable. Focus on the cost of large builds and editor updates, diagnostic quality, real consumers and readable examples. Audit the [1.0 contracts](COMPATIBILITY.md) before proposing RC1. Native installs and production upgrade and rollback are separate from archive emulation and local consumer checks.

## Performance targets

| Median workload | Fresh 0.16 | 0.17 candidate | Target |
|---|---:|---:|---:|
| First 1,000-file build | 424.23 ms | 266.04 ms | < 350 ms |
| Repeat 1,000-file build | 53.05 ms | 46.49 ms | < 40 ms |
| Dependency churn peak RSS | 150.34 MiB | 104.06 MiB | < 130 MiB |

The repeat build missed its target. See [measurements](BASELINE.md) for ranges, small-project regressions and the cold-build p95 investigation.

## Upgrading from 0.16

No syntax or manifest migration is required. Keep the 0.16 pin, lockfile and previous application output together. Snapshot your package API before switching compilers. After publication, install `github:cowgoesmeow/floe-releases@0.17.0-privfloe.1` with mise, verify `floe --version` and restart the language server. Rebuild, compare the public API and test the actual callers. Restore the prior application and compiler together if a check fails.

Preview automatic corrections with `floe check src --fix --dry-run`. Only quoted boolean literals used directly as conditions qualify for the new edit. No string variable or numeric value is converted to a boolean.
