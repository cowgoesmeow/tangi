# floe.nvim

Neovim plugin for [Floe](https://floe.dev): filetype detection, LSP, and tree-sitter highlighting.

## Neovim

With Floe on your path and Neovim 0.11 or newer, close Neovim and run:

```sh
floe install-neovim
floe install-neovim --check
```

The CLI bundles the plugin, native parser and queries for Linux x64/ARM64 and Windows x64. Installation works offline, honors `NVIM_APPNAME` and leaves your configuration alone. Disable other Floe plugins and remove any shadowing parser first. Open a `.fl` file, run `:checkhealth floe`, type `Array.` and press `Ctrl-X Ctrl-O` for completion.

| Task | Commands |
|---|---|
| Format, import a missing name or annotate a binding | `:FloeFormat`, `:FloeImport`, `:FloeAnnotate` |
| List functions or inspect the running server | `:FloeFunctions`, `:FloeInfo`, `:FloeRestart` |
| Check, build or run saved tests | `:FloeCheck`, `:FloeBuild`, `:FloeTest`, `:FloeTestNearest` |
| Jump from a TypeScript import to Floe | `:FloeDefinition` |
| Find TypeScript callers or view generated code at a Floe export | `:FloeReferences`, `:FloeGenerated` |

For cross-language navigation, use a trusted project with Node and a local `typescript` dependency. Save the workspace and run `floe build` first. The plugin leaves your key mappings and TypeScript language server alone.

CLI tasks run at the nearest package root, falling back to the nearest tsconfig or file directory, not the editor's current directory. Save modified project buffers first. Source failures populate quickfix with structured file, line and byte-column locations; use `:cnext`, `:cprev` or Enter to navigate. Other failures are shown as notifications. `:FloeTestNearest` requires a unique decoded test name in the file. Compilers before 0.31 show plain task output instead of source locations. Tasks, navigation and probes retain the arguments of a configured `cmd` such as `{ "mise", "exec", "--", "floe", "lsp" }`. An explicit `vim.g.floe_executable` takes precedence; select the compiler matching your project pin.

In `init.lua`, set `vim.g.floe_format_on_save = true` to opt in to formatting. Set `vim.g.floe_lsp = false` if you manage the server yourself, `vim.g.floe_navigation = false` to disable navigation or `vim.g.floe_executable` to an absolute CLI path.

After switching compiler versions, rerun `floe install-neovim` and restart the editor. To roll back to 0.28, run `floe uninstall-neovim` **before** switching binaries and restore your old plugin. If the CLI reports local edits, move the package aside before retrying.

## Source checkout alternative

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

Set `vim.g.floe_format_on_save = true` in `init.lua` to opt in.

From the checkout with the matching CLI on PATH, run `nvim --headless -u NONE -i NONE -l scripts/verify-editor.lua` (Neovim 0.11+). It opens a temporary package and tests real editor requests and saves.

## Tree-sitter parser (source installations only)

### nvim-treesitter master branch (legacy)

`:TSInstall floe` builds the sibling `editors/tree-sitter-floe` directory. Installation is explicit; opening a file never installs or updates a parser.

### Current nvim-treesitter or standalone Neovim

Build the bundled parser and put it on your runtime path:

```bash
cd <floe-repo>/editors/tree-sitter-floe
mkdir -p ~/.local/share/nvim/site/parser
cc -shared -fPIC -I src -o ~/.local/share/nvim/site/parser/floe.so src/parser.c
```

floe.nvim will auto-attach tree-sitter highlighting via `vim.treesitter.start` once the parser is available on the runtime path — no nvim-treesitter-specific configuration needed.

`:FloeUpdateParser` explicitly compiles the sibling grammar with `cc` and atomically installs it in Neovim's data directory. Restart Neovim afterward to unload an old grammar, then run `:checkhealth floe`. Windows users must build a shared parser DLL manually. No user configuration is edited.

Before replacement, a fresh Neovim process validates ABI compatibility and keyword captures; failure preserves the installed parser. If an earlier runtime path shadows the destination, the command refuses to update and identifies the path to remove or reorder.

## Health check

Run `:checkhealth floe` in your editor to compare exact CLI, plugin and running LSP versions, filetype and query registration, and the loaded parser's actual keyword captures. Missing components are absent, mismatches stale, and missing metadata unknown. A parser has no release version metadata: its version remains unknown while its ABI and syntax compatibility are checked independently.

`floe doctor --editors` probes a clean Neovim runtime without a project or user config. Config-managed plugins may not be visible; another process's running LSP version is unknown. Use the in-session check for authoritative loaded state. Neither diagnostic installs anything.

A clean probe that cannot see configured highlight queries reports parser compatibility as unknown, not stale.

Release check: `bash scripts/verify-editors.sh /path/to/floe` compiles a stale grammar in an isolated runtime, checks the explicit upgrade/restart path, verifies actual new keyword captures, and checks health with a real initialized Floe LSP.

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
├── plugin/floe.lua       - automatic setup unless already configured
└── queries/floe/highlights.scm
```
