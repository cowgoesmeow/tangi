# Release tasks

[Roadmap and merge policy](README.md) · Mark complete only after independent review and local verification.

## 0.4.0-privfloe.3

- [x] 1. **Template interpolation** [#66](https://github.com/cowgoesmeow/privfloe/pull/66). Validate one expression and preserve nested diagnostics, escapes and runtime values.
- [x] 2. **Test runner** [#69](https://github.com/cowgoesmeow/privfloe/pull/69). Discover suites regardless of whitespace, propagate failures and isolate module graphs and concurrent runs.
- [x] 3. **Source positions** [#63](https://github.com/cowgoesmeow/privfloe/pull/63). Index line starts, preserve UTF-8 byte columns and [measure scaling](BASELINE.md#source-position-scaling).
- [x] 4. **CLI diagnostics** [#67](https://github.com/cowgoesmeow/privfloe/pull/67). Report warnings without failing warning-only check, doctor, build and test commands.
- [x] 5. **Formatting** [#65](https://github.com/cowgoesmeow/privfloe/pull/65). Fail incomplete `fmt --check` runs and count skipped and unformatted inputs without rewriting them.
- [x] 6. **Installation** [#64](https://github.com/cowgoesmeow/privfloe/pull/64). Verify a pinned mise installation and document platforms, version checks and rollback.
- [x] 7. **Performance baseline** [#68](https://github.com/cowgoesmeow/privfloe/pull/68). Record [measurements and reproduction steps](BASELINE.md) for CLI, memory use, watch, LSP and Vite.

## 0.5.0

- [ ] 8. **Incremental watch.** Revisit changed modules and affected importers only. Compare clean versus watched results after interface changes, deletions, atomic saves, config changes and recovery.
- [ ] 9. **Bundler compiler reuse.** Measure startup, coalesce identical in-flight requests and reuse compiler sessions where beneficial. Isolate roots and targets; test rejected edits and invalidation.
- [ ] 10. **Editor scheduling.** Avoid blocking unrelated projects during analysis. Verify rapid edits and dependency rechecks cannot publish stale versions; compare p95 latency.
- [ ] 11. **Editor recovery.** Build a recovery tree and CLI-equivalent parse diagnostics from one parse. Retain hover and completion while typing incomplete expressions.
- [ ] 12. **Dependency notifications.** Exercise real editor-to-server changes to TS declarations, package metadata, config and lockfiles, including registration failure and recovery.
- [ ] 13. **Playground.** Share one WASM build between local and site playgrounds. Verify valid input, diagnostics, recovery and missing-asset messaging in a browser.
