---
title: Configuration
---

## Package defaults

No Floe configuration file is required. From a package or one of its subdirectories, run `floe check`, `floe build`, `floe watch`, `floe check --watch` or `floe test`. Floe looks for the nearest enclosing `package.json`. Without one it uses the nearest `tsconfig.json` directory, then the current directory. Implicit discovery skips nested packages, symlinks, hidden directories, `target` and `node_modules`. Run a command in each workspace member you want to build.

For a different layout, add an optional top-level object to `package.json`:

```json
{
  "floe": { "source": "lib", "outDir": "generated", "emit": "js" }
}
```

This builds `lib/index.fl` as `generated/index.js` with declarations and a source map. The settings object is separate from the `floe` condition in package exports. A string-valued `floe` entry remains a package entry point.

| Setting | Highest priority first |
| --- | --- |
| Input | Explicit path, `floe.source`, local `tsconfig.json` `compilerOptions.rootDir`, existing `src/`, package root |
| Output | `--out-dir`, `floe.outDir`, `.floe/` |
| Output paths relative to | `--root-dir`, `floe.rootDir`, otherwise the selected directory (file parent) for JS or the project root for TS |
| Format | `--emit`, `floe.emit`, `ts` (or choose `js` for deployable ESM) |

Package paths must stay inside the package and cannot contain `..`. The configured output cannot be the package root. With no input path, relative flags use the package root. With an explicit input path, Floe uses the current directory for paths and settings; it can check a tree of packages this way. File-only modes (`--module-json`, `--emit-stdout`) still require an input and always produce TypeScript.

Only a directly declared local `rootDir` selects sources. Shared configs still supply type information and aliases. TypeScript’s `outDir` and `noEmit` apply to `tsc` only. Restart watch to change the selected source, output or emit mode. Use `floe doctor` to inspect these choices without writing files.

To replace a per-file generation script, set `"floe":{"source":"src/floe","rootDir":"src/floe","outDir":"src/generated"}`. Both `floe build` and `floe watch` then generate `src/generated/orders.ts` from `src/floe/orders.fl`. Unlike `source`, `floe.rootDir` only changes output paths. It must contain the inputs. Reserve that output directory for the compiler; keep handwritten adapters beside it.

Repeated standalone builds reuse checked modules and emission for selected closed
Floe-only graphs, even alongside unrelated TypeScript files. A fully annotated
function-body edit rebuilds that module without rechecking its importers;
interface changes invalidate dependent modules.
Configuration, package metadata and resolution changes invalidate reuse.
Mixed TypeScript, ambient declarations and uncertain graphs use conservative
rebuilding. Unchanged generated files retain their timestamps, missing owned
outputs are restored, and failed builds preserve the last successful output.
Delete `.floe/cache` to discard incremental state.

## Package imports and deployment

Standalone and library starters map `#floe/*` in their own `package.json`. For an existing ESM package with `"type": "module"`, preview `floe add imports --dry-run`, check `floe.outDir` in `package.json` (defaults to `dist/`), then run `floe add imports` and `floe build`. With the defaults, `src/ice.fl` is available as `#floe/ice`. Use NodeNext, Node16 or bundler resolution in TypeScript. No `paths` entry or loader is needed.

In a monorepo, configure each consuming package separately. Use public package exports for calls across packages. Ship the application's `package.json`, entry point, JavaScript output and runtime dependencies together. Test that copy outside the workspace: a workspace link can mask a missing dependency. Don't ship `.floe/`. For Vite, React and TanStack starters keep TypeScript output and import `.fl` directly instead.

If Node reports `ERR_PACKAGE_IMPORT_NOT_DEFINED`, inspect the nearest package manifest to the caller. For a missing file, compare `floe doctor` with the import target and rebuild without one-off output flags. If the add command reports a conflict, keep the existing mapping until its callers have migrated. Never redirect a CommonJS package by changing its module type without reviewing its existing JavaScript.

## Generated interop helpers

Helpers are opt-in compiler output, not an installed runtime package. Set
`"floe": { "emit": "js", "outDir": "dist", "emitHelpers": true }` to emit
`dist/floe-helpers.js` and `dist/floe-helpers.d.ts` from build and watch.
`emitHelpers` defaults to `false` and must be a boolean. TypeScript-only output,
check and bundler no-write requests do not emit helpers. Builds never edit the
source manifest. Output ownership protects existing files and preserves the last
successful build on failure; disabling helpers removes only owned helper files
on the next successful build. Unchanged helpers retain their timestamps.

