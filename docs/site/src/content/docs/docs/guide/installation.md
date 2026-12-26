---
title: Installation
---

:::caution[Experimental]
Floe is pre-1.0 software. The compiler may have bugs, and the language syntax, compiler output, and public APIs can change between releases. Pin the compiler version in CI and in any `package.json` that depends on `@floeorg/*` packages.
:::

## Install the Compiler

Use [mise](https://mise.jdx.dev/getting-started.html) to pin the fork's CLI in your project. Run these commands in the project directory:

```bash
mise use github:cowgoesmeow/floe-releases@0.8.0-privfloe.1
mise exec -- floe --version
```

This example uses a published version and prints `floe 0.8.0-privfloe.1`.
Commit the resulting `mise.toml`. On another machine run `mise install`.
Activate mise in your shell or prefix commands with `mise exec --`.

To upgrade, replace the version in `mise use` with a version from the
[fork releases](https://github.com/cowgoesmeow/floe-releases/releases), without the leading `v`.
To roll back, run the same command with the previous version and verify it again.

The supported downloads are Linux x64 and ARM64 (glibc) and Windows x64.
The macOS archives for `0.4.0-privfloe.2` were a one-time release and are not notarized.

### From Source

With access to the private fork, run `cargo install --locked --path crates/floe-cli`
from its checkout. Use `mise exec -- floe --version` to check the pinned binary
instead of a separate Cargo installation.

### Prerequisites

- [Bun](https://bun.sh/) for workspace package management and Bun/portable-default tests (the workspace pins 1.4.5). Node-profile tests require Node, not Bun; browser/worker tests use the project's Playwright harness.
- [Node.js](https://nodejs.org/) 22+ for the Node toolchain
- [Rust](https://rustup.rs/) 1.100.1 (pinned for source builds)

## Create a Project

```bash
floe init my-app
cd my-app
bun install
bun run test
bun run start
```

Read `integration.md` in the generated app. Choose `--template library` for an ESM library, `--template react` for Vite or `--template tanstack` for Start. Add `--workspace` to any template inside a Bun workspace. In that case run `bun install` at the root before running scripts in the member. For React apps run `bun run dev`. Preview changes to existing starters with `floe add react --dry-run` or `floe add tanstack --dry-run`.

Floe embeds TSRS for TypeScript interop and declaration emission. You do not need to install an external `tsrs` or `tsgo` executable. To independently check generated TypeScript, use the official TypeScript compiler (`tsc`).

## Editor Setup

### VS Code

Install [Floe (Private Fork) on Open VSX](https://open-vsx.org/extension/cowgoesmoo/floe), open a `.fl` file in a trusted folder and choose **Install compiler** if prompted. Editor-managed installations do not change your terminal's `PATH`. The original [GitHub VSIX](https://github.com/cowgoesmeow/floe-releases/releases) needs a separately installed CLI.

### Other Editors

Floe includes an LSP server. Start it with:

```bash
floe lsp
```

Any editor with LSP support can connect to it.

### Safe refactoring

Rename follows resolved Floe bindings across open buffers and closed project files, preserving explicit local aliases. It rejects names already present in affected files rather than risking capture. Foreign exports cannot be renamed; their explicit local aliases can.
Renames follow unaliased re-export chains through barrels. Explicit re-export aliases keep their public spelling; rename the original declaration rather than a downstream import of that alias. Ambiguous or cyclic export bindings are refused.

Request `source.organizeImports` to sort adjacent bound imports by module path. Comments and bare side-effect imports are order barriers; imports and their specifiers are not deleted.

Editors supporting `workspace/willRenameFiles` can update relative imports when files or directories move, including imports inside moved files. Floe returns edits without moving or writing files. Workspace folders and projects containing open buffers define the search scope; dependency, build and hidden version-control directories are excluded. Fix syntax errors before workspace refactoring. Version-aware clients receive buffer-version guards; changed inputs detected during a request require a retry.
Moves that cannot preserve deployment runtime module identity are rejected, including new Floe modules shadowing existing JavaScript imports.
Relative re-exports and configured foreign relative imports are included. File extensions remain explicit when shortening the path would resolve to another module.
Runtime `.js` specifiers remain `.js` when they resolve to TypeScript source, even alongside stale JavaScript output. Moving another module into a conflicting path can make an otherwise unchanged import explicit to preserve its original target.


## Next Steps

- [Write your first program](/docs/guide/first-program)
- [Set up Vite integration](/docs/reference/vite)
