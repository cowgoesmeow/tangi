# Release tasks

[Roadmap](README.md) · [Previous tasks](https://github.com/cowgoesmeow/privfloe/blob/v0.13.0-privfloe.1/floe-roadmap/TASKS.md)

## 0.14.0-privfloe.1 — qualify the 1.0 freeze

- [ ] 68. Production adoption. Upgrade a consumer, migrate another module, verify downstream callers and exercise rollback. Distinguish workspace validation from deployment.
- [ ] 69. Compiler performance. Profile process startup and first builds. Reduce repeated work and verify invalidation after edits.
- [ ] 70. LSP performance. Reduce retained memory and foreign-edit latency. Stress long sessions, cancellation and dependency changes.
- [ ] 71. Compiler robustness. Generate bounded valid and malformed programs. Compare emitted behavior with an independent oracle and guard pathological inference.
- [ ] 72. TypeScript interop. Expand real package coverage, explain unsupported types and check declaration stability.
- [ ] 73. Platform qualification. Exercise native mise installs, version transitions and nontrivial paths on Linux x64, Linux ARM64 and Windows x64. Report emulation separately.
- [ ] 74. Public contracts. Audit language, CLI, configuration, generated JavaScript and runtime helper compatibility. Document what blocks a freeze.
