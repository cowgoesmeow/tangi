# Release tasks

[Roadmap](README.md) · [Previous tasks](https://github.com/cowgoesmeow/privfloe/blob/v0.9.0-privfloe.1/floe-roadmap/TASKS.md)

## 0.10.0-privfloe.1 — production adoption

- [ ] 40. Persistent compiler service. Reuse state across CLI invocations, invalidate stale inputs automatically and keep standalone compilation available.
- [ ] 41. Incremental compilation. Limit dependent rechecks to public signature changes and compare diagnostics and output with clean builds.
- [ ] 42. Native test performance. Reduce startup and memory costs without sharing suite state or caching results.
- [ ] 43. TypeScript migration. Convert imports, async functions, generics and discriminated unions with compatibility checks.
- [ ] 44. Safe refactoring. Rename across files, organize imports and update import paths on file moves.
- [ ] 45. Runtime source maps. Trace runtime failures back to Floe across supported hosts.
- [ ] 46. Migration benchmark. Verify API compatibility and runtime parity at successive stages of a mixed application migration. Measure 500- and 1,000-file projects.
