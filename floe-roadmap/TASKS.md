# Floe 0.31 — Correctness, TypeScript contracts and editor usability

[Roadmap](https://github.com/cowgoesmeow/privfloe/blob/release/privfloe-0.31.0/floe-roadmap/README.md) · [0.30 tasks](https://github.com/cowgoesmeow/privfloe/blob/v0.30.0-privfloe.1/floe-roadmap/TASKS.md)

- [x] 250. Await asynchronous collect expressions for every Result consumer.
- [x] 251. Check every collected error against one consistent type.
- [x] 252. Require boolean match guards.
- [x] 253. Accumulate independent fallible tails without evaluating dependent success expressions after failure.
- [x] 254. Reject tuple patterns on incompatible concrete subjects.
- [x] 255. Preserve function, union and intersection grouping in TypeScript exports.
- [x] 256. Project imported Floe types into direct SDK checks.
- [x] 257. Infer callback parameters from rest elements.
- [x] 258. Honor defaulted parameters in SDK probes.
- [x] 259. Restrict normal suggestions to visible lexical bindings.
- [x] 260. Rank pipe overloads by receiver before deduplication.
- [x] 261. Discover unopened local exports and respect existing imports and aliases.
- [x] 262. Find references in closed workspace files.
- [x] 263. Show signature help for Floe functions and standard library calls.
- [x] 264. Make Neovim quickfix navigable and align VS Code task commands.
- [x] 265. Verify unchanged standalone outputs in one locked pass.
- [x] 266. Borrow unchanged watch artifacts during publication.
- [x] 267. Reuse string pattern captures for tests, guards and bindings.
- [x] 268. Share immutable editor overlay snapshots across analyses.
- [x] 269. Require paired scale, many-buffer, churn, collection and pattern measurements.

One draft release PR. Publication requires explicit approval. Native distribution (#439) and production rollback (#440) remain separate stable gates.
