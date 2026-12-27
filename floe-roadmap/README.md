# Floe roadmap

[Current tasks](TASKS.md) · [Measurements](BASELINE.md) · [Compatibility](COMPATIBILITY.md) · [Previous roadmap](https://github.com/cowgoesmeow/privfloe/tree/v0.26.0-privfloe.1/floe-roadmap)

Prioritize readable application code, predictable inference, TypeScript adoption and fast feedback. There is no 1.0 deadline. Keep framework work with the framework and native packaging with napi-rs. Use problems found in real projects to choose changes.

## 0.27 — TypeScript boundaries and generated code

The native add-on experiment exposed a difference between installed modules and relative CommonJS loaders. The Wavelength state lookup exposed a map conversion, extra generated expressions and a strict null-only contract. Remove that friction without changing existing optional values or adding a native backend.

### Release decision

- Exercise relative and installed dependencies, declaration checks, generated JavaScript and strict TypeScript callers. Verify actual values, failures and evaluation order on Node and Bun.
- Qualify editor feedback and test both accepted and rejected source. Compare against 0.26 on the same host; report regressions even when all nine budgets pass.
- Run a real application and add-on rehearsal. Check the site, examples, VSIX, checksummed Linux x64 and ARM64 and Windows x64 downloads, and offline 0.26 → 0.27 → 0.26 rollback. Separate native evidence from QEMU and Wine.
- Require independent review of each task and the combined tree. Report remaining risks and wait for owner approval before publication. Verify fresh downloads, mise, the editor and website after publication.

## Performance targets

| Median workload | Stretch target |
|---|---:|
| First 1,000-file build | < 250 ms |
| Repeat 1,000-file build | < 30 ms |
| Warm 50-file check | < 4 ms |
| Editor burst peak RSS | < 50 MiB |
| Dependency churn peak RSS | < 90 MiB |

A missed stretch target guides the next round; it does not justify weakening compatibility or performance gates. Record ranges and failed attempts alongside gains in [measurements](BASELINE.md).

## Upgrade and rollback

Keep the previous pin, lockfile, API snapshot and deployable output together. Install the published version with `mise install github:cowgoesmeow/floe-releases@VERSION`, verify the active `floe --version`, restart the language server and rebuild. Compare public APIs and run callers before switching. Restore application and compiler together if a check fails.
