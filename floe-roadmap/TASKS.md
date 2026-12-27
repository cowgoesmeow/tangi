# Release tasks

[Roadmap](README.md) · [0.28 tasks](https://github.com/cowgoesmeow/privfloe/blob/v0.28.0-privfloe.1/floe-roadmap/TASKS.md)

## 0.29 — Editor setup, mixed projects and everyday performance

- [x] 212. Install, check and uninstall an offline Neovim package with a matching native parser on Linux x64, ARM64 and Windows x64. Preserve unmanaged files and support upgrades and rollback.
- [x] 213. Provide automatic LSP setup, opt-outs, format, import, annotation, functions, check, build, test, nearest test, info and restart commands. Respect existing clients and user settings.
- [x] 214. Navigate TypeScript imports to Floe, list TypeScript references and open generated implementations. Reject ambiguous or stale targets, including unsaved edits.
- [x] 215. Exercise clean editor install, upgrade, rollback and removal in disposable profiles, including real completion and navigation.
- [x] 216. Preserve fixed tuples through structural optional-field conversion under strict TypeScript and at runtime (#496).
- [x] 217. Report the actual required undefined field instead of synthetic Object members (#497).
- [x] 218. Audit omitted, undefined and null values in both directions. Exercise optional properties, false, zero and empty strings.
- [x] 219. Infer generic callback types through chained pipes and imported TypeScript functions without losing rejected cases.
- [x] 220. Exercise Zod, Drizzle, Hono, React and TanStack against real package declarations and strict consumers.
- [x] 221. Show expected and actual types and actionable suggestions at failing expressions.
- [x] 222. Offer checked annotation and import actions plus targeted fixes for common errors on unsaved buffers.
- [x] 223. Reduce redundant work on incremental builds and warm checks. Measure cold and warm runs separately.
- [x] 224. Reduce retained memory in long LSP sessions with edits and dependency churn.
- [x] 225. Invalidate affected monorepo dependants without rebuilding unrelated packages. Cover changes, deletion and recovery.
- [x] 226. Exercise a realistic mixed TypeScript and Floe application in the playground, including both directions of consumption.
- [x] 227. Document an incremental TypeScript migration with runnable parallel examples and rollback.
- [x] 228. Simplify fallible collection pipelines with Result.collect and Array.partitionMap, including inference, runtime behavior and editor support.
- [ ] 229. Qualify the combined candidate against 0.28, verify editor archives, review task commits and the integrated tree independently.

One isolated workspace and one draft PR. Keep a separate commit per task. Publication requires explicit approval. Native distribution (#439) and production rollback (#440) remain separate stable gates.
