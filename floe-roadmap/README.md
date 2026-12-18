# Floe roadmap

[Task list](TASKS.md) · [Previous plans](https://github.com/cowgoesmeow/privfloe/tree/v0.7.0-privfloe.1/floe-roadmap)

## 0.8.0-privfloe.1 — incremental TypeScript adoption

Migrate one module without breaking its callers. Capture the TypeScript API first, preview the conversion, then check the generated declarations and run the same consumer tests against the packed library. Ship interop helpers only when requested, through a separate package export. All new commands below and in the task list are proposals.

### Generated tests across environments

Borrow [Lisette's test-file convention](https://lisette.run/docs/tests/) and [native runner delegation](https://github.com/ivov/lisette/blob/main/crates/cli/src/handlers/test/mod.rs), not Go's package-wide visibility. In Floe a file is a module. Keep inline `test` blocks for private functions. Allow `src/math.test.fl` beside a module and `tests/math.test.fl` for public integration tests. Both use normal imports and the existing `test` syntax. Never export private bindings to make a test work.

`floe check` and the editor check test files. Pathless `floe test` discovers them in the package source and `tests/` once, respecting package boundaries. Explicit paths narrow discovery. Exclude test files and inline blocks from production JS, declarations, maps and package exports. Diagnose production imports of test-only modules.

**Resolve the environment first, then select the runner.** Use the same names, file rules, API checks and export conditions as `floe env`. A runner cannot grant additional APIs. A Node package manager does not imply Node execution.

| Runtime profile | Execution |
|---|---|
| Unconfigured or `es` | Keep Bun as the default host. Allow Node for portable ES tests without widening the checked API. |
| `node` | Emit `node:test` registrations and run `node --test`. No Bun dependency, including on Windows. |
| `bun` | Emit `bun:test` registrations and run `bun test`. |
| `browser` | Load the generated ESM in a real browser page through the project's browser harness. |
| `worker` | Load the same suite format in a dedicated worker through the harness, not on the page or in a Node process. |

Compile each suite into an isolated test graph with a runner-neutral registration function. Keep inline callbacks in their module's lexical scope. A thin entry file registers names and callbacks with the chosen runner. Keep assertion values and `.fl` source locations, including async failures. No test framework imports in application code.

By default run every applicable suite/environment pair, including shared suites in each matching environment. `floe test --environment server` selects a configured name, not a way to override file eligibility. Report the environment and host separately. Fail clearly if a required host is missing, a selected suite never runs or a harness loses its worker. Never silently substitute Bun.

For example, with `server: node` and `client: browser`, a shared suite runs twice. In a split CI setup:

```sh
floe test --environment server
floe test --environment client --emit-only
```

The second command generates files, **not** a passing test result. Write inspectable entries and a manifest under `.floe/tests/<environment>/`, preserving source-relative paths. List the suite ID, source, entry and selected cases so a project harness can import the entries, await each callback and fail on missing results. Provide a working browser and worker harness example. A normal run uses temporary output. Keep generated files out of watch inputs and `dist`; replace only owned files after successful generation.

### Performance targets

Compare optimized binaries on the same host against a fresh 0.7 run using the [recorded workloads](BASELINE.md). These are targets, not measured 0.8 results. Report misses separately from release budget failures.

| Workload | Recorded 0.7 | 0.8 target |
|---|---:|---:|
| Repeat 50-file build, median | 21.46 ms | ≤ 19 ms |
| First 50-file build | 44.84 ms (one observation) | ≤ 40 ms |
| Warm edit p95 | 30.44 ms | ≤ 21 ms |
| Editor burst, median peak RSS | 60.8 MiB | ≤ 58 MiB |

Use multiple fresh output directories for first-build comparisons. Recheck 50-file test throughput and peak memory after native runner integration; keep the existing release budgets and report any cost of running additional environments separately.

Use mise for CLI installation. Build Linux x64 locally and Linux ARM64 and Windows x64 through Kiri. The one-time macOS archives remain on `0.4.0-privfloe.2`.

## How a change ships

1. Branch one task from the draft release branch. Include a regression case or a reproducible acceptance check.
2. Have a separate reviewer inspect the proposed change, affected callers and tests. Resolve findings and re-review changed work. Run focused local checks before merging the reviewed head into the release branch.
3. Keep the task list current. For the integrated candidate, verify examples, editor behavior, docs and `bun run dist:matrix` locally. Keep hosted CI off.
4. Report results and remaining risks. Wait for explicit approval before merging the draft to `dev`, promoting to `main`, tagging or publishing.
