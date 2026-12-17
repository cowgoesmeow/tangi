# Release tasks

[Roadmap and merge policy](README.md) · [Previous release](https://github.com/cowgoesmeow/privfloe/tree/v0.4.0-privfloe.3/floe-roadmap/TASKS.md)

## 0.5.0-privfloe.1 — [draft #73](https://github.com/cowgoesmeow/privfloe/pull/73)

- [x] 8. **Incremental watch** [#78](https://github.com/cowgoesmeow/privfloe/pull/78). Reuse unaffected modules. Compare clean and watched results after interface changes, deletions, atomic saves, config changes and recovery.
- [x] 9. **Bundler compiler reuse** [#77](https://github.com/cowgoesmeow/privfloe/pull/77). Measure startup, coalesce requests and reuse compiler processes. Isolate roots and targets; test rejected edits and invalidation.
- [x] 10. **Editor scheduling** [#79](https://github.com/cowgoesmeow/privfloe/pull/79). Isolate unrelated projects, reject stale diagnostics during rapid edits and dependency rechecks, and compare [p95 latency](BASELINE.md).
- [x] 11. **Editor recovery** [#74](https://github.com/cowgoesmeow/privfloe/pull/74). Recover symbols and CLI-equivalent diagnostics in one parse. Retain hover and completion while typing incomplete expressions.
- [x] 12. **Dependency notifications** [#76](https://github.com/cowgoesmeow/privfloe/pull/76). Exercise declaration, manifest, config and lockfile changes from Neovim. Test rejected registration and recovery over JSON-RPC.
- [x] 13. **Playground** [#75](https://github.com/cowgoesmeow/privfloe/pull/75). Share one WASM build between local and site playgrounds. Verify valid input, diagnostics, recovery and missing-asset messaging in Chrome.
