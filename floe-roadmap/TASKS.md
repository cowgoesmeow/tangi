# Release tasks

[Roadmap](README.md) · [Previous tasks](https://github.com/cowgoesmeow/privfloe/blob/v0.25.0-privfloe.1/floe-roadmap/TASKS.md)

## 0.26 — TypeScript interop and editor distribution

- [ ] 167. Emit strict TypeScript for unannotated generic functions. Preserve input and return types for identity functions and variant wrappers without falling back to `any`. [#361](https://github.com/cowgoesmeow/privfloe/issues/361)
- [ ] 168. Preserve generic tagged unions in foreign-call probes. Accept valid TypeScript payloads, reject incompatible ones and preserve qualified enum access. [#367](https://github.com/cowgoesmeow/privfloe/issues/367)
- [ ] 178. Build a fork-specific VSIX from the release tag, smoke-test it in a clean VS Code profile and require it in every public release and checksum manifest. Verify CLI selection through mise and document installation and upgrades. [#371](https://github.com/cowgoesmeow/privfloe/issues/371)

### Additional proposed work

- 169. Propagate expected types consistently across expressions, callbacks and pipes.
- 170. Expand npm compatibility tests using real TypeScript declarations and callers.
- 171. Simplify error propagation and transformation in synchronous and async code.
- 172. Reduce collection pipeline allocations and emitted size without changing effects.
- 173. Improve repeat builds and measure watch latency for edits and dependency changes.
- 174. Improve inference diagnostics, imports and exhaustive-match quick fixes.
- 175. Make generated JavaScript easier to read and verify source-mapped stack traces.
- 176. Start a Wavelength feature migration early to expose real interop gaps.
- 177. Add migration examples, a backend tutorial and runnable documentation.
