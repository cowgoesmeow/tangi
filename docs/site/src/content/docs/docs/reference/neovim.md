---
title: Neovim
---

Floe ships as a Neovim plugin, `floe.nvim`, that configures filetype detection, LSP, and tree-sitter highlighting in one step.

## Install

Using [lazy.nvim](https://github.com/folke/lazy.nvim):

```lua
{
  "floeorg/floe",
  dir = vim.fn.stdpath("data") .. "/lazy/floe/editors/neovim",
  opts = {},
  main = "floe",
  ft = "floe",
  dependencies = { "nvim-treesitter/nvim-treesitter" },
}
```

Using [packer.nvim](https://github.com/wbthomason/packer.nvim):

```lua
use({
  "floeorg/floe",
  rtp = "editors/neovim",
  config = function()
    require("floe").setup({})
  end,
  requires = { "nvim-treesitter/nvim-treesitter" },
})
```

Using [vim-plug](https://github.com/junegunn/vim-plug):

```vim
Plug 'floeorg/floe', { 'rtp': 'editors/neovim' }

lua require('floe').setup({})
```

The plugin lives under `editors/neovim/` inside the main Floe repository, so the plugin-manager specs above pin `rtp` / `dir` to that subdirectory.

`setup({})` replaces all of the manual steps that were previously required (filetype registration, LSP autocmd, tree-sitter parser configuration, query files, `:TSInstall`).

## Configuration

All options are optional:

```lua
require("floe").setup({
  cmd = { "floe", "lsp" },              -- command that starts the LSP
  root_markers = { "floe.config.fl", "floe.jsonc", "package.json", "bun.lock", "bun.lockb", ".git" },
  auto_install_parser = true,            -- run :TSInstall floe on first .fl open
  on_attach = nil,                       -- function(client, bufnr) for keymaps
  capabilities = nil,                    -- override LSP capabilities (e.g. nvim-cmp)
})
```

### Dev builds

Point `cmd` at a locally built compiler:

```lua
require("floe").setup({
  cmd = { "/path/to/floe/target/debug/floe", "lsp" },
})
```

### Dependency changes

On Linux, Neovim disables recursive file watching by default. To refresh diagnostics after editing a dependency outside the current buffer, add `capabilities = { workspace = { didChangeWatchedFiles = { dynamicRegistration = true } } }` to `setup`. Large workspaces can use many file watches. If watching is unavailable, edit the importing buffer to refresh it.

### Completion

Check `:checkhealth vim.lsp` for the actual `floe lsp` command. Upgrading the parser does not upgrade the server. Try `le`, `Array.`, `from "./` in an import, or `<div cla`. Use `<C-x><C-o>` in Insert mode to request completion manually. For automatic menus use a completion frontend such as blink.cmp with its `lsp` source, or Neovim's `vim.lsp.completion.enable` with `autotrigger = true`. Blink blocks spaces by default; type the first attribute letter or press `<C-Space>` after a tag.

### Integrating with nvim-cmp

```lua
require("floe").setup({
  capabilities = require("cmp_nvim_lsp").default_capabilities(),
  on_attach = function(_, bufnr)
    vim.keymap.set("n", "K", vim.lsp.buf.hover, { buffer = bufnr })
    vim.keymap.set("n", "gd", vim.lsp.buf.definition, { buffer = bufnr })
  end,
})
```

## Tree-sitter parser

### nvim-treesitter master branch (legacy)

`:TSInstall floe` — floe.nvim registers the parser config and, when `auto_install_parser = true`, runs the installer on first open.

### nvim-treesitter main branch (v1.x — current LazyVim default)

`nvim-treesitter` v1.x only installs parsers from its upstream registry. Until floe is accepted upstream, build the parser yourself and drop it on your runtime path:

```bash
cd <floe-repo>/editors/tree-sitter-floe
cc -shared -fPIC -I src -o ~/.local/share/nvim/site/parser/floe.so src/parser.c
```

floe.nvim detects the parser on the runtime path and attaches tree-sitter highlighting via `vim.treesitter.start` — no further configuration required.

## Health check

Run `:checkhealth floe` to verify your setup. It reports the status of the `floe` binary, filetype registration, highlight queries on the runtime path, and the tree-sitter parser.
## Format on save


Add this callback to `require("floe").setup({ ... })`. It waits for the Floe formatter before writing the buffer. Incomplete code stays untouched, and formatting preserves comments.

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


## Features

All LSP features work out of the box:

- **Diagnostics** - inline errors and warnings
- **Hover** (`K`) - type signatures and documentation
- **Signature help** (`vim.lsp.buf.signature_help()`) - parameter hints for imported TypeScript functions
- **Completions** (`<C-x><C-o>`) - symbols, keywords, pipe-aware autocomplete
- **Go to Definition** (`gd`)
- **Find References** (`gr`)
- **Document Symbols** - works with Telescope, fzf-lua, etc.
- **Quick Fix** - auto-insert return types on exported functions
- **Syntax highlighting** via tree-sitter

## Requirements

- `floe` on your `$PATH`
- Neovim 0.9+
- [nvim-treesitter](https://github.com/nvim-treesitter/nvim-treesitter)
