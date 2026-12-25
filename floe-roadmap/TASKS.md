# Release tasks

[Roadmap](README.md) · [Previous tasks](https://github.com/cowgoesmeow/privfloe/blob/v0.12.0-privfloe.1/floe-roadmap/TASKS.md)

## 0.13.0-privfloe.1 — qualify the 1.0 contracts

- [x] 61. [Compiler correctness](https://github.com/cowgoesmeow/privfloe/pull/190). Consistent collection resolution (#174) and record constructors through aliases and renamed imports (#175). Covers specialization, defaults, opaque boundaries, cycles, re-exports, declarations and runtime keys.
- [x] 62. [TypeScript interop](https://github.com/cowgoesmeow/privfloe/pull/186). Real package signatures, unsupported construct names and native declarations with exact optionals and unchecked indexing across three TypeScript versions.
- [x] 63. [Compiler performance](https://github.com/cowgoesmeow/privfloe/pull/188). Cache probes, parent-relative imports and service setup, with worker-verified comparisons.
- [x] 64. [LSP performance](https://github.com/cowgoesmeow/privfloe/pull/185). Retire stale project roots, borrow publication graphs and stress cancellations and session churn.
- [x] 65. [Developer experience](https://github.com/cowgoesmeow/privfloe/pull/187). Type and argument guidance, fewer cascades and consistent CLI/LSP repair suggestions.
- [x] 66. [Adoption](https://github.com/cowgoesmeow/privfloe/pull/189). Type-only exports, published math implementations, terminal option records and isolated downstream verification.
- [x] 67. [Compatibility and qualification](https://github.com/cowgoesmeow/privfloe/pull/184). Frozen 0.12 consumer, three clean mise installs, [upgrade steps](README.md#upgrading-from-012), [measurements](BASELINE.md) and [RC blockers](COMPATIBILITY.md#rc-blockers).

Integration fixes: [lint and formatting](https://github.com/cowgoesmeow/privfloe/pull/191), [imported types](https://github.com/cowgoesmeow/privfloe/pull/192), [optional fields](https://github.com/cowgoesmeow/privfloe/pull/193), [cache traversal](https://github.com/cowgoesmeow/privfloe/pull/194) and [producer defaults and dispatch](https://github.com/cowgoesmeow/privfloe/pull/195).
