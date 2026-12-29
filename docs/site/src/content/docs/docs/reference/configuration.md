---
title: Configuration
---

## Package defaults

No Tangi configuration file is required. From a package or one of its subdirectories, run `tangi check`, `tangi build`, `tangi watch`, `tangi check --watch` or `tangi test`. Tangi looks for the nearest enclosing `package.json`. Without one it uses the nearest `tsconfig.json` directory, then the current directory. Implicit discovery skips nested packages, symlinks, hidden directories, `target` and `node_modules`. Run a command in each workspace member you want to build.

For a different layout, add an optional top-level object to `package.json`:

```json
{
  "tangi": { "source": "lib", "outDir": "generated", "emit": "js" }
}
```

This builds `lib/index.tg` as `generated/index.js` with declarations and a source map. The settings object is separate from the `tangi` condition in package exports. A string-valued `tangi` entry remains a package entry point.

| Setting | Highest priority first |
| --- | --- |
| Input | Explicit path, `tangi.source`, local `tsconfig.json` `compilerOptions.rootDir`, existing `src/`, package root |
| Output | `--out-dir`, `tangi.outDir`, `.tangi/` |
| Output paths relative to | `--root-dir`, `tangi.rootDir`, otherwise the selected directory (file parent) for JS or the project root for TS |
| Format | `--emit`, `tangi.emit`, `ts` (or choose `js` for deployable ESM) |

Package paths must stay inside the package and cannot contain `..`. The configured output cannot be the package root. With no input path, relative flags use the package root. With an explicit input path, Tangi uses the current directory for paths and settings; it can check a tree of packages this way. File-only modes (`--module-json`, `--emit-stdout`) still require an input and always produce TypeScript.

Only a directly declared local `rootDir` selects sources. Shared configs still supply type information and aliases. TypeScript’s `outDir` and `noEmit` apply to `tsc` only. Restart watch to change the selected source, output or emit mode. Use `tangi doctor` to inspect these choices without writing files.

To replace a per-file generation script, set `"tangi":{"source":"src/tangi","rootDir":"src/tangi","outDir":"src/generated"}`. Both `tangi build` and `tangi watch` then generate `src/generated/orders.ts` from `src/tangi/orders.tg`. Unlike `source`, `tangi.rootDir` only changes output paths. It must contain the inputs. Reserve that output directory for the compiler; keep handwritten adapters beside it.

Repeated standalone builds reuse checked modules and emission for selected closed
Tangi-only graphs, even alongside unrelated TypeScript files. A fully annotated
function-body edit rebuilds that module without rechecking its importers;
interface changes invalidate dependent modules.
Configuration, package metadata and resolution changes invalidate reuse.
Mixed TypeScript, ambient declarations and uncertain graphs use conservative
rebuilding. Unchanged generated files retain their timestamps, missing owned
outputs are restored, and failed builds preserve the last successful output.
Delete `.tangi/cache` to discard incremental state.

## Package imports and deployment

Standalone and library starters map `#tangi/*` in their own `package.json`. For an existing ESM package with `"type": "module"`, preview `tangi add imports --dry-run`, check `tangi.outDir` in `package.json` (defaults to `dist/`), then run `tangi add imports` and `tangi build`. With the defaults, `src/ice.tg` is available as `#tangi/ice`. Use NodeNext, Node16 or bundler resolution in TypeScript. No `paths` entry or loader is needed.

In a monorepo, configure each consuming package separately. Use public package exports for calls across packages. Ship the application's `package.json`, entry point, JavaScript output and runtime dependencies together. Test that copy outside the workspace: a workspace link can mask a missing dependency. Don't ship `.tangi/`. For Vite, React and TanStack starters keep TypeScript output and import `.tg` directly instead.

If Node reports `ERR_PACKAGE_IMPORT_NOT_DEFINED`, inspect the nearest package manifest to the caller. For a missing file, compare `tangi doctor` with the import target and rebuild without one-off output flags. If the add command reports a conflict, keep the existing mapping until its callers have migrated. Never redirect a CommonJS package by changing its module type without reviewing its existing JavaScript.

