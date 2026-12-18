# Release tasks

[Roadmap](README.md) · [Previous tasks](https://github.com/cowgoesmeow/privfloe/blob/v0.8.0-privfloe.1/floe-roadmap/TASKS.md)

## 0.9.0-privfloe.1 — performance and everyday tooling

- [x] 39. Compiler profiling. Human and JSON phase timings for build, check and test on stderr. [#118](https://github.com/cowgoesmeow/privfloe/pull/118)
- [x] 33. Native tests. Overlap preparation with isolated hosts, reuse eligible Linux artifacts and gate time and peak RSS for 50 suites. [#119](https://github.com/cowgoesmeow/privfloe/pull/119), [#123](https://github.com/cowgoesmeow/privfloe/pull/123)
- [x] 34. Incremental builds. Reuse unchanged mixed-language outputs and invalidate them when dependencies change. [#120](https://github.com/cowgoesmeow/privfloe/pull/120)
- [x] 35. LSP responsiveness. Cancel superseded work, validate reused resolver sessions and limit retained state. [#121](https://github.com/cowgoesmeow/privfloe/pull/121)
- [x] 36. Test UX. List and filter cases, rerun failures, inspect assertion differences, collect function call counts and export JSON results. [#122](https://github.com/cowgoesmeow/privfloe/pull/122)
- [x] 37. Project migration. Analyze readiness, dependencies and cycles; preview or approve compatible conversions without replacing existing files. [#117](https://github.com/cowgoesmeow/privfloe/pull/117)
- [x] 38. Diagnostics and fixes. Share checked corrections between CLI and editor. Explain ambiguous fixes without guessing return types or match bodies. [#124](https://github.com/cowgoesmeow/privfloe/pull/124)

Integrated review: [#125](https://github.com/cowgoesmeow/privfloe/pull/125) excludes re-exports from test artifact reuse. [#126](https://github.com/cowgoesmeow/privfloe/pull/126) handles installed TypeScript libraries and static template imports.
[#127](https://github.com/cowgoesmeow/privfloe/pull/127) protects ambiguous references, rejects stale editor actions and recognizes environment-specific diagnostics.