For an ESM library with an existing subpath exports map, run:

```sh
floe config helpers --dry-run
floe config helpers
floe build
```

Setup enables JS helpers and adds only `./helpers`, using the configured output
directory. It preserves root exports (including condition order and `floe`),
other subpaths and `files` rules. An occupied subpath, legacy export shape or
uncertain packaging rule requires a manual edit instead; no restrictive exports
map is introduced into a legacy package. Include the output directory in `files`
when using an allowlist, and verify both artifacts with `npm pack --dry-run`.
For example:

```json
{
  "type": "module",
  "floe": { "emit": "js", "outDir": "dist", "emitHelpers": true },
  "exports": {
    ".": { "types": "./dist/index.d.ts", "import": "./dist/index.js" },
    "./helpers": { "types": "./dist/floe-helpers.d.ts", "import": "./dist/floe-helpers.js" }
  },
  "files": ["dist"]
}
```

Helpers are never re-exported from the main entry. `floe doctor` warns about
missing/stale mappings, including after changing `outDir` or disabling helpers.
Update exports manually when changing output directories. Apps without a package
API can skip setup and import `./dist/floe-helpers.js` directly.

Replace one TypeScript implementation at a time, keeping its callers typed:

```ts
import { loadUser } from "@acme/users";
import { matchResult, unwrapOr, matchTag } from "@acme/users/helpers";
// Or: import { matchResult, unwrapOr } from "./dist/floe-helpers.js";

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
Use `fromNullable` to deliberately collapse null to absence; in Floe this is
`Option.fromNullable`. Generated helpers are opt-in local ESM exports, not a runtime package.
Do not use Option
helpers to interpret `Settable`: use explicit `=== null` and `=== undefined`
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

Use `floe.config.fl` or `floe.jsonc` for optional runtime configuration. If both exist in the same directory, Floe uses `floe.config.fl` and warns that it ignored `floe.jsonc`. An invalid native file still fails validation. Run `floe env` to check which file was selected. Floe does not load `floe.json` or `floe.config.ts`.

Start with `floe config init --runtime browser` for native Floe or add `--jsonc` for JSONC. Omit `--runtime` for portable `es`. Run `floe config validate` to check inheritance and `floe config show` to inspect all resolved environments.

Initialization never replaces an existing configuration. Edit the existing file and validate it instead. For a close misspelling such as `"browesr"`, validation and the editor suggest `"browser"` without changing the file.

### Native Floe configuration

```floe
import { defineConfig } from "floe/config"

const server = "bun"
const config = defineConfig({
    environments: { server: server, client: "browser" },
})

