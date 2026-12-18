# Release tasks

[Roadmap and merge policy](README.md) · [Previous release](https://github.com/cowgoesmeow/privfloe/tree/v0.7.0-privfloe.1/floe-roadmap/TASKS.md)

## 0.8.0-privfloe.1 — incremental TypeScript adoption

- [x] 26. [Flat conditional AST](https://github.com/cowgoesmeow/privfloe/pull/109) ([#101](https://github.com/cowgoesmeow/privfloe/issues/101)). Keep conditions ordered and require a fallback. Share result type checks with `match` and cover branch diagnostics, scope, async and short-circuiting.
- [x] 27. [Generated interop helpers](https://github.com/cowgoesmeow/privfloe/pull/107) ([#102](https://github.com/cowgoesmeow/privfloe/issues/102)). Opt in with `emitHelpers`. Set up `./helpers` separately from the root export. Verify Result, Option and exhaustive tagged union inference in a strict TypeScript consumer. No standalone package or build-time manifest edits.
- [x] 28. [Public API compatibility](https://github.com/cowgoesmeow/privfloe/pull/106). `floe api snapshot` captures public declarations by export path. `floe api check` reports incompatible changes with before/after types and permits compatible additions.
- [x] 29. [Migration assistant](https://github.com/cowgoesmeow/privfloe/pull/111). Preview with `floe migrate src/users.ts --dry-run`. Reject lossy conversions with source spans. Compare the candidate in isolation and never replace the original or an existing sibling.
- [x] 30. [Package verification](https://github.com/cowgoesmeow/privfloe/pull/104). `floe doctor --package` checks an actual packed artifact without publishing. Resolve root and subpaths from isolated Node and strict TypeScript consumers. Catch omitted assets, stale helper exports, broken declaration references and runtime imports of dev-only dependencies.
- [x] 31. [Editor synchronization](https://github.com/cowgoesmeow/privfloe/pull/105). `floe doctor --editors` and Neovim health checks compare CLI, running LSP, plugin and loaded parser compatibility metadata. Distinguish stale, absent and unknown versions. Verify keyword captures and the explicit stale-parser upgrade path.
- [x] 32. [Environment-aware generated tests](https://github.com/cowgoesmeow/privfloe/pull/112). Inline tests keep private access. External `.test.fl` suites use ordinary imports. The same portable suite passed on Bun, Node, Chromium and a dedicated worker, and rejected promises failed on all four. Coverage includes filtering, bounded jobs, watch invalidation, emit-only output and production isolation.

The [adoption flow](README.md) passed with the [original TypeScript file retained](https://github.com/cowgoesmeow/privfloe/pull/113), generated helpers, packed-package verification and a generated consumer suite. See the [performance comparison](BASELINE.md) for the [paired build fixture](https://github.com/cowgoesmeow/privfloe/pull/108) and [resolver changes](https://github.com/cowgoesmeow/privfloe/pull/110).
