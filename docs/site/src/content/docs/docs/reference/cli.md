---
title: CLI Reference
---

The Floe compiler is a single binary called `floe`.

## Local Linux packages

On Linux x64 (glibc), run `bun install --frozen-lockfile` and `bun run dist:verify` from the repository. This builds the locked release binary and tests the tarballs without publishing. Copy `dist/linux-x64/` to the consuming machine, check `sha256sum -c SHA256SUMS` inside that directory, then install the exact CLI tarball with Bun:

```bash
bun add -d ./linux-x64/cli-0.2.0-privfloe.1.tgz
bunx --no-install floe --version
```

The fork candidate is `0.2.0-privfloe.1`. Keep `@floeorg/*` import names, but do not mix these private tarballs with public alpha packages. Keep the previous verified archive set and lockfile together for rollback; switch back to the previous built application before rebuilding.

The CLI tarball contains a standalone executable, Floe's license and third-party notices. No Rust toolchain is required to run it. For local plugins install the matching core and plugin tarballs together; use a Bun `overrides` entry for `@floeorg/core` pointing at the local core tarball to avoid registry resolution. Commit the consumer lockfile. These are local artifacts, not a public release.

## Commands

### `floe build`

Compile `.fl` files to TypeScript.

```bash
# Compile a single file
floe build src/main.fl

# Compile a directory
floe build src/

# Specify output directory
floe build src/ --out-dir dist/
```

The default `--emit ts` writes checked `.ts` or `.tsx` for bundlers through the
Oxc target, with an inline source map back to `.fl` and `.d.fl.ts` declarations.
Generated bodies do not use `@ts-nocheck`.

`floe build` checks all input files before writing TypeScript or declarations. If compilation fails, it exits non-zero and leaves any previous build untouched. Check the exit status before using existing output.

`--emit-stdout` and `floe build -` print no TypeScript on failure. Bun, Vite and esbuild use `floe build --module-json <file>` for one checked module with an inline source map and its Floe dependencies. This mode writes no build files. Run `floe build` separately for declarations.

#### Checked Oxc target

Oxc is the only TypeScript/TSX target and is used by default. Explicit
`--backend oxc` remains accepted; `--backend legacy` is not supported.
Unsupported lowering reports a diagnostic rather than falling back to another
emitter.

Native Floe checking defines the public export surface. Embedded TSRS checks the
generated TypeScript and emits the authoritative declarations; Oxc isolated
declarations are not used. No external `tsrs` or `tsgo` executable is needed.
Give exported functions explicit return types. Use official `tsc --strict` for an
independent check; use a bundler that composes input source maps when lowering
TypeScript to JavaScript.

#### Prebuilt JavaScript

```bash
floe build src/ --emit js --out-dir dist/
```

For `src/math.fl`, publish `dist/src/math.js`, `math.js.map` and `math.d.ts`.
Use an ESM package (`"type": "module"`). Relative imports name `.js` files,
including reachable local TypeScript dependencies. Package imports stay external.
The deployment build checks the generated and local TypeScript together. Consumers
need neither Floe nor a TypeScript loader. Use a directory build to publish a package.

Keep `.floe-manifest.json` in the output directory between builds. A successful
build removes obsolete files it owns in the rebuilt scope, not unrelated files.
The compiler refuses to overwrite untracked or manually edited output. If upgrading
from an older compiler, choose a fresh output directory or move old generated files
aside first. Generated expression source maps locate diagnostics in Floe source.

### `floe check`

Type-check files without generating output.

```bash
floe check src/
floe check src/main.fl
```

`floe check` exits non-zero when any file reported an error, and zero when the files hold only warnings.

### `floe fmt`

Format `.fl` files in place.

```bash
floe fmt src/
floe fmt src/main.fl
```

`floe fmt` keeps comments with their code. It skips files that fail to parse or would lose comments. Editors can request formatting through the language server. The server offers an edit only when formatting is stable and changes nothing except whitespace and optional trailing commas. Format on save is an editor preference.

The formatter enforces a canonical style. Notable conventions:
- Blank line before the final expression in multi-statement blocks (visually separates the return value)
- Named arg punning (`name: name` becomes `name:`)
- Consistent spacing around operators

### `floe test`

Run inline test blocks.

```bash
floe test src/
floe test src/math.fl
```

Discovers all `test` blocks in `.fl` files, compiles them in test mode, and executes the generated TypeScript with [Bun](https://bun.sh/).

### `floe watch`

Run an initial checked Oxc build, then rebuild the requested file or directory when project sources, declarations, JSON configuration or Bun locks change. Watch uses the same embedded TSRS declaration emission as `floe build`. A successful rebuild removes owned output for deleted sources. If compilation fails, the last successful output stays in place.

```bash
floe watch src/
floe watch src/ --out-dir dist/
```

This is the recommended way to develop with Floe. Run it alongside your dev server (Vite, wrangler, node, bun, etc.) -- any tool that handles TypeScript picks up the compiled output from `.floe/` automatically.

### `floe init`

Scaffold a new Floe project.

```bash
# In current directory
floe init

# In a new directory
floe init my-app
```

Creates:
- `src/main.fl` - sample Floe file
- `tsconfig.json` - TypeScript configuration

### `floe lsp`

Start the language server on stdin/stdout.

```bash
floe lsp
```

Used by editor extensions. You don't typically run this directly.

## Exit Codes

| Code | Meaning |
|------|---------|
| 0 | Success |
| 1 | Compilation error (parse or type error) |
| 2 | File not found or I/O error |

## Environment

| Variable | Description |
|----------|-------------|
| `FLOE_FILENAME` | Override the filename shown in diagnostics |
