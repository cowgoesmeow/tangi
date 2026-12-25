# Release tasks

[Roadmap](README.md) · [Previous tasks](https://github.com/cowgoesmeow/privfloe/blob/v0.13.0-privfloe.1/floe-roadmap/TASKS.md)

## 0.14.0-privfloe.1 — qualify the 1.0 freeze

- [x] 68. [Consumer qualification](https://github.com/cowgoesmeow/privfloe/pull/202). Upgraded the Wavelength workspace from 0.10 to published 0.13. Moved URL and timestamp rules into Floe behind the TypeScript API. Checked callers, declarations and rollback. No production deployment.
- [x] 69. [Compiler profiling](https://github.com/cowgoesmeow/privfloe/pull/201). Removed discarded body serialization from interface signatures and checked invalidation. Retained full compiler identity checks.
- [x] 70. [Completion scheduling](https://github.com/cowgoesmeow/privfloe/pull/199). Scoped linked state to the project, shortened document locking and exercised edits, dependency changes and cancellation.
- [x] 71. [Compiler robustness](https://github.com/cowgoesmeow/privfloe/pull/203). Added seeded programs, malformed inputs, inference bounds and a runtime oracle. Fixed unterminated strings and grouping with nested commas.
- [x] 72. [TypeScript packages](https://github.com/cowgoesmeow/privfloe/pull/200). Exercised direct calls and adapters, nested unsupported fields and strict declaration consumers across three TypeScript versions.
- [x] 73. [Platform checks](https://github.com/cowgoesmeow/privfloe/pull/204). Public 0.12 → 0.13 → 0.12 passed on native Linux x64 and ARM64. The candidate archive checks use QEMU for ARM64 and Wine for Windows x64.
- [x] 74. [Contract audit](https://github.com/cowgoesmeow/privfloe/pull/205). Added package and failure-path checks and documented compatibility boundaries.

## Still required before RC1

- [ ] Verify public mise installation, upgrade and rollback on native Windows x64. Repeat the native checks on Linux with the published candidate.
- [ ] Complete a production consumer rollout and record the rollback outcome.
