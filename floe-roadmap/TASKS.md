# Release tasks

[Roadmap and merge policy](README.md) · [Previous release](https://github.com/cowgoesmeow/privfloe/tree/v0.5.0-privfloe.1/floe-roadmap/TASKS.md)

## 0.6.0-privfloe.1 — compiler correctness and production readiness

- [ ] 14. **Strict generated TypeScript.** Require fresh, unsuppressed bodies to pass strict TypeScript even under permissive project settings. Exercise the failure paths.
- [ ] 15. **Incremental watch emission.** Reuse unaffected output files. Verify clean-build parity, deletion, recovery and no unnecessary writes for TS and JS.
- [ ] 16. **Diagnostic UX.** Show precise locations, expected and actual types, and contextual suggestions. Verify CLI and editor results.
- [ ] 17. **Editor overhead.** Reduce isolated edit latency and memory use while preserving project concurrency and freshness. Compare against 0.5.0.
- [ ] 18. **npm compatibility.** Exercise real package types with positive and negative checks, strict generated code and runtime consumers.
- [ ] 19. **Regression budgets.** Enforce repeatable compiler and editor performance comparisons with tested failure thresholds.