export default config
```

`floe.config.fl` is a special file, not an application module. `floe/config` is built in: there is nothing to install. Floe reads strings, arrays, records and earlier `const` bindings without executing code. Other calls, dynamic values and imports are not allowed. Bind the result of `defineConfig` before exporting it. Use `floe env` to inspect the selected file and targets. The build does not emit the config.

### JSONC configuration

`floe.jsonc` accepts comments and trailing commas:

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

`types` accepts declaration package names (for example `"node"` for `@types/node`) and explicit relative paths to local `.d.ts` files (for example `"./types/app.d.ts"`). Local paths resolve relative to the config that declares them, including inherited configs. Dependencies must already be installed; Floe does not install declaration packages.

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

- `db.server.fl` selects the named `server` environment; `view.client.fl` selects `client`.
- `include` patterns use standard glob syntax (for example `src/client/**/*.fl`) relative to the owning package, not the config's directory. Absolute paths, `..` segments and backslashes are rejected.
- A file without a matching suffix or include rule is shared across all configured environments.
- Multiple matching include environments are an error. A suffix and include rule that select different environments are also an error.

Run `floe env src/db.server.fl` to see which rule selected the file, the active runtimes, declaration packages and export conditions. Without a path, `floe env` explains the current directory. Hover a runtime declaration in the editor to see its environment. Shared files offer only globals common to all their targets.

Shared means multiple execution targets, **not** a union of their globals. Each target must accept the file and agree on the types it exports. If an import reaches a module that cannot run there, follow the shortest reported import chain. Move the runtime-dependent code behind a target-specific entry point. Type-only imports are exempt only when erased; side effects and re-exports still count.

Floe follows source it can resolve, including literal dynamic imports in TypeScript. Opaque packages and computed imports produce `W_RUNTIME` warnings without blocking a build. Missing dependencies and known runtime violations are errors. These checks do not narrow framework callbacks or guarantee that a client bundle contains no secrets.

### Discovery and inheritance

Floe searches for `floe.config.fl` or `floe.jsonc` up to the nearest enclosing `package.json` boundary. A workspace member does not implicitly inherit a parent or sibling package's runtime. Without a Floe config, existing TypeScript-based behavior is unchanged.

Explicit inheritance uses one relative `.jsonc` path:

```jsonc
{
  "extends": "../base.jsonc",
  "runtime": "browser",
  "types": ["./types/app.d.ts"],
}
```

An explicit `extends` may cross a package boundary. Child arrays replace the same inherited field; named environments merge by name. Keep the same shape when inheriting: switching between `runtime` and `environments` is a conflict. Inheritance cycles and conflicting settings are errors. `tsconfig.json` does not supply or inherit Floe runtime configuration.

## tsconfig.json

Standalone and library projects use a strict NodeNext `tsconfig.json` for the TypeScript consumer. For React, `floe init` configures the app’s project (`tsconfig.app.json` for Vite, `tsconfig.json` for TanStack Start). The same settings apply with `--workspace`. For a single-config React app, the relevant settings are:

```json
{
  "compilerOptions": {
    "target": "ES2022",
    "module": "ESNext",
    "moduleResolution": "bundler",
    "jsx": "react-jsx",
    "strict": true,
    "allowArbitraryExtensions": true,
    "rootDirs": ["./src", "./.floe/src"],
    "skipLibCheck": true
  },
  "include": ["src/**/*.ts", "src/**/*.tsx"]
}
```

Key settings:
- `jsx: "react-jsx"` - required for `.tsx` output from Floe JSX
- `strict: true` - matches Floe's strictness philosophy
- `moduleResolution: "bundler"` - works with Vite and modern bundlers

### `lib` and `types` without runtime configuration

The following legacy behavior applies only when no Floe config is selected. Configured projects use the [runtime profile and explicit declaration allowlist](#ambient-declarations-are-an-explicit-allowlist) instead.

Without a Floe runtime configuration, Floe reads `compilerOptions.lib` and `compilerOptions.types` to determine which globals are available:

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
    main.fl           # Entry point
    components/
      App.fl           # React components
      Button.fl
    utils/
      math.fl          # Utility functions
  tsconfig.json
  package.json
  vite.config.ts       # If using Vite
```

## Build Output

By default, `floe build` and `floe watch` output compiled files to a `.floe/` directory at the project root, mirroring the source tree:

```
src/main.fl    -> .floe/src/main.ts
src/App.fl     -> .floe/src/App.tsx    (if JSX detected)
```

The `.floe/` directory also contains `.d.fl.ts` type declarations so TypeScript can resolve `.fl` imports. Add `rootDirs` to your `tsconfig.json` to make this transparent:

```json
{
  "compilerOptions": {
    "allowArbitraryExtensions": true,
    "rootDirs": ["./src", "./.floe/src"]
  }
}
```

Add `.floe/` to your `.gitignore` -- it's a build artifact.

Use `--out-dir` to specify a different output directory:

```bash
floe build src/ --out-dir dist/
```

## package.json Scripts

For **Vite** projects (using `@floeorg/vite-plugin`):

```json
{
  "scripts": {
    "dev": "vite",
    "build": "floe build src/ && vite build",
    "check": "floe check src/"
  }
}
```

For **Node / backend** projects (using `@floeorg/register`):

```json
{
  "scripts": {
    "dev": "floe watch src/ & node --import @floeorg/register src/app.ts",
    "build": "floe build src/",
    "check": "floe check src/"
  }
}
```

## Integrations

| Package | Runtime | What it does |
|---|---|---|
| [`@floeorg/vite-plugin`](https://www.npmjs.com/package/@floeorg/vite-plugin) | Vite | Transforms `.fl` files in the Vite pipeline with HMR |
| `@floeorg/bun-plugin` | Bun | Loads `.fl` imports in the runtime and bundler |
| [`@floeorg/register`](https://www.npmjs.com/package/@floeorg/register) | Node, tsx | Resolves `.fl` imports via `.floe/` at runtime |

The Node loader reads `.floe/` from `floe watch` or `floe build`. Bun, Vite and esbuild compile from source using the project-local CLI or `floe` on PATH.

## npm Interop

Floe resolves npm modules using your project's `tsconfig.json` and `node_modules`. No additional configuration is needed.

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
