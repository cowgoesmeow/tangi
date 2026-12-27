# Floe 0.31 — Correctness, TypeScript contracts and editor usability

[Roadmap](https://github.com/cowgoesmeow/privfloe/blob/release/privfloe-0.31.0/floe-roadmap/README.md) · [0.30 tasks](https://github.com/cowgoesmeow/privfloe/blob/v0.30.0-privfloe.1/floe-roadmap/TASKS.md)

- [ ] 250. Await asynchronous collect expressions for every Result consumer.
- [ ] 251. Check every collected error against one consistent type.
- [ ] 252. Require boolean match guards.
- [ ] 253. Accumulate independent fallible tails without evaluating dependent success expressions after failure.
- [ ] 254. Reject tuple patterns on incompatible concrete subjects.
- [ ] 255. Preserve function, union and intersection grouping in TypeScript exports.
- [ ] 256. Project imported Floe types into direct SDK checks.
- [ ] 257. Infer callback parameters from rest elements.
- [ ] 258. Honor defaulted parameters in SDK probes.
- [ ] 259. Restrict normal suggestions to visible lexical bindings.
- [ ] 260. Rank pipe overloads by receiver before deduplication.
- [ ] 261. Discover unopened local exports and respect existing imports and aliases.
- [ ] 262. Find references in closed workspace files.
- [ ] 263. Show signature help for Floe functions and standard library calls.
- [ ] 264. Make Neovim quickfix navigable and align VS Code task commands.
- [ ] 265. Verify unchanged standalone outputs in one locked pass.
- [ ] 266. Borrow unchanged watch artifacts during publication.
- [ ] 267. Reuse string pattern captures for tests, guards and bindings.
- [ ] 268. Share immutable editor overlay snapshots across analyses.
- [ ] 269. Require paired scale, many-buffer, churn, collection and pattern measurements.

One draft release PR. Publication requires explicit approval. Native distribution (#439) and production rollback (#440) remain separate stable gates.
