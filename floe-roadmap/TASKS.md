# Phase 9 tasks — Developer experience and ecosystem integration

**40 · Adoption and release gate is in [PR #12](https://github.com/cowgoesmeow/privfloe/pull/12).** Next: review the candidate before deciding on [draft release #3](https://github.com/cowgoesmeow/privfloe/pull/3). [Roadmap](README.md) · [Previous tasks](STABILIZATION.md)

Each section is one PR against `dev`. Commands are proposed interfaces. Check items only after local verification; record the PR, revision, checks and any limitations under the section. Keep the existing [release checks](04-verification.md) green. Do not enable hosted CI.

## 31 React 19 scaffolding

**P0 · First PR · No prerequisites.** [Scaffolding](../crates/floe-cli/src/scaffold.rs) delegates to the official framework generators.

- [x] Define `floe init my-app --template react` and `--template tanstack`. Preserve `floe init [path]` with a documented, working default. Cover help, unknown templates and paths containing spaces.
- [x] Verify and pin compatible official Vite React TypeScript and TanStack Start generator versions and noninteractive flags. Invoke through Bun. Respect the requested directory, propagate failures and never run an install in an unrelated parent.
- [x] Add `floe add react` and `floe add tanstack` for existing projects using the same integration steps. Detect incompatible layouts before writing. Support `--dry-run` without writes or installs; a repeat run must not duplicate imports, dependencies, plugins or scripts.
- [x] Configure React 19, automatic JSX, strict TypeScript and the [Floe Vite plugin](../integrations/vite-plugin). Preserve existing plugins, aliases, routes and user components. Resolve matching fork packages without fetching upstream alpha versions.
- [x] Render a typed `.fl` component with a prop from a TSX entry or route. Include a working state update. Provide format, check, dev and production build commands. Do not overwrite an existing `src/main.fl`.
- [x] Add deterministic CLI regression tests for existing files, config conflicts, missing Bun, failed generator, dry run and rerun. Keep network-dependent generator smoke tests separate from unit tests.
- [x] From a clean directory, exercise both generators and both existing-app paths. Run Floe fmt/check/build, strict TypeScript and the framework production build. Verify the page, interaction and hot edit in a browser; check TanStack SSR and hydration. Confirm an invalid prop reports a useful diagnostic and recovery works.
- [x] Update CLI help, [CLI reference](../docs/site/src/content/docs/docs/reference/cli.md) and [LLM reference](../docs/llms.txt). Record tested generator versions and exact replay commands.

**Exit:** a fresh user can reach a working React page without hand-editing generated files. No unrelated bundler generators or workspace resolver rewrite in this PR.

**Verified at `887134f7`** · [PR #2 → dev](https://github.com/cowgoesmeow/privfloe/pull/2). Bun 1.4.5, `create-vite@9.4.1`, `@tanstack/cli@0.72.16`, React 19.3.1, Vite 8.4.4. CLI, foreign calls, project-state LSP, Clippy, formatting and three example apps passed. Replay from the repository root with an empty destination:

```sh
bun install --frozen-lockfile
cargo build --locked -p floe
export PATH="${CARGO_TARGET_DIR:-$PWD/target}/debug:$PATH"
cargo test --locked -p floe --bin floe --test scaffold
cargo test --locked -p floe --test build_interop foreign::
python3 -m pytest tests/lsp/test_project_state.py --floe-bin="$(command -v floe)"
apps=$(mktemp -d)
bun scripts/verify-react.ts "$apps"
```

The networked script checks both new and existing starters, strict TS, production builds and TS2322 recovery. In each output directory run `bun run dev`. Open the printed URL, click **Floe count: 0** and expect **1**. Change the label text in `src/FloeCounter.fl`, save, then undo. All four pages updated automatically; the counter reset on hot edits. Both Start responses included the button before hydration (check with `curl -fsS http://localhost:3000/`). Existing apps must retain the supported starter layout described in the CLI reference.

## 32 Project and workspace templates

**P0 · Reuse 31’s file planning and conflict handling.**

- [x] Support `floe init my-project`, `--template library` and `--workspace` with standalone, library, React and TanStack Start. Document the default and migration from 31. Validate membership before generation and leave installation to the workspace root.
- [x] Generate a valid sample, package scripts, TS configuration, ignore rules and matching ESM/type exports. Preserve user settings on rerun.
- [x] Generate `integration.md` for the selected layout: dependency declaration, `workspace:*` imports, trusted vs fallible calls, Floe and TS consumers, exported functions/types, build order, dev/test/production commands and resolution troubleshooting.
- [x] Replay the generated instructions outside the repo. Install, build, type-check a positive and negative consumer, and execute on Bun and Node. Use compiled sibling exports until 33 is verified.

**Verified at `ce4561eb`** · [PR #4 → dev](https://github.com/cowgoesmeow/privfloe/pull/4). Standalone is the default; use `--template react` for the previous default. Generated names use `@local/` because bare `domain` resolves to a Node built-in. Workspace consumers use compiled exports, not unbuilt sibling sources.

With the local CLI on PATH (see 31), run `bun scripts/verify-templates.ts`. This replays the generated commands in a temporary directory, checks strict TS success and TS2345 recovery, installs a packed library after removing the producer, and runs TS and Floe consumers with Bun 1.4.5 and Node 22.23.5. CLI tests, Clippy, formatting, watch startup, three example apps and the four React paths passed.

## 33 Source-first workspace resolution

**P0 · Start with the workspace generated by 32.**

- [x] Resolve unbuilt `.fl`, `.ts` and `.tsx` siblings through Bun links, aliases, conditional exports, subpaths and transitive dependencies. Preserve native Floe identities and ABI across packages.
- [x] Check resolution from nested directories. Diagnose missing exports, cycles and ambiguous roots with file locations. Invalidate edits, deletions and config changes.
- [x] Compare CLI, editor and plugin results with clean builds. Test a mixed three-package graph without `dist`. Pack the result and run it without producer sources. Update generated instructions.

**Verified at `dce111d2`** · [PR #5 → dev](https://github.com/cowgoesmeow/privfloe/pull/5). With the local CLI on PATH and integration packages built, run `bun scripts/verify-templates.ts` and `bun integrations/vite-plugin/workspace-smoke.ts`. They cover clean linked sources, ABI, invalidation, HMR, production output and packed consumers without producer sources. Editor regressions: `tests/lsp/test_project_state.py`. Plain Node and tsc still consume built exports.

Merged [PR #5](https://github.com/cowgoesmeow/privfloe/pull/5) into `dev` at `60b21fe1`. Review fixes cover cold watch recovery and packed Vite imports without a global CLI.

## 34 Type-checking and interop

**P0 · Use the graph from 33 and independent strict TypeScript consumers.**

- [x] Pair positive and negative cases for generic constraints/defaults, overloads, contextual callbacks, optional and readonly fields, nullability, conditional types, discriminated unions and JSX props, refs, children and events.
- [x] Exercise React 19, TanStack Router/Query/Form/Start, Drizzle, Kysely, Zod, Valibot, Hono, Elysia, Zustand, Effect, AI SDK and Bun APIs. Distinguish direct support from adapter-only cases. Keep fixtures offline and credential-free.
- [x] Assert diagnostic codes and spans, inferred results, exported declarations and runtime values. Reject unsupported projections explicitly instead of silently widening to `any` or `unknown`. Add LSP regressions for checker changes.

[PR #6](https://github.com/cowgoesmeow/privfloe/pull/6) · `035bd194`. Verified with `bun run verify:packages`, 44 core tests, 63 CLI interop tests, 4 TypeScript comparison cases, 19 editor tests, all three example builds and the guide adapter in a temporary project. Formatting, production Clippy and the portable core check passed.

Direct: linked TypeScript language cases, React 19 JSX and common events, Bun `stringWidth`. Typed adapters: TanStack Router, Query, Form and Start (isomorphic calls only), Drizzle, Kysely, Zod, Valibot, Hono, Elysia, Zustand, Effect, AI SDK and element-specific React events. JSX spreads and local bindings may use compatibility checks. No external services or credentials required.

Merged [PR #6](https://github.com/cowgoesmeow/privfloe/pull/6) into `dev` at `db83b918`.

## 35 Build tool integrations

**P0 · Extend 31’s generators; reuse existing integrations.**

- [x] Support `floe add` for Bun runtime/build, Vite, tsdown, Bunup and esbuild. Check whether compatible Rolldown hooks can be shared. Preserve existing config and support combined setups, dry runs and repeated installation.
- [x] Test real dev and production paths, maps, diagnostics, dependency tracking, tree-shaking and typed library exports. Run installed packs outside the checkout. Avoid duplicate compilation and avoid bundling a compiler into deployed applications.

[PR #7 → dev](https://github.com/cowgoesmeow/privfloe/pull/7) · merged at `8ac645a2`. [CLI usage](../docs/site/src/content/docs/docs/reference/cli.md#build-tools). tsdown shares Rolldown hooks; Bunup shares the native Bun plugin. Vite retains its HMR and linked-package resolution. Existing configs need static `defineConfig` objects. Bunup watches the entry directory. For typed libraries, bundle Floe’s prebuilt ESM and ship its declarations.

Verified `bun run verify:tools` with both debug and installed release CLIs, six Linux tarballs, Vite workspace HMR, tsdown and Bunup watch rebuilds, strict installed consumers, 89 Rust tests, core and plugin checks, templates and example builds. Each generated source build compiled each module once and kept the compiler out of the bundle.

## 36 Watch and incremental builds

**P0 · Cover 33’s workspace graph and 35’s plugin paths.**

- [x] Support `floe watch src --emit js --out-dir dist` and `floe check src --watch` alongside TypeScript watch. Check-only mode writes no build artifacts.
- [x] Rebuild on sibling, declaration, config and lockfile changes. Keep last-good output on errors, prune deleted artifacts after success and update source maps and HMR.
- [x] Compare edited output and diagnostics to clean builds, including failure and recovery. Replay the [mixed graph profile](04-verification.md#performance-and-robustness) and investigate regressions.

[PR #8 merged into dev](https://github.com/cowgoesmeow/privfloe/pull/8) · `f04e5185`. CLI watch rechecks the requested scope on disk changes and publishes only changed or missing artifacts. Check watch bypasses the disk cache. Verified 100 focused Rust tests, Clippy, formatting, three examples, `bun run verify:tools` and Vite HMR. With the built CLI on PATH, run `node integrations/vite-plugin/dependencies-smoke.ts` for declaration, metadata, map and error recovery checks.

20 rounds on the same host, Linux ci, vs `8ac645a2`: warm query p50/p95 37.76/50.55 → 13.86/14.21 ms. The workspace resolver had replaced every snapshot; unchanged graphs now update the same query root. These are compiler times, not end-to-end watch latency. Cold 196/220 ms, export 190/237, delete 178/201, TS 192/214, config 191/202, lock 190/206. Peak 163,480 KiB including clean oracle. All clean comparisons matched.

## 37 Editor experience

**P1 · Use the same graph as the CLI.**

- [x] Exercise cross-language definitions, workspace auto-imports, contextual completion, generic signatures, TS documentation hovers, JSX attributes, references and safe rename.
- [x] Verify diagnostic parity, Unicode ranges, unsaved edits, recovery and comment-preserving format-on-save in LSP fixtures and an editor smoke test.

[PR #9 merged into dev](https://github.com/cowgoesmeow/privfloe/pull/9) · `dab7a8e3`. Verified 378 LSP cases, 282 focused Rust tests including the linked TypeScript oracle, strict Clippy, formatting and three example builds. Replay with the built CLI on PATH: `nvim --headless -u NONE -i NONE -l scripts/verify-editor.lua`. Auto-imports enumerate concrete package exports, not wildcard subpaths. Rename follows open Floe buffers and refuses possible capture or changes to foreign exports.

## 38 Project defaults and doctor

**P1 · No mandatory configuration file.**

- [x] Resolve no-argument build, check, watch and test from package boundaries. Define precedence for CLI flags, optional `package.json` Floe settings (`source`, `outDir`, `emit`), tsconfig and defaults.
- [x] Implement read-only `floe doctor` reporting version, roots, workspace membership, resolution failures, conflicting settings and missing integrations. Verify nested and misconfigured projects.

[PR #10 merged into dev](https://github.com/cowgoesmeow/privfloe/pull/10) · `293e966d`. Verified 128 focused Rust tests, strict Clippy, formatting and three example builds. Replayed `floe doctor` and pathless commands in fresh standalone and nested workspace projects; a non-member failed without writes. Explicit inputs remain cwd-relative, `tsc` output is independent, and watch selects its scope and output settings at startup.

## 39 Optional formatting and lint integration

**P2 · May defer without blocking release.**

- [x] Offer composable scripts for `floe fmt`, `floe check`, Oxfmt and Oxlint. Keep Floe sources with Floe tools and TS/JS with the external tools. Exclude generated output.
- [x] Test existing ignore rules, absent optional tools and repeated setup. No custom parser plugins required.

[PR #11 merged into dev](https://github.com/cowgoesmeow/privfloe/pull/11) · `fd19706d`. Verified 38 focused Rust tests, strict Clippy, formatting and three example builds. Replayed setup without either tool, then ran Oxfmt 0.83.0 and Oxlint 1.98.0 against native ignores, generated files, linked dependencies and a deliberate lint error. Update script exclusions if `floe.outDir` changes.

## 40 Adoption and release gate

**P0 · Requires 31–36. Record any deferred P1/P2 work.**

- [x] Standalone Bun app: fresh install, run, test, build and deploy without repository tooling.
- [x] TanStack Start: React 19 routing, SSR, hydration, HMR, foreign types and production build.
- [x] Bun monorepo: source-first peer imports, incremental edits, typed exports, packed consumers and independent runtime execution.
- [x] Replay generated docs without manual fixes. Verify matched versions, notices, reproducible checksums, rollback and migration notes. Record failures as regression fixtures. Request separate approval before promoting `dev` to `main` or publishing.

[PR #12 → dev](https://github.com/cowgoesmeow/privfloe/pull/12) · `4e2796d4` · `0.3.0-privfloe.1`. No P1/P2 tasks deferred. Promotion and publication require separate approval.

On Linux x64 glibc with Rust 1.100.1, Bun 1.4.5 and Node 22.23.5, run `bun install --frozen-lockfile` then `bun run verify:adoption`. The networked gate checks six matched packs, licenses and notices, compares SHA-256 manifests across two packaging runs on the same host, then runs the template and React checks with the installed CLI. Standalone deployment with empty PATH, workspace peer edits and recovery, packed consumers and HTTP rollback passed on the supported runtimes. Formatting, strict Clippy, 28 focused Rust tests and three example builds passed.

Follow the printed command to open the fresh TanStack project with the packed CLI. Verify the raw response for `/` includes **Floe count: 0**, a missing route returns 404, and clicking after hydration changes the counter to 1. Edit and restore the button text in `src/FloeCounter.fl`. React 19.3.1, Start 1.170.1 and Vite 8.4.4 updated both times without navigation (unchanged `performance.timeOrigin`); component state reset. Production SSR and strict consumer type rejection/recovery passed.

Rollback check: built an exported numeric function with the installed 0.2 CLI, the 0.3 candidate and 0.2 again in fresh directories using the same frozen consumer lockfile. Both runtimes returned 42 each time and the restored JavaScript matched the original byte for byte. See [migration](../CHANGELOG.md#migration).
