# Phase 11 — Conditional expressions and runtime environments

**Target:** `0.3.0-privfloe.5` · **Baseline:** `v0.3.0-privfloe.4` · [Previous phase](10-semantic-interop.md) · [Verification](04-verification.md)

First, let developers express a boolean choice without spelling out a two-arm `match`. Then make the compiler and editor agree about where a module can run. A Bun workspace can contain a Node service, a browser app and a portable library. Installing dependencies with Bun must not grant any of them access to `Bun.serve`.

Open scoped PRs for each task or related set of tasks, in order, against `dev`. Record the PR and local verification when checking an item off. Keep hosted CI disabled. Open a draft `dev` → `main` release PR after the first merge. Promotion and publication require separate approval.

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

Use `floe.jsonc` for a single target: `{ "runtime": "bun" }`. For a fullstack application:

```jsonc
{
  // Only runtime profiles and explicitly listed types grant globals.
  "environments": {
    "server": "bun",
    "client": "browser"
  }
}
```

Environment names describe **where** code runs. Runtime profiles describe **what** is available there. `server` could just as well target Node. No framework selector, executable config or new language annotations. Unconfigured projects retain existing behavior.

`db.server.fl` runs on the server, `storage.client.fl` in the browser. Unqualified files are shared by default. Shared is a set of execution contexts, not a union of globals or a third runtime. A library targeting `es` promises only ECMAScript globals; a shared app module can use additional APIs supported by all its targets. A common name alone does not guarantee compatible signatures or results.

## Release tasks — module contexts

- [x] **54 — Prove isolation and establish baselines.** [#43](https://github.com/cowgoesmeow/privfloe/pull/43) · [Measurements and reproduction](../experiments/tsrs-interop/results/environment-baseline.md). Three paired runs and both compiler controls passed. Share sessions for identical overlays; imported global augmentations still require runtime policy.
- [x] **55 — Define project configuration.** [#44](https://github.com/cowgoesmeow/privfloe/pull/44) · `floe.jsonc`, schema, package-local discovery, explicit inheritance, cycle and conflict checks. Verified CLI and editor reload after inherited config changes.
- [x] **56 — Isolate ambient declarations.** [#44](https://github.com/cowgoesmeow/privfloe/pull/44) · Five runtime profiles, explicit declarations and an import-free ambient scope. Tested Bun, globalThis, shadowing, DOM, fetch and timers.
- [x] **57 — Resolve modules for the target.** [#44](https://github.com/cowgoesmeow/privfloe/pull/44) · Builtins, conditional exports, linked sources and declaration lookup. Node diagnostics now suggest Bun for both TS2580 and TS2591.
- [x] **58 — Classify modules.** [#44](https://github.com/cowgoesmeow/privfloe/pull/44) · Named suffixes, package-relative includes and conflicts. Combined checks: 113 Rust tests, 396 LSP tests, portable core, Clippy, three example builds and 47 docs pages.
- [x] **59 — Check shared code and import chains.** [#45](https://github.com/cowgoesmeow/privfloe/pull/45) · Check every target and exported types, trace shortest runtime chains, retain generated bindings and warn for opaque dependencies.
- [x] **60 — Make incremental work proportional to the edit.** [#45](https://github.com/cowgoesmeow/privfloe/pull/45) · Share parsing and sessions, isolate target revisions and invalidate affected dependents without republishing unrelated client diagnostics.
- [x] **61 — Explain environments in the CLI and LSP.** [#45](https://github.com/cowgoesmeow/privfloe/pull/45) · `floe env`, target-aware hover, definitions, completions and config recovery. Verified 657 Rust tests, 406 LSP tests, library Clippy, portable core, three example builds and 47 docs pages.
- [x] **62 — Align build and bundler behavior.** [#46](https://github.com/cowgoesmeow/privfloe/pull/46) · Target-specific JS and declaration emission, conflicting shared output rejection, isolated Vite resolution and HMR. Verified 127 Rust tests, four plugin tests, client and SSR on Vite 5–8, Bun runtime and builds, portable core, Clippy, examples and docs.
- [x] **63 — Verify and prepare `.5`.** [#47](https://github.com/cowgoesmeow/privfloe/pull/47) · Configured starters, examples, migration and release notes. Verified standalone, workspace and SSR projects, strict consumers, React and TanStack browser interaction, six reproducible Linux x64 archives and deployment rollback. [Matched edit and memory results](../experiments/tsrs-interop/results/environment-baseline.md#task-63--release-comparison), including the 80 µs single-ES value-edit overhead.

## `.6` — native configuration and editor completion

- [x] [#50](https://github.com/cowgoesmeow/privfloe/pull/50) Read `floe.config.fl` statically with `defineConfig`. Prefer it over an adjacent `floe.jsonc` and warn when JSONC is ignored. TypeScript configuration remains deferred.
- [x] [#50](https://github.com/cowgoesmeow/privfloe/pull/50) Validate unsaved config buffers, complete fields and runtime names, and support hover and definition lookup. Keep the special file out of application imports and output.
- [x] [#49](https://github.com/cowgoesmeow/privfloe/pull/49) Restore keyword, module and attribute completion. Verified the Neovim/Blink menu on incomplete keywords, local paths, dependencies, standard modules and JSX attributes.
- [x] Create native or JSONC configuration with `floe config init`, validate inheritance with `floe config validate` and inspect resolved environments with `floe config show`.

## Follow-on tasks — execution inside a module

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
