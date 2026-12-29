---
title: Neovim
---

## Install

With Tangi on your path and Neovim 0.11 or newer, close Neovim and run:

```sh
tangi install-neovim
tangi install-neovim --check
```

The CLI bundles the plugin, native parser and queries for Linux x64/ARM64 and Windows x64. Installation works offline, honors `NVIM_APPNAME` and leaves your configuration alone. Disable other Tangi plugins and remove any shadowing parser first. Open a `.tg` file, run `:checkhealth tangi`, type `Array.` and press `Ctrl-X Ctrl-O` for completion.

| Task | Commands |
|---|---|
| Format, import a missing name or annotate a binding | `:TangiFormat`, `:TangiImport`, `:TangiAnnotate` |
| List functions or inspect the running server | `:TangiFunctions`, `:TangiInfo`, `:TangiRestart` |
| Check, build or run saved tests | `:TangiCheck`, `:TangiBuild`, `:TangiTest`, `:TangiTestNearest` |
| Jump from a TypeScript import to Tangi | `:TangiDefinition` |
| Find TypeScript callers or view generated code at a Tangi export | `:TangiReferences`, `:TangiGenerated` |

For cross-language navigation, use a trusted project with Node and a local `typescript` dependency. Save the workspace and run `tangi build` first. The plugin leaves your key mappings and TypeScript language server alone.

In `init.lua`, set `vim.g.tangi_format_on_save = true` to opt in to formatting. Set `vim.g.tangi_lsp = false` if you manage the server yourself, `vim.g.tangi_navigation = false` to disable navigation or `vim.g.tangi_executable` to an absolute CLI path.

After switching compiler versions, rerun `tangi install-neovim` and restart the editor. To roll back to 0.28, run `tangi uninstall-neovim` **before** switching binaries and restore your old plugin. If the CLI reports local edits, move the package aside before retrying.

## Configuration

All options are optional:

```lua
require("tangi").setup({
  cmd = { "tangi", "lsp" },              -- command that starts the LSP
  root_markers = { "tangi.config.tg", "tangi.jsonc", "package.json", "bun.lock", "bun.lockb", ".git" },
  on_attach = nil,                       -- function(client, bufnr) for keymaps
  capabilities = nil,                    -- override LSP capabilities (e.g. nvim-cmp)
})
```

### Dev builds

Point `cmd` at a locally built compiler:

```lua
require("tangi").setup({
  cmd = { "/path/to/tangi/target/debug/tangi", "lsp" },
})
```

### Dependency changes

On Linux, Neovim disables recursive file watching by default. To refresh diagnostics after editing a dependency outside the current buffer, add `capabilities = { workspace = { didChangeWatchedFiles = { dynamicRegistration = true } } }` to `setup`. Large workspaces can use many file watches. If watching is unavailable, edit the importing buffer to refresh it.

### Completion

Check `:checkhealth vim.lsp` for the actual `tangi lsp` command. Upgrading the parser does not upgrade the server. Try `le`, `Array.`, `from "./` in an import, or `<div cla`. Use `<C-x><C-o>` in Insert mode to request completion manually. For automatic menus use a completion frontend such as blink.cmp with its `lsp` source, or Neovim's `vim.lsp.completion.enable` with `autotrigger = true`. Blink blocks spaces by default; type the first attribute letter or press `<C-Space>` after a tag.

### Integrating with nvim-cmp

```lua
require("tangi").setup({
  capabilities = require("cmp_nvim_lsp").default_capabilities(),
  on_attach = function(_, bufnr)
    vim.keymap.set("n", "K", vim.lsp.buf.hover, { buffer = bufnr })
    vim.keymap.set("n", "gd", vim.lsp.buf.definition, { buffer = bufnr })
  end,
})
```

## Source checkout alternative

Instead of installing a managed copy, add `editors/neovim` from the matching checkout to your runtime path and call `require("tangi").setup({})`. On Linux, run `:TangiUpdateParser` to compile the sibling grammar with `cc`, then restart the editor. Do not mix the two installation methods.

## Health check

Run `:checkhealth tangi` in the actual editor session. It compares exact CLI, plugin and running LSP versions and exercises the loaded parser and highlight queries on `use`, `collect`, `type`, `opaque` and `assert`. A stale parser or query fails the keyword-capture check. Parser release version is reported as **unknown** (tree-sitter does not expose it); ABI and verified syntax compatibility are reported separately. Missing components are **absent**, missing version metadata is **unknown**, and mismatches are **stale**.

`tangi doctor --editors` probes a clean Neovim runtime without loading user configuration. Use the in-session health check for the active parser and server.

If the clean probe can load a parser but cannot see the plugin's highlight queries, syntax compatibility is **unknown**, not stale. Configure the plugin in your editor and use its in-session health check.
## Format on save

Set `vim.g.tangi_format_on_save = true` before loading the plugin.

## Features

Save project buffers before using `:TangiCheck`, `:TangiBuild`, `:TangiTest` or `:TangiTestNearest`. Test Nearest requires a unique name in the file. Source diagnostics populate quickfix on 0.31 or later. Older compilers show plain task output. Use `:cnext` and `:cprev` to jump between locations.

All LSP features work out of the box:

- **Diagnostics** - inline errors and warnings
- **Hover** (`K`) - type signatures and documentation
- **Signature help** (`vim.lsp.buf.signature_help()`) - parameter hints for Tangi, standard library and imported TypeScript functions
- **Completions** (`<C-x><C-o>`) - symbols, keywords, pipe-aware autocomplete
- **Go to Definition** (`gd`)
- **Find References** (`gr`) - includes closed project files
- **Document Symbols** - works with Telescope, fzf-lua, etc.
- **Quick Fix** - auto-insert return types on exported functions
- **Syntax highlighting** via tree-sitter

## Requirements

- `tangi` on your `$PATH`
- Neovim 0.11+
