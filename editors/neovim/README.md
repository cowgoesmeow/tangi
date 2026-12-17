# floe.nvim

Neovim plugin for [Floe](https://floe.dev): filetype detection, LSP, and tree-sitter highlighting.

## Requirements

- Neovim 0.9+
- A matching `floe` binary on your `$PATH` (or set `cmd` below)
- A C compiler for tree-sitter highlighting

## Install

Load the plugin from your Floe checkout so the editor queries and parser stay in sync. In your Neovim configuration:

```lua
vim.opt.runtimepath:prepend("/path/to/floe/editors/neovim")
require("floe").setup({})
```

With lazy.nvim, use `{ dir = "/path/to/floe/editors/neovim", name = "floe", main = "floe", opts = {} }`.

## Configuration

All options are optional. Defaults:

```lua
require("floe").setup({
  cmd = { "floe", "lsp" },             -- command to start the LSP
  root_markers = { "floe.config.fl", "floe.jsonc", "package.json", "bun.lock", "bun.lockb", ".git" },
  auto_install_parser = true,           -- run :TSInstall floe on first .fl open
  on_attach = nil,                      -- function(client, bufnr) for keymaps
  capabilities = nil,                   -- override LSP capabilities (e.g. nvim-cmp)
})
```

### Dependency changes

Floe registers watchers for declarations, project files and Bun lockfiles. Neovim disables recursive watching by default on Linux. To refresh diagnostics without editing the importer, set `capabilities = { workspace = { didChangeWatchedFiles = { dynamicRegistration = true } } }` in `setup`. This can consume many file watches in large workspaces. Without registration, edit the Floe buffer to refresh dependencies.

### Dev builds

Point `cmd` at a local build:

```lua
require("floe").setup({
  cmd = { "/path/to/floe/target/debug/floe", "lsp" },
})
```

### Completion

Check `:checkhealth vim.lsp` for the actual `floe lsp` command. Upgrading the parser does not upgrade the server. Try `le`, `Array.`, `from "./` in an import, or `<div cla`. Use `<C-x><C-o>` in Insert mode to request completion manually. For automatic menus use a completion frontend such as blink.cmp with its `lsp` source, or Neovim's `vim.lsp.completion.enable` with `autotrigger = true`. Blink blocks spaces by default; type the first attribute letter or press `<C-Space>` after a tag.

### Integrate with nvim-cmp

```lua
require("floe").setup({
  capabilities = require("cmp_nvim_lsp").default_capabilities(),
  on_attach = function(_, bufnr)
    vim.keymap.set("n", "K", vim.lsp.buf.hover, { buffer = bufnr })
    vim.keymap.set("n", "gd", vim.lsp.buf.definition, { buffer = bufnr })
  end,
})
```

### Format on save

Set this `on_attach` in `require("floe").setup` to format only Floe buffers. Incomplete code stays untouched; comments are preserved.

```lua
on_attach = function(client, buf)
  vim.api.nvim_create_autocmd("BufWritePre", {
    buffer = buf,
    callback = function()
      vim.lsp.buf.format({ bufnr = buf, id = client.id, async = false })
    end,
  })
end,
```

From the checkout with the matching CLI on PATH, run `nvim --headless -u NONE -i NONE -l scripts/verify-editor.lua` (Neovim 0.11+). It opens a temporary package and tests real editor requests and saves.

## Tree-sitter parser

### nvim-treesitter master branch (legacy)

`:TSInstall floe` builds the sibling `editors/tree-sitter-floe` directory. With `auto_install_parser = true`, the plugin requests installation on first open if the parser is missing. Rebuild after grammar changes.

### Current nvim-treesitter or standalone Neovim

Build the bundled parser and put it on your runtime path:

```bash
cd <floe-repo>/editors/tree-sitter-floe
mkdir -p ~/.local/share/nvim/site/parser
cc -shared -fPIC -I src -o ~/.local/share/nvim/site/parser/floe.so src/parser.c
```

floe.nvim will auto-attach tree-sitter highlighting via `vim.treesitter.start` once the parser is available on the runtime path — no nvim-treesitter-specific configuration needed.

## Health check

Run `:checkhealth floe` to verify:

- `floe` is on `$PATH` and executable
- `.fl` filetype is registered
- highlight queries are on the runtime path
- tree-sitter parser is installed

## Features

- **Diagnostics** - parse and type errors shown inline
- **Hover** (`K`) - type signatures and documentation
- **Completions** - symbols, keywords, builtins, cross-file auto-import
- **Go to Definition** (`gd`)
- **Find References** (`gr`)
- **Rename** (`vim.lsp.buf.rename()`) respects local bindings and explicit aliases.
- **Formatting** (`vim.lsp.buf.format()`) applies stable edits that preserve tokens apart from optional trailing commas.
- **Document Symbols** - outline for Telescope / fzf-lua
- **Syntax highlighting** via tree-sitter

## Structure

```
editors/neovim/
├── lua/floe/
│   ├── init.lua          - setup() entry point
│   ├── filetype.lua      - .fl filetype registration
│   ├── lsp.lua           - LSP autocmd + vim.lsp.start
│   ├── treesitter.lua    - nvim-treesitter parser registration
│   └── health.lua        - :checkhealth floe
├── ftdetect/floe.lua     - fallback filetype registration
├── plugin/floe.lua       - loaded on startup (pre-setup filetype)
└── queries/floe/highlights.scm
```
