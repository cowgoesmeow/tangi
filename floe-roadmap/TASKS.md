# Floe 0.30 — Correctness, TypeScript boundaries and editor feedback

[Roadmap](https://github.com/cowgoesmeow/privfloe/blob/release/privfloe-0.30.0/floe-roadmap/README.md) · [0.29 tasks](https://github.com/cowgoesmeow/privfloe/blob/v0.29.0-privfloe.1/floe-roadmap/TASKS.md)

- [ ] 230. Compare Map and Set contents and preserve array lengths in structural equality.
- [ ] 231. Check array pattern lengths, refutable elements and guards before declaring a match exhaustive.
- [ ] 232. Diagnose unknown and duplicate named variant fields without breaking aliases.
- [ ] 233. Restrict Record.get and Record.has to own properties.
- [ ] 234. Evaluate required nullable and nested properties once at TypeScript boundaries.
- [ ] 235. Align Array.indexOf with Array.contains and structural equality.
- [ ] 236. Skip sparse holes consistently in Result.collect.
- [ ] 237. Preserve public constructor and pattern labels when renaming bindings.
- [ ] 238. Prevent stale importer responses when a dependency overlay closes.
- [ ] 239. Offer match patterns for the actual subject, including imported variants.
- [ ] 240. Distinguish omitted, null and supplied optional nullable arguments.
- [ ] 241. Exercise direct generic SDK inference and rejected callbacks with real declarations.
- [ ] 242. Check positive and negative Wavelength declarations in disposable install, upgrade and rollback copies.
- [ ] 243. Avoid revalidating all generated files immediately after a watch build.
- [ ] 244. Avoid copying resolution maps during editor error recovery.
- [ ] 245. Index exported functions for cross-file pipe completions.
- [ ] 246. Profile cached checks and remove redundant work without weakening invalidation.
- [ ] 247. Extend the playground with realistic collection and lookup examples.
- [ ] 248. Exercise regressions across Floe, strict TypeScript, Node, Bun and Neovim.
- [ ] 249. Independently review and qualify the combined candidate against 0.29.

One isolated JJ workspace, separate task commits and one draft release PR. Publication requires explicit approval. Native distribution (#439) and production rollback (#440) remain separate stable gates.
