# Release tasks

[Roadmap](README.md) · [Previous tasks](https://github.com/cowgoesmeow/privfloe/blob/v0.12.0-privfloe.1/floe-roadmap/TASKS.md)

## 0.13.0-privfloe.1 — qualify the 1.0 contracts

- [ ] 61. Compiler correctness. Unify collection resolution (#174); resolve constructors through aliases and renamed imports (#175). Cover generic aliases, defaults, cycles, re-exports, declarations and runtime keys.
- [ ] 62. TypeScript interop. Exercise exact optionals and unchecked indexing across compiler versions, real overloads, generics and discriminated unions. Diagnose unsupported shapes.
- [ ] 63. Compiler performance. Profile build, cache and service paths; remove redundant work and compare standalone and repeated requests.
- [ ] 64. LSP performance. Reduce retained state and document copies; stress repeated edits, cancellation, stale publications and memory stabilization.
- [ ] 65. Developer experience. Clarify expected and actual types, imports, fields and arity; avoid cascades and offer safe editor fixes. Check CLI/LSP parity.
- [ ] 66. Adoption. Exercise an isolated Wavelength workload, a further package and terminal-width. Verify declarations, runtime and downstream behavior. Document manual migration paths.
- [ ] 67. Qualification. Define stable surfaces and an executable compatibility corpus. Audit documentation, clean mise installs and runtime behavior on all three platforms. Record upgrade steps and RC blockers.
