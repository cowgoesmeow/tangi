# Floe 0.30 — Correctness, TypeScript boundaries and editor feedback

[Roadmap](https://github.com/cowgoesmeow/privfloe/blob/release/privfloe-0.30.0/floe-roadmap/README.md) · [0.29 tasks](https://github.com/cowgoesmeow/privfloe/blob/v0.29.0-privfloe.1/floe-roadmap/TASKS.md)

- [x] 230. Compare Map and Set contents and preserve array lengths in structural equality.
- [x] 231. Check array pattern lengths, refutable elements and guards before declaring a match exhaustive.
- [x] 232. Diagnose unknown and duplicate named variant fields without breaking aliases.
- [x] 233. Restrict Record.get and Record.has to own properties.
- [x] 234. Evaluate required nullable and nested properties once at TypeScript boundaries.
- [x] 235. Align Array.indexOf with Array.contains and structural equality.
- [x] 236. Skip sparse holes consistently in Result.collect.
- [x] 237. Preserve public constructor and pattern labels when renaming bindings.
- [x] 238. Prevent stale importer responses when a dependency overlay closes.
- [x] 239. Offer match patterns for the actual subject, including imported variants.
- [x] 240. Distinguish omitted, null and supplied optional nullable arguments.
- [x] 241. Exercise direct generic SDK inference and rejected callbacks with real declarations.
- [x] 242. Check positive and negative Wavelength declarations in disposable install, upgrade and rollback copies.
- [x] 243. Avoid revalidating all generated files immediately after a watch build.
- [x] 244. Avoid copying resolution maps during editor error recovery.
- [x] 245. Index exported functions for cross-file pipe completions.
- [x] 246. Profile cached checks and remove redundant work without weakening invalidation.
- [x] 247. Extend the playground with realistic collection and lookup examples.
- [x] 248. Exercise regressions across Floe, strict TypeScript, Node, Bun and Neovim.
- [x] 249. Independently review and qualify the combined candidate against 0.29.

## Qualification

- Independent reviews covered compiler semantics, editor state, SDK projection and release integration. Regression cases include awaited pipes, omitted optional fields inside parentheses, alias-aware match snippets and nested array patterns beyond the coverage limit.
- Passed: 2,351 library tests, 124 focused core tests, 558 release-gate Rust tests, 648 LSP tests, Clippy, strict TypeScript 5.9/6/7 consumers and actual Node/Bun runs.
- Verified packaged VS Code and Neovim upgrades, the browser playground, and new and existing React and TanStack apps in Chromium.
- Linux x64, Linux arm64 and Windows x64 passed install, upgrade and rollback. Disposable Wavelength copies passed declaration checks and 291 tests at each stage.
- [Performance results](https://github.com/cowgoesmeow/privfloe/blob/release/privfloe-0.30.0/floe-roadmap/BASELINE.md#030-qualification): all nine budgets passed at six and 36 pairs. Repeat builds and dependency churn memory remain priorities.

One isolated JJ workspace, separate task commits and one draft release PR. Publication requires explicit approval. Native distribution (#439) and production rollback (#440) remain separate stable gates.
