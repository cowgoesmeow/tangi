**Current roadmap: [Phase 11 — Conditional expressions and runtime environments](11-runtime-environments.md)** · Tasks 53–63 for `.5`, followed by execution contexts in tasks 64–72.

[Completed Phase 10 — One TypeScript semantic service (tasks 41–52)](10-semantic-interop.md)

# Phase 9 — Floe in TypeScript projects

**Release:** `0.3.0-privfloe.1` · [Completed tasks and verification](TASKS.md) · [Migration and rollback](../CHANGELOG.md). The commands below describe the original goals; see the [CLI reference](../docs/site/src/content/docs/docs/reference/cli.md) for current usage.

A developer should be able to add one Floe module to an existing Bun application, import a sibling workspace package, get accurate editor feedback, and ship ordinary ESM and declarations. The consumer should not need Floe installed. No new language syntax is required for this phase.

## Starting point

The private [0.2 release](../CHANGELOG.md#migration) checks foreign types with embedded TSRS and builds deployable ESM. The [workspace replay](../scripts/verify-templates.ts) checks linked Floe and TypeScript sources before build, then runs the packed exports without producer sources. `floe watch` rebuilds TypeScript rather than the deployable JS target.

## Delivery order

| PR | Priority | Outcome |
|---|---|---|
| 31 | P0 | Start or adopt a React 19 app using Vite or TanStack Start. |
| 32 | P0 | Generate standalone apps, libraries and Bun workspace packages with project-specific `integration.md` instructions. |
| 33 | P0 | Resolve sibling TypeScript and Floe sources without prebuilding packages. |
| 34 | P0 | Check foreign calls and exported types against independent TypeScript consumers. |
| 35 | P0 | Configure Bun runtime and build, Vite, tsdown, Bunup and esbuild from one CLI. |
| 36 | P0 | Keep diagnostics, HMR and ESM output current across workspace edits. |
| 37 | P1 | Make editor navigation and diagnostics agree with the CLI. |
| 38 | P1 | Infer project defaults and explain resolution with `floe doctor`. |
| 39 | P2 | Coordinate optional Oxfmt and Oxlint scripts without processing generated files. |
| 40 | P0 | Verify three fresh installations, packaging and rollback outside this repository. |

## Design decisions

- **Delegate framework setup.** Official generators own framework boilerplate and routing. Floe owns the plugin, a working component, type resolution and scripts. Reuse the same integration steps for new and existing projects.
- **Make edits predictable.** Show planned changes with `--dry-run`. Preserve user files, fail explicitly on conflicting configuration and make repeat runs safe. Use Bun for dependency management. Never silently substitute upstream alpha packages for local fork packs.
- **Keep one compiler path.** Share resolution, diagnostics, dependency tracking and maps across CLI, plugins and editor. Preserve native semantics between Floe modules. Keep foreign type queries in TSRS and use official TypeScript independently to catch incorrect output.
- **Separate development from distribution.** Source-first resolution is a development convenience, not permission to leak source paths into published ESM or types. Verify consumers after deleting the producer.
- **Avoid new mandatory config.** Prefer `package.json`, `tsconfig.json` and existing workspace metadata. Reuse Rolldown-compatible hooks where verified rather than cloning bundler implementations.

## Release policy

One PR per numbered task, based on `dev`. Run focused local checks before each PR; keep hosted CI disabled. P0 items block the candidate. Record any deferred P1/P2 items explicitly. Promote to `main` only after Task 40 and a separate release decision. Publishing is separate.

## After Phase 9

Consider `floe run src/main.fl`, `floe test --watch` and `floe test --filter`, and opt-in adapters such as `floe add drizzle` or `floe add hono` only where direct interop has a demonstrated gap. Native lint rules and custom Oxfmt/Oxlint plugins are not release requirements.

## References

[Completed stabilization work, Tasks 01–30](STABILIZATION.md) · [Architecture](01-architecture.md) · [TSRS experiments](02-tsrs-experiments.md) · [Checker decision](../experiments/tsrs-interop/results/ADR-001.md) · [Verification and release gates](04-verification.md) · [Current CLI](../docs/site/src/content/docs/docs/reference/cli.md)
