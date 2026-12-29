---
title: Installation
---

:::caution[Experimental]
Tangi is pre-1.0 software. The compiler may have bugs, and the language syntax, compiler output, and public APIs can change between releases. Pin the compiler version in CI and in any `package.json` that depends on `@tangilang/*` packages.
:::

## Install the Compiler

From a Tangi source checkout, run `cargo install --locked --path crates/tangi-cli` and check `tangi --version`.

Once your version appears in [Tangi releases](https://github.com/cowgoesmeow/tangi-releases/releases), pin it with [mise](https://mise.jdx.dev/getting-started.html). For example, for 0.39.0:

```bash
mise use github:cowgoesmeow/tangi-releases@0.39.0
mise exec -- tangi --version
```

Commit `mise.toml` so the rest of the team can run `mise install`. Use a release number without the leading `v`. Binary targets are Linux x64 and ARM64 (glibc) and Windows x64.

### Prerequisites

- [Bun](https://bun.sh/) for workspace package management and Bun/portable-default tests (the workspace pins 1.4.5). Node-profile tests require Node, not Bun; browser/worker tests use the project's Playwright harness.
- [Node.js](https://nodejs.org/) 22+ for the Node toolchain
- [Rust](https://rustup.rs/) 1.100.1 (pinned for source builds)

## Create a Project

```bash
tangi init my-app
cd my-app
bun install
bun run test
bun run start
```

Read `integration.md` in the generated app. Choose `--template library` for an ESM library, `--template react` for Vite or `--template tanstack` for Start. Add `--workspace` to any template inside a Bun workspace. In that case run `bun install` at the root before running scripts in the member. For React apps run `bun run dev`. Preview changes to existing starters with `tangi add react --dry-run` or `tangi add tanstack --dry-run`.

Tangi embeds TSRS for TypeScript interop and declaration emission. You do not need to install an external `tsrs` or `tsgo` executable. To independently check generated TypeScript, use the official TypeScript compiler (`tsc`).

## Editor Setup

### VS Code

Use the [Tangi extension](../reference/vscode.md) for `.tg` files. Editor-managed compiler installations do not change your terminal’s `PATH`.

### Other Editors

Tangi includes an LSP server. Start it with:

```bash
tangi lsp
```

Any editor with LSP support can connect to it.

### Safe refactoring

Rename follows resolved Tangi bindings across open buffers and closed project files, preserving explicit local aliases. It rejects names already present in affected files rather than risking capture. Foreign exports cannot be renamed; their explicit local aliases can.
Renames follow unaliased re-export chains through barrels. Explicit re-export aliases keep their public spelling; rename the original declaration rather than a downstream import of that alias. Ambiguous or cyclic export bindings are refused.

Request `source.organizeImports` to sort adjacent bound imports by module path. Comments and bare side-effect imports are order barriers; imports and their specifiers are not deleted.

Editors supporting `workspace/willRenameFiles` can update relative imports when files or directories move, including imports inside moved files. Tangi returns edits without moving or writing files. Workspace folders and projects containing open buffers define the search scope; dependency, build and hidden version-control directories are excluded. Fix syntax errors before workspace refactoring. Version-aware clients receive buffer-version guards; changed inputs detected during a request require a retry.
Moves that cannot preserve deployment runtime module identity are rejected, including new Tangi modules shadowing existing JavaScript imports.
Relative re-exports and configured foreign relative imports are included. File extensions remain explicit when shortening the path would resolve to another module.
Runtime `.js` specifiers remain `.js` when they resolve to TypeScript source, even alongside stale JavaScript output. Moving another module into a conflicting path can make an otherwise unchanged import explicit to preserve its original target.


## Next Steps

- [Write your first program](/docs/guide/first-program)
- [Set up Vite integration](/docs/reference/vite)
