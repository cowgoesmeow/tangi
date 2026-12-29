---
title: CLI Reference
---

The Tangi compiler is a single binary called `tangi`.

## Neovim

`tangi install-neovim` installs or updates the bundled plugin and native parser offline. Close Neovim before upgrading. `tangi install-neovim --check` verifies the installed package without changing it. `tangi uninstall-neovim` removes only an intact, managed package.

`tangi navigate <definition|references|generated> <file> <row> <column>` returns JSON for editor integrations. Rows start at one; columns count UTF-8 bytes from zero. Save and build the project first. Use only in trusted projects: Node loads the project’s TypeScript installation.

## Local Linux packages

On Linux x64 (glibc), run `bun install --frozen-lockfile` and `bun run dist:verify` from the repository. This builds the locked release binary and tests the tarballs without publishing. Copy `dist/linux-x64/` to the consuming machine, check `sha256sum -c SHA256SUMS` inside that directory, then install the exact CLI tarball with Bun:

```bash
bun add -d ./linux-x64/cli-0.39.2.tgz
bunx --no-install tangi --version
```

The Tangi version in this checkout is `0.39.2`. Keep `@tangilang/*` import names, but install all local tarballs from the same build. Keep the previous verified archive set and lockfile together for rollback; switch back to the previous built application before rebuilding.

The CLI tarball contains a standalone executable, Tangi's license and third-party notices. No Rust toolchain is required to run it. For local plugins install the matching core and plugin tarballs together; use a Bun `overrides` entry for `@tangilang/core` pointing at the local core tarball to avoid registry resolution. Commit the consumer lockfile. These are local artifacts, not a public release.

## Standalone release archives

On Linux x64, install the pinned Rust and Bun toolchains, Kiri, GNU tar,
zip and unzip. Start Kiri, run `bun install --frozen-lockfile`, then
`bun run dist:matrix`. This builds locally without publishing. The first
run downloads the builder image and Rust targets. Kiri caches them and the
cross-build output under `target/kiri` and in its image store.

`dist/release/` contains `SHA256SUMS`, `tangi-vscode-<release>.vsix` and these standalone CLI archives:

| Platform | Archive | Local verification |
|---|---|---|
| Linux x64 (glibc) | `tangi-linux-x64.tar.gz` | Native distribution tests |
| Linux ARM64 (glibc) | `tangi-linux-arm64.tar.gz` | QEMU |
| Windows x64 | `tangi-windows-x64.zip` | Wine |

Verify the archive against `SHA256SUMS`, extract it, and put `tangi`
(`tangi.exe` on Windows) on `PATH`. Test filesystem watching and editor
integration on the target machine before relying on them.

The VSIX is platform-independent and contains no compiler. Install and upgrade it
using the [editor guide](./vscode/). The local release gate requires exactly the three
CLI archives, the versioned VSIX and `SHA256SUMS`; unexpected or stale files fail
before upload. mise continues to install only the platform-specific CLI archive,
not the VSIX.

## Commands

### Package commands

```bash
tangi doctor
tangi check
tangi build
tangi watch
tangi check --watch
tangi test
```