## Generated interop helpers

Helpers are opt-in compiler output, not an installed runtime package. Set
`"tangi": { "emit": "js", "outDir": "dist", "emitHelpers": true }` to emit
`dist/tangi-helpers.js` and `dist/tangi-helpers.d.ts` from build and watch.
`emitHelpers` defaults to `false` and must be a boolean. TypeScript-only output,
check and bundler no-write requests do not emit helpers. Builds never edit the
source manifest. Output ownership protects existing files and preserves the last
successful build on failure; disabling helpers removes only owned helper files
on the next successful build. Unchanged helpers retain their timestamps.

For an ESM library with an existing subpath exports map, run:

```sh
tangi config helpers --dry-run
tangi config helpers
tangi build
```

Setup enables JS helpers and adds only `./helpers`, using the configured output
directory. It preserves root exports (including condition order and `tangi`),
other subpaths and `files` rules. An occupied subpath, legacy export shape or
uncertain packaging rule requires a manual edit instead; no restrictive exports
map is introduced into a legacy package. Include the output directory in `files`
when using an allowlist, and verify both artifacts with `npm pack --dry-run`.
For example:

```json
{
  "type": "module",
  "tangi": { "emit": "js", "outDir": "dist", "emitHelpers": true },
  "exports": {
    ".": { "types": "./dist/index.d.ts", "import": "./dist/index.js" },
    "./helpers": { "types": "./dist/tangi-helpers.d.ts", "import": "./dist/tangi-helpers.js" }
  },
  "files": ["dist"]
}
```

Helpers are never re-exported from the main entry. `tangi doctor` warns about
missing/stale mappings, including after changing `outDir` or disabling helpers.
Update exports manually when changing output directories. Apps without a package
API can skip setup and import `./dist/tangi-helpers.js` directly.

Replace one TypeScript implementation at a time, keeping its callers typed:

```ts
import { loadUser } from "@acme/users";
import { matchResult, unwrapOr, matchTag } from "@acme/users/helpers";
// Or: import { matchResult, unwrapOr } from "./dist/tangi-helpers.js";

const name = matchResult(await loadUser(id), {
  Ok: user => unwrapOr(user.nickname, user.name),
  Err: error => describeError(error),
});
const label = matchTag(state, {
  Loading: () => "Loading…",
  Ready: ready => ready.user.name,
  Failed: failed => describeError(failed.error),
});
```

`isOk`, `isErr` and `matchResult` use Result's `ok` discriminator and infer payloads.

For a TypeScript API that accepts `string | null` but rejects `undefined`,
normalize the result at the boundary:

```ts
import { toNullable } from "@acme/users/helpers";

const name: string | null = toNullable(user.nickname);
```

`toNullable` maps `undefined` to `null` and keeps present values, including null,
`false`, `0` and `""`. It also works as a callback, such as
`names.map(toNullable)`. Keep `Settable` values separate: normalizing them
would lose the distinction between an unchanged field and a cleared one.

`isSome`, `isNone`, `matchOption(value, { Some, None })` and `unwrapOr` treat only
undefined as absent. Null reaches the `Some` handler and does not trigger a fallback.
To collapse null to absence, use `value ?? undefined` in TypeScript or
`Option.fromNullable`. Generated helpers are opt-in local ESM exports, not a runtime package.
Do not use Option helpers
to interpret `Settable`: use explicit `=== null` and `=== undefined`
checks to preserve its distinct states. `isTag(value, tag)` narrows tagged unions;
`matchTag` requires every `__tag` handler and passes the variant itself, including
named, positional and empty variants. Adding a variant makes missing handlers a
TypeScript error. These functions consume already-typed values, not arbitrary JSON.

## Generated Option expressions

`Option.unwrapOr` evaluates its fallback eagerly, even when the option is present.
Use `Option.unwrapOrElse` when fallback computation should run only for None.

