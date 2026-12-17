# Release tasks

[Roadmap and merge policy](README.md) · Mark complete only after independent review and local verification.

## 0.4.0-privfloe.3

- [ ] 1. **Template interpolation.** Require one complete expression; report errors at the original location. Exercise nesting, escaped delimiters, backslashes and emitted runtime values.
- [ ] 2. **Test runner.** Discover valid whitespace, fail on broken suites and failed assertions, preserve local imports and isolate concurrent runs. Check cleanup on failure.
- [ ] 3. **Source positions.** Index line starts once per lowering context. Preserve byte columns across UTF-8, newlines and interpolation. Compare scaling at multiple sizes.
- [ ] 4. **CLI diagnostics.** Show warnings consistently for check, doctor, build and test. Preserve successful warning-only exits and nonzero error exits.
- [ ] 5. **Formatting.** Fail `fmt --check` when files cannot be verified. Report skipped files and reformat counts without writing in check mode.
- [ ] 6. **Installation.** Verify a pinned fork CLI with mise. Document supported platforms, version checks and rollback without an upstream installer.
- [ ] 7. **Performance baseline.** Record cold/warm check, build by size, peak memory, multi-file tests, watch edits, LSP diagnostics including p95 and Vite startup/HMR. Document the command, inputs and environment.

## 0.5.0

- [ ] 8. **Incremental watch.** Revisit changed modules and affected importers only. Compare clean versus watched results after interface changes, deletions, atomic saves, config changes and recovery.
- [ ] 9. **Bundler compiler reuse.** Measure startup, coalesce identical in-flight requests and reuse compiler sessions where beneficial. Isolate roots and targets; test rejected edits and invalidation.
- [ ] 10. **Editor scheduling.** Avoid blocking unrelated projects during analysis. Verify rapid edits and dependency rechecks cannot publish stale versions; compare p95 latency.
- [ ] 11. **Editor recovery.** Build a recovery tree and CLI-equivalent parse diagnostics from one parse. Retain hover and completion while typing incomplete expressions.
- [ ] 12. **Dependency notifications.** Exercise real editor-to-server changes to TS declarations, package metadata, config and lockfiles, including registration failure and recovery.
- [ ] 13. **Playground.** Share one WASM build between local and site playgrounds. Verify valid input, diagnostics, recovery and missing-asset messaging in a browser.
