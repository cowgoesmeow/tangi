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
| Output paths relative to | `--root-dir`, otherwise the selected directory (file parent) for JS or the project root for TS |
| Format | `--emit`, `floe.emit`, `ts` (or choose `js` for deployable ESM) |

Package paths must stay inside the package and cannot contain `..`. The configured output cannot be the package root. With no input path, relative flags use the package root. With an explicit input path, Floe uses the current directory for paths and settings; it can check a tree of packages this way. File-only modes (`--module-json`, `--emit-stdout`) still require an input and always produce TypeScript.

Only a directly declared local `rootDir` selects sources. Shared configs still supply type information and aliases. TypeScript’s `outDir` and `noEmit` apply to `tsc` only. Restart watch to change the selected source, output or emit mode. Use `floe doctor` to inspect these choices without writing files.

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

### `lib` and `types` - controlling globals

Floe reads `compilerOptions.lib` and `compilerOptions.types` to determine which globals are available:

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
