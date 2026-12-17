# Phase 11 — Conditional expressions and runtime environments

**Target:** `0.3.0-privfloe.5` · **Baseline:** `v0.3.0-privfloe.4` · [Previous phase](10-semantic-interop.md) · [Verification](04-verification.md)

First, let developers express a boolean choice without spelling out a two-arm `match`. Then make the compiler and editor agree about where a module can run. A Bun workspace can contain a Node service, a browser app and a portable library. Installing dependencies with Bun must not grant any of them access to `Bun.serve`.

One scoped PR per numbered task, in order, against `dev`. Record the PR and local verification when checking an item off. Keep hosted CI disabled. Open a draft `dev` → `main` release PR after the first merge. Promotion and publication require separate approval.

## First slice: task 53

- [x] **53 — Restore `if` / `else` expressions.** [#41](https://github.com/cowgoesmeow/privfloe/pull/41) · 325 Rust tests, 73 grammar cases, eight conditional protocol tests, Clippy, portable core and three example builds passed. Two existing Node declaration assertions also fail on `.4` (TS2580 vs TS2591); resolve under task 57.

```floe
let label = if age < 13 {
    "child"
} else if age < 18 {
    "teen"
} else {
    "adult"
}
```

- Preserve the original syntax in the CST and formatter. Lower to boolean `match` before checking, with unique expression IDs and original source spans. Do not duplicate the condition or add a second branch type checker.
- Test nested expressions, branch-local bindings, precedence, single evaluation of effectful conditions and evaluation of only the selected branch. Compare runtime values and inferred types with equivalent `match` expressions in both output modes.
- Replace the banned-keyword tests. Cover missing `else`, stray `else`, non-boolean conditions, incompatible results and recovery while editing. Point diagnostics at the offending source, not a generated arm.
- Ship formatter round trips, editor grammars, snippets, LSP completion, hover, navigation and diagnostics, example apps, site docs and `docs/llms.txt` in the same PR.

## Environment model

Proposed `floe.json` for a single target: `{ "runtime": "bun" }`. For a fullstack application:

```json
{
  "environments": {
    "server": "bun",
    "client": "browser"
  }
}
```

Environment names describe **where** code runs. Runtime profiles describe **what** is available there. `server` could just as well target Node. No framework selector, executable config or new language annotations. Unconfigured projects retain existing behavior.

`db.server.fl` runs on the server, `storage.client.fl` in the browser. Unqualified files are shared by default. Shared is a set of execution contexts, not a union of globals or a third runtime. A library targeting `es` promises only ECMAScript globals; a shared app module can use additional APIs supported by all its targets. A common name alone does not guarantee compatible signatures or results.

## Release tasks — module contexts

- [ ] **54 — Prove isolation and establish baselines.** Compare multiple configured TSRS projects in one session with isolated sessions. Alternate Bun, Node and browser queries on the same path, including unsaved edits, imported global augmentations and conflicting conditional exports. Record cold and warm timings, memory, graph reads and checker calls next to the [Phase 10 measurements](../experiments/tsrs-interop/results/semantic-baseline.md). Choose the least costly design that gives the same answers as isolated clean runs.
- [ ] **55 — Define project configuration.** Ship a JSON Schema, single-runtime shorthand and named environments. Define package discovery, explicit inheritance, precedence relative to `tsconfig`, cycle detection and actionable diagnostics for conflicting settings. Never inherit a sibling's runtime or infer it from the package manager.
- [ ] **56 — Isolate ambient declarations.** Start with `es`, `browser`, `node`, `bun` and `worker`. Derive globals from TSRS libraries and installed declarations, not handwritten API lists. Prevent fallback DOM globals, hoisted types and transitive augmentations from granting unrelated capabilities. Explain missing type packages. Test `Bun.serve`, `globalThis.Bun`, shadowed identifiers, `document`, `fetch` and differing timer types.
- [ ] **57 — Resolve modules for the target.** Apply effective export conditions and runtime policy to built-ins, aliases, npm packages and linked sources. Check `node:fs`, bare `fs`, Bun-only imports and packages with separate browser/server entry points. Distinguish an unavailable API from a missing dependency. Preserve consumer-facing ESM specifiers.
- [ ] **58 — Classify modules.** Support named suffixes and optional include patterns relative to the owning package. Reject ambiguous rules, explain the winning rule and recompute after renames. Respect workspace package boundaries without requiring a build first.
- [ ] **59 — Check shared code and import chains.** Validate each applicable environment, including exported types. Trace direct and transitive dependencies through re-exports, cycles, side effects and statically resolvable dynamic imports. Exempt only imports actually erased at runtime. Show the shortest offending chain. Report limits for opaque dependencies and nonliteral imports rather than claiming bundle safety.
- [ ] **60 — Make incremental work proportional to the edit.** Share parsing and lowering; isolate semantic annotations, snapshots and resolution results by effective environment. Invalidate affected dependents on overlay, manifest, config, lockfile and declaration changes. A server-only edit must not query an unaffected client checker. Avoid a project per file or callback.
- [ ] **61 — Explain environments in the CLI and LSP.** Show the active targets and selection reason for a path. Make completion, hover, definition and diagnostics agree with `floe check`. Merge identical errors, identify failing environments and suggest a valid fix. Recover after config edits without restarting the editor.
- [ ] **62 — Align build and bundler behavior.** Use the same effective environment for checking, declaration emit and JS output. Key Vite resolution, dependencies, failures and HMR by environment and file. Verify client/SSR separation, older supported Vite versions, Bun and library consumers. Reject incompatible shared declarations instead of publishing one target's answer by accident.
- [ ] **63 — Verify and prepare `.5`.** Update starters, examples, migration guidance and release notes. Replay fresh standalone, workspace and SSR projects with strict TypeScript consumers. Compare unconfigured and single-target performance against task 54; investigate warm regressions above 5% on matched runs. Record multi-target memory and edit costs. Verify packaged installs, reproducible archives and rollback.

## Follow-on tasks — execution inside a module (proposed `.6`)

A callback that runs only in the browser is not the same thing as code removed from the server bundle. Module initialization and captured values still need separate checks. Until a transformation is verified, keep the enclosing module's restrictions and recommend a separate module or typed adapter.

- [ ] **64 — Define integration metadata.** Specify declarative, versioned rules for execution-only callbacks, environment-specific implementations and transformed remote calls. Integrations reference environment names; no framework enum in Floe. Metadata alone cannot authorize an RPC boundary.
- [ ] **65 — Resolve callback identity.** Follow actual imported symbols, aliases, re-exports and builder chains. Test shadowing, captured values, nested callbacks and ordinary functions with matching names. Batch semantic queries per environment.
- [ ] **66 — Verify React execution contexts.** Keep SSR rendering shared. Allow browser work inside verified effect callbacks, not in argument evaluation, dependency arrays or top-level imports. Check cleanup functions and hydration.
- [ ] **67 — Connect bundler environments.** Map bundler graphs and conditions to named Floe environments. Verify plugin order, source maps, invalidation and transformed `.fl` modules in development and production.
- [ ] **68 — Distinguish local and remote calls.** Require evidence of extraction before allowing a client to invoke a server implementation through a stub. Reject unsupported emit paths, leaked captures and invalid cross-boundary values.
- [ ] **69 — Exercise TanStack Start as an integration.** Test SSR, client navigation, shared loaders, server functions, server-only helpers and protected modules. Keep framework knowledge out of core configuration.
- [ ] **70 — Check environment-specific branches.** Validate paired client/server implementations and supported guards. Narrow a guard only when execution semantics justify it; never use a guard to excuse an eager import.
- [ ] **71 — Inspect actual deployment artifacts.** Check client chunks and maps for server-only sentinel code and secrets. Exercise failed extraction, transitive imports, HMR and deployment with the producer sources removed.
- [ ] **72 — Measure and release execution contexts.** Repeat the isolation, performance and packaging gates, document supported integrations and state which guarantees require a bundler.

## References

[TypeScript project environments](https://www.typescriptlang.org/docs/handbook/modules/guides/choosing-compiler-options.html) · [Bun declarations](https://bun.com/docs/typescript) · [Vite environment API](https://vite.dev/guide/api-environment-plugins) · [React effects](https://react.dev/reference/react/useEffect) · [TanStack execution model](https://tanstack.com/start/latest/docs/framework/react/guide/execution-model) · [Import protection](https://tanstack.com/start/latest/docs/framework/react/guide/import-protection)
