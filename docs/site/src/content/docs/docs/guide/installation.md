---
title: Installation
---

:::caution[Experimental]
Floe is pre-1.0 software. The compiler may have bugs, and the language syntax, compiler output, and public APIs can change between releases. Pin the compiler version in CI and in any `package.json` that depends on `@floeorg/*` packages.
:::

## Install the Compiler

Floe ships as a single prebuilt binary called `floe`. The install script detects your OS and architecture and drops the binary into `~/.local/bin`:

```bash
curl -fsSL https://raw.githubusercontent.com/floeorg/floe/main/install.sh | sh
```

Pin a specific version with `FLOE_VERSION`, or pick a different install directory with `INSTALL_DIR`:

```bash
curl -fsSL https://raw.githubusercontent.com/floeorg/floe/main/install.sh \
  | FLOE_VERSION=v0.5.4 INSTALL_DIR=/usr/local/bin sh
```

Supported targets: macOS (arm64 + x86_64) and Linux (x86_64 + aarch64). On Windows, download the zip from the [latest release](https://github.com/floeorg/floe/releases/latest) and add the extracted directory to your `PATH`.

### From Source

If you already have Rust installed and want to hack on the compiler itself:

```bash
git clone https://github.com/floeorg/floe
cd floe
cargo install --path crates/floe-cli

# Verify
floe --version
```

### Prerequisites

- [Bun](https://bun.sh/) for package management and `floe test` (the workspace pins 1.4.5)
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

Install the **Floe** extension from the [VS Code marketplace](https://marketplace.visualstudio.com/) or [Open VSX](https://open-vsx.org/extension/floeorg/floe) -- search for "Floe". This gives you syntax highlighting, LSP diagnostics, hover types, completions, and code snippets.

### Other Editors

Floe includes an LSP server. Start it with:

```bash
floe lsp
```

Any editor with LSP support can connect to it.

## Next Steps

- [Write your first program](/docs/guide/first-program)
- [Set up Vite integration](/docs/reference/vite)