When the Option payload excludes null, an unknown-result option read or call
with a primitive literal or local immutable fallback can use nullish coalescing.
Nullable payloads require an undefined-only check so present null survives.
Known Some/None expressions retain conditional output. For example,
`Option.unwrapOr(Map.get(map, key), "")` with simple local bindings emits
`((map.has(key) ? map.get(key) : undefined) ?? (""))`.
The lookup is evaluated once and preserves the `has`-then-`get` order. Calls,
property reads, allocations and imported fallback bindings retain eager evaluation.
`false`, `0` and `""` remain present values, not fallback triggers.

## Runtime environments

Use `tangi.config.tg` or `tangi.jsonc` for optional runtime configuration. If both exist in the same directory, Tangi uses `tangi.config.tg` and warns that it ignored `tangi.jsonc`. An invalid native file still fails validation. Run `tangi env` to check which file was selected. Tangi does not load `tangi.json` or `tangi.config.ts`.

Start with `tangi config init --runtime browser` for native Tangi or add `--jsonc` for JSONC. Omit `--runtime` for portable `es`. Run `tangi config validate` to check inheritance and `tangi config show` to inspect all resolved environments.

Initialization never replaces an existing configuration. Edit the existing file and validate it instead. For a close misspelling such as `"browesr"`, validation and the editor suggest `"browser"` without changing the file.

### Native Tangi configuration

```tangi
import { defineConfig } from "tangi/config"

const server = "bun"
const config = defineConfig({
    environments: { server: server, client: "browser" },
})

export default config
```

`tangi.config.tg` is a special file, not an application module. `tangi/config` is built in: there is nothing to install. Tangi reads strings, arrays, records and earlier `const` bindings without executing code. Other calls, dynamic values and imports are not allowed. Bind the result of `defineConfig` before exporting it. Use `tangi env` to inspect the selected file and targets. The build does not emit the config.

### JSONC configuration

`tangi.jsonc` accepts comments and trailing commas:

```jsonc
{
  // One execution target for the package.
  "runtime": "node",
  "types": ["./types/app.d.ts"],
}
```

The runtime is one of `es`, `browser`, `node`, `bun` or `worker`. Environment names describe where code runs; runtime profiles describe the APIs available there. Installing dependencies with Bun does not select the Bun runtime.

The top-level fields are `runtime` or `environments`, plus optional `types`, `conditions`, `extends` and `$schema`. Unknown fields are errors. A single-runtime config accepts `types` and `conditions`, but not `include`.

### Runtime profiles

Every profile loads ECMAScript 2022 libraries. Additional declarations and default package export conditions are:

| Runtime | Additional declarations | Default conditions |
| --- | --- | --- |
| `es` | None | `import`, `default` |
| `browser` | DOM and DOM iterable libraries | `browser`, `import`, `default` |
| `worker` | WebWorker library (not DOM) | `browser`, `import`, `default` |
| `node` | Installed `@types/node` | `node`, `import`, `default` |
| `bun` | Installed Bun declarations (`@types/bun`) | `bun`, `node`, `import`, `default` |

For Node, install `@types/node`; for Bun, install `@types/bun`. Missing declarations produce an environment-specific diagnostic with an installation hint. Browser and worker libraries come from the TypeScript library set; `es` does not implicitly load either. `conditions` adds extra conditions without replacing these defaults.

```bash
bun add --dev @types/node  # runtime: node
bun add --dev @types/bun   # runtime: bun
```

### Target-aware imports

Direct imports and re-exports of Node built-ins (`node:fs` or bare `fs`, for example) require `node` or `bun`. Imports of `bun` or `bun:*` require `bun`. Listing extra declaration packages does not authorize these runtime APIs. An unavailable API reports `E_RUNTIME`, separately from a missing dependency.

The effective conditions apply to package declarations and linked-source exports. Matching conditional exports follow their order in the package manifest; adding a condition does not force it ahead of an earlier matching branch. TypeScript aliases remain available, and consumer-facing ESM specifiers are preserved.

### Ambient declarations are an explicit allowlist

With either config format, globals come **only** from the runtime profile and the declarations explicitly listed in `types`. Neither `tsconfig.json` `lib`/`types`, installed but unlisted declaration packages, nor an imported module's global augmentations grant extra globals.

