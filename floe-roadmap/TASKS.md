# Release tasks

[Roadmap](README.md) · [Previous tasks](https://github.com/cowgoesmeow/privfloe/blob/v0.8.0-privfloe.1/floe-roadmap/TASKS.md)

## 0.9.0-privfloe.1 — performance and everyday tooling

- [ ] 39. Compiler profiling. Add human and machine-readable `--timings` for build, check and test. Measure parsing, checking, resolution, code generation, declaration emission and host work without contaminating normal stdout.
- [ ] 33. Native test performance. Share safe work across suites and environments, cache unchanged generated artifacts, preserve isolation and deterministic reporting. Gate 50-file test time and peak RSS.
- [ ] 34. Incremental builds. Persist dependency fingerprints, reuse unchanged declarations and maps, avoid unnecessary TypeScript project initialization and verify mixed-language invalidation against clean builds.
- [ ] 35. LSP responsiveness. Measure edit tails, cancel superseded work, reduce repeated analysis and bound long-running memory without stale diagnostics.
- [ ] 36. Test UX. Support `--list`, `--failed`, `--filter`, `--coverage` and `--reporter json`. Include assertion differences, source locations, per-environment times and unified failure summaries.
- [ ] 37. Project migration. Add directory `--analyze`, `--dry-run` and `--interactive` modes with readiness, dependencies, unsupported constructs and API checks. Never overwrite originals or existing siblings.
- [ ] 38. Diagnostics and fixes. Share safe, previewable `floe check --fix` edits with LSP actions. Cover imports, spelling, missing match branches, return types and Option/Result misuse; diagnose rather than guess intent.