Omit the path to use [package defaults](/docs/reference/configuration/#package-defaults). These commands work from a nested directory. Supply a path to select a file or directory relative to the working directory instead.

### Reusing a compiler

Start `tangi serve` in your project and leave it running. In another terminal in the same directory, type `export ` followed by the printed `TANGI_SERVICE=…` assignment. Run `tangi check src` or `tangi build src` normally. Treat the assignment like a password: share it only with trusted local clients, not in project files or logs.

The service listens on loopback and keeps one package warm. Each invocation rediscovers configuration and checks disk inputs before reusing parsed imports and TypeScript sessions. The CLI still publishes build output. Timings, watch, standard input and bundler sessions stay local. Stop with Ctrl-C or unset `TANGI_SERVICE` to use standalone compilation. A missing, busy or incompatible service falls back to local compilation.

Warm checks of unchanged Tangi-only graphs revisit dependency contents and import
selection without repeating declaration analysis. Shared dependencies are visited
once per graph; new preferred files, changed symlink targets and dependency cycles
still invalidate reuse.

### Phase timings

Use `tangi build --timings`, `tangi check --timings` or `tangi test --timings` for a single run. `--timings=json` writes a JSON line on stderr alongside any diagnostics, leaving stdout and the exit status unchanged. It includes `command`, `success`, `total_ms` (wall time) and `phases_ms`.

`parse` includes lowering, `resolve` includes dependency analysis and foreign queries, `check` measures semantic checking, `codegen` generates TypeScript, `emit` measures native declaration and JavaScript emission together, and `host` measures test execution. Skipped phases show zero. Nested work and parallel hosts overlap; the phases do not add up to wall time. Watch mode and persistent module sessions do not support timings.

### Mixed-app migration benchmark

From a checkout with `bun install --frozen-lockfile` completed, run:

```bash
TANGI=/absolute/path/to/tangi bun run bench:migration
```

`scripts/migration-benchmark.ts` creates a disposable local application without installing
packages or using the network. It measures a TypeScript baseline, two partial migrations,
and three Tangi modules consumed by a strict TypeScript application. Each successive stage
uses the real `tangi migrate` and compiler. Named import aliases, generic functions and
types, named discriminated unions, await and void-returning async functions are exercised.

Every stage checks declarations and the public API in both directions against the baseline,
runs strict TypeScript checks, and compares real Node runtime output, object identity,
promise rejection and suspension order. JSON output reports migration, Tangi build,
TypeScript, declaration/API, runtime and total wall times in milliseconds; these are local
observations, not performance thresholds. Setup and baseline snapshot creation contribute
to total time but not individual operation timings. The baseline uses no Tangi compilation.

Use `TANGI_MIGRATION_KEEP=1` to retain the application directory printed in the JSON report.
Failures always retain it for inspection. Requirements are Bun, Node.js, the checkout's
installed dependencies, and a compiler supporting the exercised migration forms.

### `tangi migrate`

```bash
tangi migrate src/users.ts --dry-run
tangi migrate src/users.ts
tangi migrate src --analyze
tangi migrate src --analyze --json
tangi migrate src --dry-run
tangi migrate src --interactive
```

Requires Node.js on `PATH` and TypeScript installed in the consuming package.
The standalone binary embeds the converter; no Tangi helper files or global npm installs are needed.
Migration parses a real TypeScript AST without executing the module. It supports a conservative
subset: structural aliases and data-property interfaces (including optional fields), explicitly typed
functions and async functions, constants, data objects, arrays and exhaustive returning conditionals.

The proposed Tangi module is type-checked without writing it, then declaration compatibility is
checked against the original using an in-memory replacement. Both checks must succeed, even for
`--dry-run`, which prints the proposal without writing files. Otherwise a new sibling `.tg` is
created exclusively; the original and any existing sibling (including symlinks) are never replaced.

Directories are discovered deterministically, skipping symlinks, hidden directories, `node_modules`,
`vendor`, `generated`, `__generated__`, `dist`, `build`, `target`, `coverage`, declarations and
`*.generated.ts`. Analysis reports dependency-first ordering, cycles and per-file readiness.
Use `--analyze --json` for a versioned machine-readable report on stdout: `schemaVersion`,
dependency-first `order`, `cycles`, per-file `ready` and `diagnostics`, plus `ready`/`total`
counts. It has the same validation and nonzero failure exit status as text analysis and never
writes candidates. `--json` requires `--analyze` and cannot be combined with preview or prompts.
Unsupported TypeScript diagnostics include a stable `migration/...` code, file, one-based
start/end line and column (end exclusive), syntax kind, actual source declaration evidence,
reason and manual migration guidance. Text output includes the same evidence and guidance.
Classes, enums, namespaces, conditional/mapped types and overload/ambient functions have
specific boundary advice; other unsupported syntax uses `migration/unsupported-typescript`.
Syntax errors use `migration/parse-error`, preserving TypeScript's message and offending source
range; they take priority over unsupported declarations. Missing annotation evidence is limited
to the affected declaration, not the entire module.
Only the first converter blocker per file is reported; fix it and rerun to discover later blockers.
Non-converter failures use `migration/validation` with a message and guidance, without inventing
source ranges or declaration evidence. Declarations (`.d.ts`) are not implementation candidates.
Directory previews assume each ready dependency will be converted. If a new `.tg` sibling
could redirect an import, pin the original `.ts` path where supported or convert in a separate source tree.
TypeScript module resolution, including the nearest `tsconfig.json`, resolves imports, re-exports,
dynamic imports, literal `require`, import-equals and import-type references for ordering.
Readiness requires the actual converter, Tangi check and declaration compatibility check to pass.
`--analyze` never writes; `--dry-run` prints validated candidates without writing or prompting,
even with `--interactive`. Interactive mode asks separately for each validated file; only `y` or
`yes` approves and EOF denies. Unsupported files do not prevent reporting other candidates.
Any failed candidate or cycle produces an unsuccessful exit; successful candidates may already
be created. Resolve reported constructs/ranges and rerun. Originals are always retained.

#### Upgrading 0.35 Tangi source

`tangi migrate --from-035 <path>` is the explicit one-time migration for existing
0.35 `.tg` files, not a TypeScript conversion. Preview with
`tangi migrate --from-035 --dry-run <path>`, then review the rewritten declarations
before formatting. It changes nominal records to `struct`, tagged sums and
single-variant wrappers to `enum`, structural `typealias` to `type`, and inherent
`for` blocks to `impl`. Trait implementations and `import { for Type }` are unchanged.

#### Imports

Named imports, including `import { read as load } from "./service"` and named type imports,
retain their specifier and local alias. Dependencies remain the original TypeScript modules;
migrating a dependency does not silently redirect its consumers. Default, namespace, side-effect
and attributed imports require manual review.
An import that could resolve to an existing Tangi sibling or directory index is rejected rather
than silently changing implementations; use an explicit TypeScript extension. Migration compares
runtime import emission under the nearest `tsconfig.json`, including `verbatimModuleSyntax`.
Conversions that would change module evaluation or runtime value/type bindings are rejected,
including an inline type-only import that TypeScript retains as an empty side-effect import.

Local unaliased type-only export lists, such as `type Data = { value: string }; export type { Data };`,
are folded into exported structural declarations. Export aliases, re-exports and lists containing
runtime exports still require a TypeScript facade or manual migration.

#### Optional data and module initializers

Optional data fields retain omission semantics through private structural helpers and `Partial`;
they are not converted into required Option fields, and missing keys are not filled with defaults.
Generic optional shapes and mixed required/optional records can preserve their public contracts.
Readonly fields, methods and optional fields explicitly containing null or undefined require manual
migration. Current utility-type checking can also reject optional-field reads and fresh optional
record construction; no candidate is written unless Tangi checking and declaration comparison pass.
Empty object literals require a reviewed named record construction, rather than becoming empty blocks.

Module initializer calls and function references are supported when local dependencies can be ordered
for Tangi checking without moving constant initializers. Named functions remain hoisted JavaScript
function declarations; initializer expression order and multi-declaration order are preserved.
Mutually recursive functions, forward/self constant dependencies and top-level await initializers
are rejected with source ranges. Direct standard-library `Math` members supported by Tangi retain
their JavaScript calls; local or ambient overrides and other global runtime APIs require review.
Foreign or indirect initializer calls, including calls reached through local helper functions,
require manual migration: a generated foreign-call guard could otherwise catch an exception
that originally aborted module evaluation, even when the initializer result is private.

The isolated `experiments/date-fns` fixture migrates the complete date-fns 3.6.0 `constants` public
subpath automatically and checks the published API bidirectionally, a TypeScript consumer, every
runtime export and initializer call parity. It does not claim migration of the entire package.

#### Guard clauses

The migrator converts a returning `if` immediately followed by a fallback `return`
at the end of a function into one conditional. For example, `if (s === null) return "missing"; return s;`
becomes an exhaustive match for `s: string | null`. Only the selected branch runs.
If the guard can fall through, make both outcomes explicit or keep the effectful code
in a named TypeScript helper. Use `--dry-run` to review the conversion.

#### Async functions

Explicit `Promise<T>` returns support await in expressions, local constants and standalone
statements before the final return. `Promise<void>` functions can end in `return;`.
Promise rejection propagates unchanged. Keep nullable matches with awaiting branches and
multi-statement conditional branches containing `await` in TypeScript. Rewriting them
could change when the returned promise settles.

#### Generic functions and types

Unconstrained parameters on functions, aliases and interfaces and explicit call arguments are
supported: `function identity<T>(value: T): T { return value; }` and `identity<string>(value)`.
Constraints, default type arguments and variance modifiers require manual review.
Normal nested applications are supported. A structural node/depth budget rejects pathological
nested or branching expansion with a complexity diagnostic; it never replaces checking with an
unknown type or silently accepts an unchecked payload.

#### Discriminated unions

Inline records and named variants, including generic applications such as `Ready<T> | Waiting`,
are supported when every arm has a common required string-literal property with a distinct value.
The original tag names and payload shapes are retained; ambiguous tags are rejected.

Unsupported syntax and lossy conversions fail with source ranges, not partial output. Mutation,
casts, optional/default/rest parameters and identity equality on objects require manual migration.
Preserve the declared absence contract: `T | null` remains nullable,
`T | undefined` maps to `Option<T>` and both states require `Option<T | null>`.
Explicit `===`/`!==` checks can become Tangi matches only when values and effects
remain unchanged. Do not silently widen inputs or collapse null to absence;
unsupported conversions require manual migration and declaration comparison.
Bindings that collide with Tangi builtins also require manual migration.
Review the preview and run the same consumer tests before switching callers to the migrated module.
While both files exist, use an explicit import such as `import { lookup } from "./users.tg"` in the consumer. An extensionless import is ambiguous for deployment. Test the original and the replacement separately: a single JavaScript build cannot emit both to `users.js`.


### `tangi doctor`

Print the CLI version, selected roots and output format, TypeScript config, and Bun workspace membership. Check the same sources and imports as `tangi check` without writing a disk cache, building, installing packages or modifying configuration. Invalid settings and failed checks return a nonzero exit status. Missing optional build integrations are advisory.

Run `tangi doctor --package` **after building** a typed ESM library. This separate check packs the nearest package with `bun pm pack --ignore-scripts`, extracts it with `tar` outside the workspace and checks the published root and subpaths. It requires Node 22+ and TypeScript installed in the project. It does not publish, install dependencies, run lifecycle hooks or execute the library.

The temporary consumer uses Node's ESM resolver and a strict NodeNext TypeScript check. Only installed runtime, optional and peer dependencies are linked, not development dependencies. Missing files, unresolved declaration references, broken literal imports and stale helper mappings fail the check. It checks the files already on disk, not whether they match your latest source. Computed imports and runtime behavior still need consumer tests.

### `tangi config helpers`

`tangi config helpers --dry-run` previews opt-in JS helper setup; omit `--dry-run`
to enable `tangi.emitHelpers` and add a separate `./helpers` export to an existing
ESM package API. See [generated interop helpers](/docs/reference/configuration/#generated-interop-helpers).
Doctor warns about stale helper mappings; build and watch never edit package.json.

### `tangi build`

Compile `.tg` files to TypeScript.

```bash
# Compile a single file
tangi build src/main.tg

# Compile a directory
tangi build src/

# Specify output directory
tangi build src/ --out-dir dist/
```

The default `--emit ts` writes checked `.ts` or `.tsx` for bundlers through the
Oxc target, with an inline source map back to `.tg` and `.d.tg.ts` declarations.
Generated bodies do not use `@ts-nocheck`.

`tangi build` checks all input files before writing TypeScript or declarations. If compilation fails, it exits non-zero and leaves any previous build untouched. Check the exit status before using existing output.

Repeated builds still check Tangi sources and resolve imports before publishing.
For closed local graphs, including reachable TypeScript implementation peers in
JavaScript builds, unchanged declarations, JavaScript and source maps can be reused.
Changes to transitive peers, module resolution or owned output invalidate reuse.
Projects with `tsconfig.json`, installed TypeScript standard libraries, ambient
types or environment configurations use fresh emission instead.
`.tangi/cache` is disposable; do not delete the output
ownership manifest to clear the cache.

Output publication is serialized. Windows retains a reserved
`.tangi-output.lock.swp` file in the output directory; do not remove it while builds
or watchers are running. Its editor-swap suffix excludes it from Bun/npm package
archives. Unix locks the output directory without a sidecar.
If a process stops during publication,
the next publisher restores the previous owned files before retrying, or finishes
cleanup if the ownership manifest was already committed. Keep `.tangi-publish-*`
directories until recovery completes: they contain last-good backups, not cache.
Recovery refuses conflicting manual edits rather than overwriting them. This is
process-interruption recovery, not a power-loss durability guarantee; readers
should wait for a successful build before consuming a multi-file output tree.

`--emit-stdout` and `tangi build -` print no TypeScript on failure. Bun, Vite and esbuild use `tangi build --module-json <file>` for one checked module with an inline source map and its Tangi dependencies. This mode writes no build files. Run `tangi build` separately for declarations.

#### Checked Oxc target

Oxc is the only TypeScript/TSX target and is used by default. Explicit
`--backend oxc` remains accepted; `--backend legacy` is not supported.
Unsupported lowering reports a diagnostic rather than falling back to another
emitter.

Native Tangi checking defines the public export surface. Embedded TSRS checks the
generated TypeScript and emits the authoritative declarations; Oxc isolated
declarations are not used. No external `tsrs` or `tsgo` executable is needed.
Give exported functions explicit return types. Use official `tsc --strict` for an
independent check; use a bundler that composes input source maps when lowering
TypeScript to JavaScript.

#### Prebuilt JavaScript

```bash
tangi build src/ --emit js --out-dir dist/
```

For `src/math.tg`, publish `dist/math.js`, `math.js.map` and `math.d.ts`.
Nested paths stay intact: `src/lib/math.tg` becomes `dist/lib/math.js`.
For both `build` and `watch`, JavaScript output is relative to the selected source
directory (the parent for a single file). TypeScript still mirrors the project tree.

Use `--root-dir` to override the directory stripped from either output format.
It must contain the selected input and every local module emitted with it.
For example, `tangi build src --emit js --out-dir dist --root-dir .` keeps the
previous `dist/src/math.js` layout and allows imports from a sibling `shared/`
directory. Relative flags use the working directory with an explicit input,
or the package root when the input is omitted.

Use an ESM package (`"type": "module"`). Relative imports name `.js` files,
including reachable local TypeScript dependencies. Package imports stay external.
The deployment build checks the generated and local TypeScript together. Consumers
need neither Tangi nor a TypeScript loader. Use a directory build to publish a package.

Relative CommonJS imports such as `import trusted { compute } from "../native/index.cjs"`
keep their `.cjs` runtime path. Deployment copies the loader and its paired
`index.d.cts` declaration unchanged, along with explicitly referenced relative
`.cjs` modules and their declarations. Static requests include `require` and
`module.require`, with quoted strings or substitution-free template literals.
Declaration imports such as `import type { Options } from "./options.cjs"` in a
`.d.cts` companion copy `options.d.cts` when present without requiring
`options.cjs`; nested declaration dependencies are included too.

These files must remain inside the project and `--root-dir`. Preserved relative
requests cannot traverse outside that root and then re-enter it: for example,
`../src/dep.cjs` from a root-level loader does not relocate safely when the root
is `src/`. Use `./dep.cjs` instead, or choose a root containing the entire request.
If `native/` is a sibling of `src/`, use
`tangi build src/ --root-dir . --emit js --out-dir dist`; the output keeps both
`dist/src/` and `dist/native/`. Watch observes the loader, nested modules and typed
companions. Missing relative `.cjs` fallbacks executed inside a caught `try` remain
optional; deferred function bodies, default parameters and instance field/accessor
initializers need their own catch. Static initializers and computed class keys
retain the class definition's enclosing catch.
Watch also notices when optional files appear or disappear. Symlinked loader
or declaration aliases are rejected; import the actual module path instead.
Bare package imports remain external.

The compiler never runs CommonJS loaders or discovers native binaries. Dynamic
`require` calls remain untouched; package any `.node` files and other runtime
assets yourself at the paths expected by the loader.

Keep `.tangi-manifest.json` in the output directory between builds. A successful
build removes obsolete files it owns in the rebuilt scope, not unrelated files.
The compiler refuses to overwrite untracked or manually edited output. If upgrading
from an older compiler, choose a fresh output directory or move old generated files
aside first. Generated expression source maps locate diagnostics in Tangi source.

Source maps and host stack rendering are separate. Maps reference original sources
relative to the output file, keeping nested modules with the same basename distinct
without embedding absolute build-machine paths. Across Windows drives, maps instead
use stable `tangi:///` identities with embedded source content. Inline maps supplied
by TypeScript peers retain their original source paths and content. Run published JavaScript with
`node --enable-source-maps` to display original `.tg` expression locations.
Browser DevTools can consume the emitted maps when source maps are enabled.
Standalone Bun (including 1.4.5) can still display generated JavaScript frames for
prebuilt or bundled JavaScript; emitting a map does not force the host to use it.
For original Tangi stack locations, use Node with `--enable-source-maps` and a bundler
that composes input maps (such as esbuild). When bundling generated TypeScript,
preserve its inline maps and enable output maps.

To inspect an actual Bun frame externally, retain the generated `.js.map` and
use Node's built-in source-map consumer. Copy the generated line and column from
the Bun stack (both are one-based):

```bash
node --input-type=module - dist/worker.js.map 3 15 <<'JS'
import { readFileSync } from "node:fs";
import { SourceMap } from "node:module";
const [file, line, column] = process.argv.slice(2);
const entry = new SourceMap(JSON.parse(readFileSync(file, "utf8")))
  .findEntry(Number(line) - 1, Number(column) - 1);
if (entry.originalSource === undefined) {
  throw new Error("No original mapping for that frame");
}
console.log(`${entry.originalSource}:${entry.originalLine + 1}:${entry.originalColumn + 1}`);
JS
```

For bundles, use the bundle's composed external map, not an individual module's
map. For example, esbuild's `--sourcemap` produces a linked external bundle map.
This remaps the location without depending on Bun's native stack renderer.

Repeated builds still check the source and report warnings. If every import
resolves directly to another Tangi file in the build, Tangi can reuse unchanged
output after verifying the compiler, inputs and generated files. JSX, configured
runtimes, ambient type packages and external imports can require fresh emission.
Deleting `.tangi/cache` forces fresh emission without losing output ownership.

### `tangi check`

Type-check files without generating output.

```bash
tangi check src/
tangi check src/main.tg
tangi check src/ --diagnostics-json
tangi check src/ --watch
```

`tangi check`, `tangi doctor`, `tangi build` and `tangi test` print compiler warnings to stderr even when there are no errors. Warnings alone do not fail the command.

Standalone checks reuse clean results for closed Tangi-only graphs after verifying
the current source, every dependency and the compiler/project context. Source or
dependency edits, missing inputs and damaged cache records trigger fresh checking;
warnings are always reported again. Ambient declarations and configured
environments continue to use fresh checks. Build and test caches do not replace
these validations or suppress diagnostics.
Freshness checks compare contents, not just timestamps or file sizes: a same-size
edit still invalidates reuse. Cache validation completes before a standalone
command reports success.

For type mismatches, compare the expected type with the type of the highlighted value. Check the argument, binding annotation or return type named in the message. Editors also display the compiler's help when a fix is available.

#### Preview and apply safe corrections

```bash
tangi check src/ --fix --dry-run
tangi check src/ --fix
```

Both commands show the exact replacements. Dry run writes neither source nor a
check cache. Fix corrects unique one-character spelling mistakes (including
swapping adjacent characters) in identifiers and record field accesses. It
removes redundant `?` on plain values and unquotes `"true"` or `"false"` when
the entire `if` or `else if` condition is that literal. It never interprets
arbitrary strings as booleans. Select the containing directory to discover
imports: exactly one selected Tangi file must export the missing value, including
callable re-exports. Tied spellings and competing imports
require an explicit choice. Every proposed file is rechecked; if any errors
remain, that file is left unchanged. The combined proposed sources are then
checked together, including during dry run: a new import cycle or new error
rejects the whole plan before any writes. Comments and unrelated text are
preserved. Changed snapshots, nonregular files and multiply linked files are
refused. Fix cannot be combined with watch; unresolved errors still fail.

Record field alternatives require a complete, explicitly declared Tangi record
without spreads. Structural and foreign projections may omit competing fields,
so they receive guidance rather than automatic replacements. Replacements must
be single ASCII identifier tokens; arbitrary foreign keys are never inserted as
member expressions. A correction that makes a call or annotation invalid is withheld.

Missing match diagnostics list the uncovered cases: supply a result for each
branch. Return mismatches show actual and expected types: fix the returned
expression, or deliberately change the declared API. For `Option`, handle
`Some(value)` and `None`; for `Result`, handle `Ok(value)` and `Err(error)`.
Do not discard absence or errors merely to satisfy the checker. These semantic
choices are never automated by `--fix`.

Editor quick fixes share these suggestions. Versioned
edits are used when supported by the client; older clients receive ordinary
workspace edits. Stale diagnostic requests are ignored. Each action must remove
its targeted diagnostic without introducing new errors; unrelated existing
errors do not hide useful actions. Manual guidance appears as disabled actions
only when the client supports them. Existing explicit actions to change a type
annotation or scaffold missing match branches remain opt-in editor choices.
Review generated branches and replace their `todo` bodies with real handling.
Incompatible Option/Result propagation offers guidance rather than a guessed edit.

With `--watch`, the process stays alive after errors. Editing a known Tangi source rechecks that module and its importers, including linked workspace dependencies. Changes to configuration, declarations or module resolution can require a full check. Watch writes neither build artifacts nor the on-disk check cache.

### Incremental watch compilation

Check and build watch reuse unaffected modules. A body-only edit to a top-level
function with annotated parameters and return type recompiles that module while
retaining its Tangi-only importers. Signature changes invalidate dependent modules
transitively. Inferred declarations, foreign graphs, dependencies outside the
selected roots, and uncertain resolution are handled conservatively. Test watch
continues to rerun suites affected by runtime changes.
Reuse compares each importer's consumed dependency interfaces, so an edit queued
during compilation cannot preserve an earlier successful check. Unknown snapshots
force dependent rechecks.
Each dependency uses one syntax snapshot throughout a resolution graph, including
diamond imports. Configured multi-environment graphs conservatively recheck
dependency users instead of assuming their snapshots agree.


### `tangi api`

Capture a package's public declarations before migrating TypeScript to Tangi:

```bash
tangi api snapshot --output public-api.json
tangi api check public-api.json
# Explicit source entry points override package.json exports:
tangi api snapshot --entry .=src/index.ts --entry ./math=src/math.tg
```

Use `--package path` to select another package. These explicit opt-in commands
require Node and TypeScript already installed in that package; they never install
dependencies or execute application JavaScript. They generate declarations in memory
under strict TypeScript checking, including exact optional properties, and store
the public export paths and local declaration graph in the snapshot.
Package exports select `tangi`, then `types`, `import`, `default` or `require`.
Wildcard exports require explicit `--entry` arguments.

Check exits nonzero for removed exports, newly required function inputs,
incompatible returns or incompatible public types. Compatible additions and
formatting changes pass. Diagnostics show the export path, symbol and before/after
types. Public type-only exports are checked in both directions because callers can
both provide and consume those types. Value exports use TypeScript replacement
assignability, including strict function parameter checking. This is a type-level
compatibility check, not a guarantee of runtime behavior; TypeScript's normal
assignability rules (including `any` and method variance) still apply.
Type-only re-exports, generic defaults and required type arguments, and exported
namespace members are part of the checked contract. Package-local global scripts,
`declare global` and module augmentations are rejected explicitly: their ambient
declarations cannot safely share one compatibility-checking program.
Consumer JSX, library and ambient type settings come from `tsconfig.json`; Tangi
JSX sources are checked as virtual TSX. Output directory settings never cause
declarations to be written outside the in-memory snapshot.
Commit the baseline and use the same TypeScript version and external dependency
versions in CI; external dependency declarations are resolved from the consumer.
Only `snapshot` writes its selected output; `check` never updates the baseline.

### `tangi fmt`

Format `.tg` files in place. Without a path, use the same package source and nested-package boundaries as `tangi check`.

```bash
tangi fmt src/
tangi fmt src/main.tg
tangi fmt --check src/
```

`tangi fmt` keeps comments with their code. It skips files that fail to parse or would lose comments. Editors can request formatting through the language server. The server offers an edit only when formatting is stable and changes nothing except whitespace and optional trailing commas. Format on save is an editor preference.

`--check` writes nothing and exits nonzero if any file needs formatting or had to be skipped. The summary counts both cases.

The formatter enforces a canonical style. Notable conventions:
- Blank line before the final expression in multi-statement blocks (visually separates the return value)
- Named arg punning (`name: name` becomes `name:`)
- Consistent spacing around operators

### `tangi test`

Run inline `test` blocks and external `.test.tg` modules. Inline callbacks keep access to private bindings; external suites use normal imports and cannot access private bindings. Pathless `tangi test` discovers package sources and `tests/` once, skipping nested packages. Explicit paths narrow discovery. `tangi check` and the editor check test files. Production builds omit `.test.tg` files and inline blocks; production imports of test-only modules are errors.

```bash
tangi test src/
tangi test src/math.tg
tangi test src/ --filter "checkout" --watch
tangi test src/ --jobs 1
tangi test --environment server
tangi test --environment client --emit-only
tangi test --host node         # portable ES only; does not grant Node APIs
tangi test --list --filter checkout
tangi test --failed --environment server
tangi test --coverage --reporter json
```

`--filter` selects test blocks by case-sensitive substring. Add `--exact` to match a complete name, e.g. `tangi test src/cart.tg --filter "checkout" --exact`. Tangi still parses the
selected source files, so filtering does not conceal syntax errors.

`--list` shows matching test locations and environments without checking or executing modules. `--failed` selects previous failures by file, environment, name and occurrence, and fails if nothing matches. Running a subset updates only those cases in `.tangi/failed-tests.json` under the invocation root. Delete that file to reset history. Host startup failures are not case results.

`--reporter json` writes one versioned object to stdout, even on test failure. Inspect `success`, `cases` (including locations, environment, host and failure details), `passed`, `failed`, `errors` and `environment_ms` (summed host durations, not wall time). Compiler diagnostics stay on stderr. These reporting and selection options are for one-shot runs, not `--watch` or `--emit-only`.

`--coverage` reports calls to named top-level Tangi functions in loaded test modules and dependencies, summed across environments. It includes uncalled functions, not branches, derived bindings, methods, foreign code or modules never loaded. Use the built-in hosts, not a custom harness. JSON adds `coverage.covered`, `coverage.total` and `coverage.functions`.

Environment selection uses `tangi env` rules before choosing a host. Unconfigured/`es` suites default to Bun (`--host node` is available for portable ES). `node` uses `node --test`; `bun` uses `bun test`. Browser suites execute in a real page, worker suites in a dedicated worker. Shared suites run once in every matching environment. `--environment` selects a configured name, never changes file eligibility. Output identifies environment and host separately; missing hosts and missing registrations fail, with no silent substitution.

Each suite/environment graph is isolated. By default Tangi runs up to eight graphs concurrently, limited by available CPUs, and prints results in discovery order. Set `--jobs` from 1 to 64; use 1 for suites sharing external resources. Assertions retain expressions, comparison values and source locations. Async callbacks and rejected expression statements fail their case.

Test failures map available frames from the generated suite and its imported Tangi
and TypeScript helpers back to their original sources on Node, Bun, Chromium pages
and dedicated workers, including UTF-16 columns. This also applies to standalone
emit-only runners. Assertion failures keep their assertion
locations. Without a known mapped frame, the failing statement or test block is
the fallback. Frames absent from the host stack are not reconstructed, and
foreign or unrelated stack paths are not used to load additional maps.

Keep shared test helpers in TypeScript while migrating individual modules to Tangi.
If both `value.ts` and `value.tg` exist, pin helper imports to `./value.ts` for the
baseline or `./value.tg` for the candidate (use `./directory/index.tg` for an index
module). Ambiguous relative imports fail before execution and identify the importing
file and the extension needed to select a source; Tangi never silently picks a side.

Bun and Node write the complete report at suite teardown instead of rewriting it after every case. Let the host exit naturally. Calling `process.exit()` before results are complete fails the suite even if the exit code is zero.

Hosts start as soon as their graph is ready while later suites compile; each graph still runs in a separate process. On Linux, unchanged, self-contained portable Bun suites can reuse generated artifacts from a private OS cache, never from project-generated files. Reuse checks source, selected cases, compiler and project identity. Imports, re-exports, ambient packages, configured environments and coverage runs use fresh generation. Corrupt or unsafe cache entries are ignored. Remove `/tmp/tangi-native-cache-<uid>` to clear this cache.

`--watch` keeps running after failures and reruns dependency users. Resolution/configuration changes or previous failures can rerun every suite. Generated directories are not watch inputs. `--emit-only` cannot be combined with watch.

#### Browser and worker harnesses

The CLI embeds a working Playwright harness; no adjacent runtime files or global installs are needed. It resolves `playwright` or `@playwright/test` from the project and requires that project's Chromium installation:

```bash
bun add --dev @playwright/test
bunx playwright install chromium
tangi test --environment client
tangi test --environment background
```

Configure `client: {runtime: "browser"}` and `background: {runtime: "worker"}` under `environments` in `tangi.jsonc` (or equivalent native config). The bundled harness serves generated relative ESM graphs on loopback; projects needing bundling, bare browser package imports, custom launch options or fixtures should provide their own harness:

```bash
tangi test --environment client --browser-harness scripts/browser-tests.mjs
tangi test --environment background --emit-only
node .tangi/tests/background/harness.mjs .tangi/tests/background/manifest.json
```

Normal runs use temporary output. Emit-only writes owned files under `.tangi/tests/<environment>/` only after successful generation; it reports **not executed**, never a passing test result. Unowned files are preserved. `manifest.json` lists suite IDs, source-relative sources, ESM entries and selected cases (name, line, column). Every suite has an isolated `suites/<source>/` graph; entries export `cases`, `source` and `async register(registerCase)`. Call `await entry.register((name, callback, metadata) => ...)`, await every callback, and fail on missing registrations/results. The emitted `harness.mjs` is a complete page/worker example.

A project harness is invoked as `node <harness> <absolute-manifest-path>` from the package root. It must execute `browser` suites in a real page and `worker` suites in a dedicated worker, reject worker crashes/timeouts, and write `results.json` beside the manifest:

```json
{"version":1,"environment":"client","results":[{"id":"src/math.test.tg","index":0,"name":"addition","status":"passed"}]}
```

Use the manifest suite ID and zero-based case index; report every selected case exactly once, in manifest order. Failed cases use `"status":"failed"` and an `"error"` string, and the harness must exit nonzero. A zero exit without complete, matching successful results is also an error. The bundled harness gives registration and execution together 30 seconds per invocation, enforced outside the page. Worker reports use a dedicated message port so application messages cannot complete a test. Standalone harness execution exits nonzero on failures; emit-only itself does not execute it.

### `tangi watch`

Run an initial checked Oxc build, then rebuild the requested file or directory when project sources, declarations, JSON configuration or Bun locks change. Watch uses the same embedded TSRS declaration emission as `tangi build`. A successful rebuild removes owned output for deleted sources. If compilation fails, the last successful output stays in place.

```bash
tangi watch src/
tangi watch src/ --out-dir dist/
tangi watch src/ --emit js --out-dir dist/
```

After an edit to a known source, watch reuses the generated output of independent Tangi modules. In mixed projects it also refreshes TypeScript dependencies, their Tangi consumers and downstream importers so inferred declarations stay current. Configuration or resolution changes can require a full rebuild. A failed build leaves the last successful output in place. Fix the error and save to retry.

TypeScript is the default. Use `--emit js` to refresh ESM, declarations and source maps together. Watch tracks linked sources and project inputs, including inherited local tsconfigs and Bun locks. Unchanged artifacts are not replaced. For the Vite plugin, use `tangi check src/ --watch` alongside Vite instead: Vite already compiles the source in memory.

### `tangi config`

```bash
tangi config init --runtime browser     # create tangi.config.tg
tangi config init --jsonc --runtime bun # alternative: create tangi.jsonc
tangi config validate                   # check the active config and its base files
tangi config show                       # show all resolved environments
```

Run one form of `init` in the package directory. `--runtime` accepts `es`
(the portable default), `browser`, `node`, `bun` or `worker`. Both forms
refuse to create a file if either config already exists there.

`validate` and `show` use normal package discovery from the current directory.
Both exit with an error if no config is found or validation fails. `show`
lists each runtime, declaration sources, effective export conditions and
include patterns. Use `tangi env src/main.tg` for the selection rule for one file.

### `tangi init` and `tangi add`

Create a project in a new or empty directory. **The default is now a standalone Tangi app**, not React. Use `--template react` for the previous Vite default. Existing apps need no migration. Each new project includes `integration.md` with its own build, dependency and import examples. Keep `tangi` on PATH for development.

```bash
tangi init my-project               # or tangi init in an empty directory
tangi init my-lib --template library
tangi init packages/domain --template library --workspace --dry-run
tangi init packages/domain --template library --workspace
tangi init apps/cli --workspace
tangi init apps/web --template react --workspace
tangi init apps/site --template tanstack --workspace
```

`--workspace` works with every template. It validates membership before generation and skips dependency installation, leaving the root manifest and lockfile alone. Run `bun install` once at the workspace root, then run scripts inside each member. Apps and workspace libraries are private.

Standalone and library templates write files only. Outside a workspace, run `bun install` in the project. Run `bun run test` to build and check the package, then `bun run start` for the standalone app or `bun pm pack` for a distributable library. Repeat initialization leaves edited files alone and refuses unrelated nonempty directories.

A workspace target must match the nearest enclosing `package.json` workspace patterns, e.g. `"workspaces": ["packages/*"]`. Generated names use `@local/` to avoid collisions with built-ins such as `node:domain`. Add `"@local/domain": "workspace:*"` to the consumer’s dependencies and run `bun install` at the root.

### Linked sources

No prebuild is needed for `tangi check` or the Tangi Vite plugin. Keep the development condition first in each public export:

```json
{"exports": {".": {"tangi": "./src/index.tg", "types": "./dist/index.d.ts", "import": "./dist/index.js"}}}
```

Use a normal Tangi import for `.tg`. A TS or TSX sibling can expose `./src/index.ts` or `./src/index.tsx` under the same condition; the usual foreign-call rules apply. Exact and wildcard subpaths respect the package export map. For conventional `dist/foo.js` targets Tangi can infer a unique `foo` source in the package root or `src`. Set `tangi` explicitly if several files match.

Each package uses its own tsconfig aliases. A path alias does not create a runtime package. For deployment, use package names, build dependencies before consumers and publish JavaScript and declarations. Omit development conditions when publishing without sources. Plain Node and tsc use the built exports. Standalone and library starters configure `tangi build` and `tangi watch` to write JavaScript and declarations to `dist/`. Within the package, import `src/ice.tg` with `import { aboveZero } from "#tangi/ice"`. No runtime loader is required. TypeScript resolves package imports with `NodeNext`, `Node16` or `bundler` resolution.

For an existing ESM package, preview `tangi add imports --dry-run`, then run `tangi add imports`. This sets the package defaults to JS and `dist/` unless you already chose an output directory. It preserves unrelated aliases and rejects conflicts. Run `tangi build` once or keep `tangi watch` running. The `#tangi/*` alias is private to the package; consumers still use its exports. React and TanStack starters keep source imports through Vite. `.tangi/` still holds local caches and, in TypeScript output mode, generated sources and declarations. Do not deploy it.

For React 19 TypeScript apps, Bun runs the official generator and installs dependencies unless `--workspace` is set:

```bash
tangi init my-app --template react  # create-vite@9.4.1
tangi init my-site --template tanstack  # @tanstack/cli@0.72.16, blank Start app
```

#### Optional formatting and linting

Run in the package you want to format. Choose either tool or both:

```bash
tangi add oxfmt oxlint --dry-run
tangi add oxfmt oxlint
bun add -d oxfmt oxlint
bun run fmt:all   # tangi fmt, then Oxfmt on JS/TS
bun run lint:all  # tangi check, then Oxlint on JS/TS
```

Setup needs neither tool installed. It preserves existing `fmt`, `lint` and `check` scripts and refuses conflicting `:all` scripts. Install the selected tools before running their scripts. The external tools keep their own ignore rules. Both skip `.tangi/`, `dist/`, `tangi/` adapters, TanStack output and the package's `tangi.outDir` at setup time. If you change that directory, update both exclusions. Add other build outputs to your tools' ignore rules.

#### Build tools

Run `tangi add` in the package containing `package.json`. Choose only the tools you use. This example starts with an ESM library containing `src/index.tg`:

```bash
bun add -d tsdown rolldown bunup esbuild
tangi add bun bun-build esbuild tsdown bunup --dry-run
tangi add bun bun-build esbuild tsdown bunup
bun --preload ./tangi/preload.ts ./src/index.tg
bun tangi/bun-build.ts             # dist/bun
bun tangi/esbuild-build.ts         # dist/esbuild
bun run tsdown                    # dist/tsdown
bun run bunup                     # dist/bunup
```

The Bun and esbuild scripts take an optional entry path. The preload enables `.tg` imports without changing `bunfig.toml`. Bunup uses the native Bun plugin, not esbuild. tsdown uses the Rolldown plugin. Use `bun run tsdown --watch` or `bun run bunup --watch` while editing. Bunup watches the entry directory; restart for changes outside it. Bun runtime caches imports; rerun the process for fresh modules.

For an existing Vite app, use `tangi add vite`, then `bun run vite` or `bun run vite build`. This does not require React or change your UI. New Vite configurations output to `dist/vite`. Keep your existing app entry (normally `index.html`). The React starters below already include Vite integration.

The CLI embeds matching development plugins under `tangi/`. It never installs dependencies, changes your build scripts for these tool targets or overwrites edited adapters. Existing Vite, tsdown and Bunup configs must use an imported `defineConfig` with a static object and, if present, a static array of plugin calls. Unsupported configs stop the whole plan before any writes. Repeating the same command makes no further changes.

**Publishing a typed library:** bundle source directly for development, or run `tangi build src --emit js --out-dir release` once and bundle `release/index.js` for distribution. Point the package’s `types` export at `./release/index.d.ts` and `import` at the bundled ESM file. Include the declaration graph in the pack. The generated tsdown and Bunup configs disable their declaration generators because they cannot infer Tangi declarations. Do not run both a source plugin and a separate Tangi prebuild on the same entry.

#### React starters

For an existing React 19 TypeScript starter, run **one** of these in the app root. `add` uses the app's dependencies and never installs packages. Both commands accept `--dry-run` without writing or installing.

```bash
tangi add react --dry-run
tangi add react                     # or: tangi add tanstack
```

The supported layouts have a static `defineConfig` plugin array in `vite.config.ts` and a function returning JSX: `App` in `src/App.tsx` or `Home` in `src/routes/index.tsx`. Tangi checks for conflicts before writing. It adds a publishing workflow alongside the existing UI: `src/review.tg` defines typed states and actions, exhaustive transitions and checklist transformations; `src/TangiReview.tsx` keeps hooks, events and markup in React. Complete the checklist, submit, publish and reset to explore the domain model. The matching Vite plugin is embedded under `tangi/`, with strict TypeScript, automatic JSX and declaration lookup configured. No upstream Tangi package is downloaded.
With Vite 8 and `@vitejs/plugin-react` 6, compatible JSX and handler edits preserve local state. Changing hooks can reset state. For an older starter, include Tangi files in the React plugin in `vite.config.ts`: `react({ include: /\.(?:[jt]sx?|tg)$/ })`. Keep `tangi()` first. Tangi leaves custom filters, dynamic options and SWC settings alone; extend your filter manually if needed.


```bash
cd my-app
bun run tangi:fmt
bun run tangi:check
bun run tangi:build
bun run dev      # submit a review, then edit src/review.tg
bun run build    # production build; also generates Start's route tree
```

Vite's build runs `tsc -b`. For Start, run `bun x tsc --noEmit` after the first build. Use `bun run tangi:build` to refresh TypeScript declarations after changing exported types.

### `tangi lsp`

Start the language server on stdin/stdout.

```bash
tangi lsp
```

Used by editor extensions. You don't typically run this directly.

The server checks independent projects concurrently. While you type an incomplete expression, hover and completion can still use declarations the parser recovered. With file watching enabled, changing a declaration, package manifest, configuration or Bun lockfile refreshes open importers. If your editor rejects watcher registration, edit the importing buffer to refresh it.

Superseded edits stop waiting for analysis immediately; only the latest accepted buffer can publish diagnostics. Unrelated open buffers do not restart an analysis already in progress. Reusable TypeScript sessions validate consulted filesystem inputs on each edit even without file watching, including missing declarations, directory discovery and package manifests; changes rebuild the session. Superseded native revisions are released rather than retaining edit history.

Use your editor's quick-fix menu on a diagnostic to add an import from an indexed
Tangi file, remove an unused import, correct a primitive type annotation or generate
missing match branches. Replace each generated `todo` with the intended result.
Rename rejects `_` because it discards a binding.

## Exit Codes

| Code | Meaning |
|------|---------|
| 0 | Success |
| 1 | Compilation error (parse or type error) |
| 2 | File not found or I/O error |

## Environment

| Variable | Description |
|----------|-------------|
| `TANGI_FILENAME` | Override the filename shown in diagnostics |
