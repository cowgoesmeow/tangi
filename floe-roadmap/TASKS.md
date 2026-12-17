# Release tasks

[Roadmap and merge policy](README.md) · [Previous release](https://github.com/cowgoesmeow/privfloe/tree/v0.6.0-privfloe.1/floe-roadmap/TASKS.md)

## 0.7.0-privfloe.1 — scalability and developer experience

- [ ] 20. **Compiler scaling.** Profile large modules and remove repeated work. Target 30% lower compile time.
- [ ] 21. **Persistent build cache.** Reuse artifacts across invocations, invalidating changed dependencies, settings and compiler versions. Target 50% faster unchanged builds.
- [ ] 22. **Mixed-language invalidation.** Trace TypeScript and Floe dependencies precisely, checking changed output against clean builds.
- [ ] 23. **Language server.** Reduce peak memory by 15% and improve diagnostic tails without losing edits or publishing stale answers.
- [ ] 24. **Editor actions.** Offer missing imports, unused import removal, type corrections and missing match branches; improve rename safety.
- [ ] 25. **Test runner.** Support focused execution and dependency-aware watch reruns. Target 40% faster multi-file tests.

Targets are goals, not measurements. Fresh 0.6.0 Linux x64 baseline (`bun run bench:local`, five rounds): 50-file build 40.21 ms, 50-file test 193.92 ms, watch 43.74 ms, editor peak RSS 17,752 KiB. Compare optimized binaries on the same host before promotion.