`types` accepts declaration package names (for example `"node"` for `@types/node`) and explicit relative paths to local `.d.ts` files (for example `"./types/app.d.ts"`). Local paths resolve relative to the config that declares them, including inherited configs. Dependencies must already be installed; Tangi does not install declaration packages.

Imports still provide the exported types and values of their modules. The ambient allowlist controls globals, not whether an ordinary library can be imported.

A library with just `"runtime": "es"` can be loaded on any bundler host. It still checks against ES, not the host's globals. This rule does not override named entry points in a multi-target application.

### Named environments

Use `environments` instead of `runtime` for packages with more than one target:

```jsonc
{
  "environments": {
    "server": "bun",
    "client": {
      "runtime": "browser",
      "types": ["./types/client.d.ts"],
      "include": ["src/client/**"],
    },
  },
}
```

Each entry is a runtime string or an object with `runtime` and optional `types`, `conditions` and `include` arrays. Top-level `types` and `conditions` apply to every environment; each environment adds its own entries. `conditions` adds package export conditions to the runtime's conditions.

Environment names must be nonempty and contain only ASCII letters, digits, `_` or `-`.

### File selection

- `db.server.tg` selects the named `server` environment; `view.client.tg` selects `client`.
- `include` patterns use standard glob syntax (for example `src/client/**/*.tg`) relative to the owning package, not the config's directory. Absolute paths, `..` segments and backslashes are rejected.
- A file without a matching suffix or include rule is shared across all configured environments.
- Multiple matching include environments are an error. A suffix and include rule that select different environments are also an error.

Run `tangi env src/db.server.tg` to see which rule selected the file, the active runtimes, declaration packages and export conditions. Without a path, `tangi env` explains the current directory. Hover a runtime declaration in the editor to see its environment. Shared files offer only globals common to all their targets.

Shared means multiple execution targets, **not** a union of their globals. Each target must accept the file and agree on the types it exports. If an import reaches a module that cannot run there, follow the shortest reported import chain. Move the runtime-dependent code behind a target-specific entry point. Type-only imports are exempt only when erased; side effects and re-exports still count.

Tangi follows source it can resolve, including literal dynamic imports in TypeScript. Opaque packages and computed imports produce `W_RUNTIME` warnings without blocking a build. Missing dependencies and known runtime violations are errors. These checks do not narrow framework callbacks or guarantee that a client bundle contains no secrets.

### Discovery and inheritance

Tangi searches for `tangi.config.tg` or `tangi.jsonc` up to the nearest enclosing `package.json` boundary. A workspace member does not implicitly inherit a parent or sibling package's runtime. Without a Tangi config, existing TypeScript-based behavior is unchanged.

Explicit inheritance uses one relative `.jsonc` path:

```jsonc
{
  "extends": "../base.jsonc",
  "runtime": "browser",
  "types": ["./types/app.d.ts"],
}
```

An explicit `extends` may cross a package boundary. Child arrays replace the same inherited field; named environments merge by name. Keep the same shape when inheriting: switching between `runtime` and `environments` is a conflict. Inheritance cycles and conflicting settings are errors. `tsconfig.json` does not supply or inherit Tangi runtime configuration.

## tsconfig.json

Standalone and library projects use a strict NodeNext `tsconfig.json` for the TypeScript consumer. For React, `tangi init` configures the app’s project (`tsconfig.app.json` for Vite, `tsconfig.json` for TanStack Start). The same settings apply with `--workspace`. For a single-config React app, the relevant settings are:

```json
{
  "compilerOptions": {
    "target": "ES2022",
    "module": "ESNext",
    "moduleResolution": "bundler",
    "jsx": "react-jsx",
    "strict": true,
    "allowArbitraryExtensions": true,
    "rootDirs": ["./src", "./.tangi/src"],
    "skipLibCheck": true
  },
  "include": ["src/**/*.ts", "src/**/*.tsx"]
}
```

Key settings:
- `jsx: "react-jsx"` - required for `.tsx` output from Tangi JSX
- `strict: true` - matches Tangi's strictness philosophy
- `moduleResolution: "bundler"` - works with Vite and modern bundlers

