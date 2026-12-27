# Release tasks

[Roadmap](README.md) · [RC1 tasks](https://github.com/cowgoesmeow/privfloe/blob/v1.0.0-privfloe.1/floe-roadmap/TASKS.md)

## 1.0 RC2 — Correctness and everyday feedback

### Compiler

- [ ] 196. [Group match expressions in generated code](https://github.com/cowgoesmeow/privfloe/issues/458). Exercise arithmetic, member access and nested conditions on Bun and Node, including guarded and simple subjects.
- [ ] 197. [Preserve shorthand predicates and callback types](https://github.com/cowgoesmeow/privfloe/issues/459). Check logical RHS evaluation, arithmetic inference and propagation boundaries. Diagnose unsupported forms before code generation.
- [ ] 198. [Enforce erased Option safety on indexing](https://github.com/cowgoesmeow/privfloe/issues/460). Reject ambiguous nested payloads consistently with Array.at while preserving valid array and tuple access.

### TypeScript

- [ ] 199. [Preserve variadic tuple safety at the TypeScript boundary](https://github.com/cowgoesmeow/privfloe/issues/461). Prevent missing elements from being projected as required. Preserve fixed tuples and give actionable diagnostics for unsupported shapes.
- [ ] 200. [Resolve rest parameters independently of call order](https://github.com/cowgoesmeow/privfloe/issues/462). Exercise zero and multiple arguments in both orders, including required prefixes and type errors.
- [ ] 201. [Align native probes with caught Results and nullable arguments](https://github.com/cowgoesmeow/privfloe/issues/463). Compare inferred and annotated untrusted bindings, nested and direct nullable calls, and strict negative controls.

### Editors

- [ ] 202. [Preserve record keys during rename](https://github.com/cowgoesmeow/privfloe/issues/464). Verify shorthand expansion, aliases, shadowing and resulting source through LSP edits.
- [ ] 203. [Synchronize dependent editor snapshots](https://github.com/cowgoesmeow/privfloe/issues/465). Ensure requests following unsaved dependency changes see current exports, including rapid changes and recovery.
- [ ] 204. [Repair constant navigation and pipe imports](https://github.com/cowgoesmeow/privfloe/issues/466). Resolve closed-file exported constants and suggest only accessible functions with correct relative paths.

### Performance

- [ ] 205. [Reuse watch dependency analysis and invalidation](https://github.com/cowgoesmeow/privfloe/issues/467). Avoid repeat traversal and parsing while preserving transitive invalidation, failure recovery and dependency changes.
- [ ] 206. [Reduce incremental emission allocations](https://github.com/cowgoesmeow/privfloe/issues/468). Reuse unchanged emitted bodies without altering output, collisions, maps or stale file removal. Measure the effect.
- [ ] 207. [Reduce configured-project and cold-build costs](https://github.com/cowgoesmeow/privfloe/issues/469). Avoid redundant input work, protect ambient invalidation and compare realistic configured and pure workloads with RC1.

### Developer experience

- [ ] 208. [Align generated starters with packaging and custom output](https://github.com/cowgoesmeow/privfloe/issues/470). Exercise library helper exports in a packed consumer and React adapters with configured output directories.
- [ ] 209. [Bound filesystem batching and editor benchmark waits](https://github.com/cowgoesmeow/privfloe/issues/471). Check busy directories, meaningful changes, rename and rescan events, and missing editor responses with actionable timeouts.

### Qualification

- [ ] 210. [Reconcile reference material with executable semantics](https://github.com/cowgoesmeow/privfloe/issues/472). Align array and tuple indexing, shorthand and interop guidance with actual behavior. Add consumer-level regression coverage.
- [ ] 211. [Qualify the integrated RC2 candidate](https://github.com/cowgoesmeow/privfloe/issues/473). Compare RC1 on the same host, run local release gates, verify staged archives and downstream callers, and record residual risks. Keep native Windows and production authorization separate.

Keep [native distribution](https://github.com/cowgoesmeow/privfloe/issues/439) and [production rollback](https://github.com/cowgoesmeow/privfloe/issues/440) open as separate stable gates.
