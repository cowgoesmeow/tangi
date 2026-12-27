# Release tasks

[Roadmap](README.md) · [Previous tasks](https://github.com/cowgoesmeow/privfloe/blob/v0.27.0-privfloe.2/floe-roadmap/TASKS.md)

## 1.0 RC1 — Stabilization and compatibility

### Compiler and application code

- [ ] 186. [Resolve the three known failures and audit wrong-code risks](https://github.com/cowgoesmeow/privfloe/issues/431). Verify inference, matching and evaluation order on Node and Bun.
- [ ] 187. [Stress TypeScript interop](https://github.com/cowgoesmeow/privfloe/issues/432). Check real dependencies, overloads, complex generics, mapped and conditional types, and strict callers.
- [ ] 188. [Remove application friction](https://github.com/cowgoesmeow/privfloe/issues/433). Use real examples to identify inconsistent syntax, surprising inference and unnecessary annotations.

### Development experience and output

- [ ] 189. [Improve diagnostics and recovery](https://github.com/cowgoesmeow/privfloe/issues/434). Verify useful ranges, guidance and recovery from incomplete edits.
- [ ] 190. [Verify mixed-workspace editing](https://github.com/cowgoesmeow/privfloe/issues/435). Exercise completion, imports, rename and navigation in Neovim and VS Code.
- [ ] 191. [Reduce incremental costs and editor memory](https://github.com/cowgoesmeow/privfloe/issues/436). Measure small builds, HMR and long-running sessions against 0.27.
- [ ] 192. [Simplify generated code](https://github.com/cowgoesmeow/privfloe/issues/437). Check allocations, closures, runtime behavior and source maps.

### Freeze and release evidence

- [ ] 193. [Rehearse the 1.x compatibility freeze](https://github.com/cowgoesmeow/privfloe/issues/438). Check source, standard library, CLI, configuration, runtime layouts, declarations and helpers.
- [ ] 194. [Qualify native distribution](https://github.com/cowgoesmeow/privfloe/issues/439). Verify mise upgrade and rollback on both Linux architectures and Windows x64, plus VSIX pairing.
- [ ] 195. [Validate a real consumer upgrade and rollback](https://github.com/cowgoesmeow/privfloe/issues/440). Rehearse only in `wavelength-floe`; obtain separate production authorization.

Target `release/privfloe-1.0.0` with independently reviewed task PRs. Before requesting publication, review the combined candidate against the [RC blockers](COMPATIBILITY.md#rc-blockers).