### `lib` and `types` without runtime configuration

The following legacy behavior applies only when no Tangi config is selected. Configured projects use the [runtime profile and explicit declaration allowlist](#ambient-declarations-are-an-explicit-allowlist) instead.

Without a Tangi runtime configuration, Tangi reads `compilerOptions.lib` and `compilerOptions.types` to determine which globals are available:

```json
// Browser project (default if lib is omitted)
{ "compilerOptions": { "lib": ["ES2020", "DOM"] } }
// → window, document, navigator, fetch, Date, Promise, etc.

// Node.js backend
{ "compilerOptions": { "lib": ["ES2020"], "types": ["node"] } }
// → process, Buffer, __dirname (no window/document)

// Cloudflare Workers
{ "compilerOptions": { "lib": ["ESNext"], "types": ["@cloudflare/workers-types"] } }
// → Workers globals, Date, Promise (no window/document)
```

- **`lib`** controls which TypeScript lib files are loaded (ES versions, DOM, WebWorker, etc.)
- **`types`** controls which `@types/*` packages are loaded for global declarations
- If `types` is omitted, all installed `@types/*` packages are auto-included (TypeScript default)
- If `lib` is omitted, defaults to `ES5` + `DOM`

## Project Structure

Recommended layout:

```
my-app/
  src/
    main.tg           # Entry point
    components/
      App.tg           # React components
      Button.tg
    utils/
      math.tg          # Utility functions
  tsconfig.json
  package.json
  vite.config.ts       # If using Vite
```

## Build Output

By default, `tangi build` and `tangi watch` output compiled files to a `.tangi/` directory at the project root, mirroring the source tree:

```
src/main.tg    -> .tangi/src/main.ts
src/App.tg     -> .tangi/src/App.tsx    (if JSX detected)
```

The `.tangi/` directory also contains `.d.tg.ts` type declarations so TypeScript can resolve `.tg` imports. Add `rootDirs` to your `tsconfig.json` to make this transparent:

```json
{
  "compilerOptions": {
    "allowArbitraryExtensions": true,
    "rootDirs": ["./src", "./.tangi/src"]
  }
}
```

Add `.tangi/` to your `.gitignore` -- it's a build artifact.

Use `--out-dir` to specify a different output directory:

```bash
tangi build src/ --out-dir dist/
```

## package.json Scripts

For **Vite** projects (using `@tangilang/vite-plugin`):

```json
{
  "scripts": {
    "dev": "vite",
    "build": "tangi build src/ && vite build",
    "check": "tangi check src/"
  }
}
```

For **Node / backend** projects (using `@tangilang/register`):

```json
{
  "scripts": {
    "dev": "tangi watch src/ & node --import @tangilang/register src/app.ts",
    "build": "tangi build src/",
    "check": "tangi check src/"
  }
}
```

## Integrations

| Package | Runtime | What it does |
|---|---|---|
| [`@tangilang/vite-plugin`](https://www.npmjs.com/package/@tangilang/vite-plugin) | Vite | Transforms `.tg` files in the Vite pipeline with HMR |
| `@tangilang/bun-plugin` | Bun | Loads `.tg` imports in the runtime and bundler |
| [`@tangilang/register`](https://www.npmjs.com/package/@tangilang/register) | Node, tsx | Resolves `.tg` imports via `.tangi/` at runtime |

The Node loader reads `.tangi/` from `tangi watch` or `tangi build`. Bun, Vite and esbuild compile from source using the project-local CLI or `tangi` on PATH.

## npm Interop

Tangi resolves npm modules using your project's `tsconfig.json` and `node_modules`. No additional configuration is needed.

When importing from npm packages:
- `T | null` becomes `Option<T>`
- `T | undefined` becomes `Option<T>`
- `any` becomes `unknown`

This happens automatically at the import boundary.

## Ignoring Directories

The compiler automatically skips:
- `node_modules/`
- Hidden directories (`.git`, `.vscode`, etc.)
- `target/` (Rust build output)
