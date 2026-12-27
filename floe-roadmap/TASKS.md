# Release tasks

[Roadmap](README.md) · [Previous tasks](https://github.com/cowgoesmeow/privfloe/blob/v0.27.0-privfloe.2/floe-roadmap/TASKS.md)

## 1.0 RC1 — Stabilization and compatibility

### Compiler and application code

- [x] 186. [Resolve the three known failures and audit wrong-code risks](https://github.com/cowgoesmeow/privfloe/issues/431). Verify inference, matching and evaluation order on Node and Bun. [#447](https://github.com/cowgoesmeow/privfloe/pull/447), [#452](https://github.com/cowgoesmeow/privfloe/pull/452). Captured callbacks keep their parameter types under strict TypeScript.
- [x] 187. [Stress TypeScript interop](https://github.com/cowgoesmeow/privfloe/issues/432). Check real dependencies, overloads, complex generics, mapped and conditional types, and strict callers. [#451](https://github.com/cowgoesmeow/privfloe/pull/451), [#452](https://github.com/cowgoesmeow/privfloe/pull/452). Real package callers pass on TypeScript 5.9, 6 and 7.
- [x] 188. [Remove application friction](https://github.com/cowgoesmeow/privfloe/issues/433). Use real examples to identify inconsistent syntax, surprising inference and unnecessary annotations. [#450](https://github.com/cowgoesmeow/privfloe/pull/450), [#454](https://github.com/cowgoesmeow/privfloe/pull/454). Tuple seeds remove reducer annotations; indexing survives formatting. The store and mixed-package playground pass.

### Development experience and output

- [x] 189. [Improve diagnostics and recovery](https://github.com/cowgoesmeow/privfloe/issues/434). Verify useful ranges, guidance and recovery from incomplete edits. [#449](https://github.com/cowgoesmeow/privfloe/pull/449). Truncated mock calls terminate and independent interpolation errors remain visible.
- [x] 190. [Verify mixed-workspace editing](https://github.com/cowgoesmeow/privfloe/issues/435). Exercise completion, imports, rename and navigation in Neovim and VS Code. [#446](https://github.com/cowgoesmeow/privfloe/pull/446), [#453](https://github.com/cowgoesmeow/privfloe/pull/453). Neovim restart now exits with stdin still open. See the [watcher limitation](COMPATIBILITY.md#rc1-compatibility-decisions).
- [x] 191. [Reduce incremental costs and editor memory](https://github.com/cowgoesmeow/privfloe/issues/436). Measure small builds, HMR and long-running sessions against 0.27. [#442](https://github.com/cowgoesmeow/privfloe/pull/442). All nine budgets passed. [Measured regressions and ranges](BASELINE.md#rc1-qualification) include slower large builds and higher burst RSS.
- [x] 192. [Simplify generated code](https://github.com/cowgoesmeow/privfloe/issues/437). Check allocations, closures, runtime behavior and source maps. [#445](https://github.com/cowgoesmeow/privfloe/pull/445). See the [generated-size and stack trace results](BASELINE.md#generated-output).

### Freeze and release evidence

- [x] 193. [Rehearse the 1.x compatibility freeze](https://github.com/cowgoesmeow/privfloe/issues/438). Check source, standard library, CLI, configuration, runtime layouts, declarations and helpers. [#443](https://github.com/cowgoesmeow/privfloe/pull/443). See [RC1 compatibility decisions](COMPATIBILITY.md#rc1-compatibility-decisions).
- [ ] 194. [Qualify native distribution](https://github.com/cowgoesmeow/privfloe/issues/439). Verify mise upgrade and rollback on both Linux architectures and Windows x64, plus VSIX pairing. [#444](https://github.com/cowgoesmeow/privfloe/pull/444). Native Linux x64 and ARM64 rehearsed. Windows Wine coverage is supplemental; native Windows and public candidate downloads are outstanding.
- [ ] 195. [Validate a real consumer upgrade and rollback](https://github.com/cowgoesmeow/privfloe/issues/440). Rehearse only in `wavelength-floe`; obtain separate production authorization. [#448](https://github.com/cowgoesmeow/privfloe/pull/448). Local upgrade and rollback passed. Production rollout, requests and restoration need separate authorization.

Target `release/privfloe-1.0.0` with independently reviewed task PRs. Before requesting publication, review the combined candidate against the [RC blockers](COMPATIBILITY.md#rc-blockers).
