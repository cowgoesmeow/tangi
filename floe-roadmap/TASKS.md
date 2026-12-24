# Release tasks

[Roadmap](README.md) · [Previous tasks](https://github.com/cowgoesmeow/privfloe/blob/v0.10.0-privfloe.1/floe-roadmap/TASKS.md)

## 0.11.0-privfloe.1 — language ergonomics and compiler hardening

- [ ] 47. [Pipe field projections](https://github.com/cowgoesmeow/privfloe/issues/145). Support nested and repeated projections with single evaluation and editor tooling.
- [ ] 48. Compiler correctness. Differentially test complex inference, generated TypeScript and runtime behavior with reproducible fuzz cases.
- [ ] 49. Incremental builds. Skip unnecessary work and writes on ordinary builds without reusing stale artifacts.
- [ ] 50. TypeScript interop. Resolve overloads and generic calls against real npm declarations and explain incompatible arguments.
- [ ] 51. Language server memory. Reduce redundant allocations and retained trees during edit bursts without serving stale diagnostics.
- [ ] 52. Developer experience. Offer actionable diagnostics and safe corrections across CLI and editors.
- [ ] 53. Real-world adoption. Migrate a real TypeScript package, compare its public API and runtime behavior and document friction.
