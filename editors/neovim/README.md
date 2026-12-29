# tangi.nvim

Neovim plugin for [Tangi](https://tangi.cowgoesmoo.org): filetype detection, LSP, and tree-sitter highlighting. Tangi 0.40.0 is an unpublished release candidate; use a local build until release artifacts are available.

## Neovim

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

CLI tasks run at the nearest package root, falling back to the nearest tsconfig or file directory, not the editor's current directory. Save modified project buffers first. Source failures populate quickfix with structured file, line and byte-column locations; use `:cnext`, `:cprev` or Enter to navigate. Other failures are shown as notifications. `:TangiTestNearest` requires a unique decoded test name in the file. Compilers before 0.31 show plain task output instead of source locations. Tasks, navigation and probes retain the arguments of a configured `cmd` such as `{ "mise", "exec", "--", "tangi", "lsp" }`. An explicit `vim.g.tangi_executable` takes precedence; select the compiler matching your project pin.

In `init.lua`, set `vim.g.tangi_format_on_save = true` to opt in to formatting. Set `vim.g.tangi_lsp = false` if you manage the server yourself, `vim.g.tangi_navigation = false` to disable navigation or `vim.g.tangi_executable` to an absolute CLI path.

After switching compiler versions, rerun `tangi install-neovim` and restart the editor. When migrating from Floe 0.38.0-privfloe.1, run `floe uninstall-neovim` with the old binary before installing Tangi, and update any local plugin configuration from `floe` to `tangi`. If the CLI reports local edits, move the package aside before retrying.

## Source checkout alternative

Load the plugin from your Tangi checkout so the editor queries and parser stay in sync. In your Neovim configuration:

```lua
vim.opt.runtimepath:prepend("/path/to/tangi/editors/neovim")
require("tangi").setup({})
```

With lazy.nvim, use `{ dir = "/path/to/tangi/editors/neovim", name = "tangi", main = "tangi", opts = {} }`.

## Configuration

All options are optional. Defaults:

```lua
require("tangi").setup({
  cmd = { "tangi", "lsp" },             -- command to start the LSP
  root_markers = { "tangi.config.tg", "tangi.jsonc", "package.json", "bun.lock", "bun.lockb", ".git" },
  on_attach = nil,                      -- function(client, bufnr) for keymaps
  capabilities = nil,                   -- override LSP capabilities (e.g. nvim-cmp)
  icons = {},                          -- false to disable; { glyph = "T" } for ASCII
})
```

### File icons

Optional `nvim-tree/nvim-web-devicons` and `mini.icons` integrations register `.tg`
icons without loading or installing either provider. Configure your provider normally;
Tangi fills only missing entries after setup, on buffer entry, colorscheme changes,
and lazy.nvim's `User LazyLoad` event. For other lazy loaders, call
`require("tangi.icons").refresh()` after the provider's setup if an icon is needed
before the next buffer entry. Provider setup must finish before registration.

Existing devicons `tg` overrides (including strict extension lookup), mini.icons
`extension.tg` / `filetype.tangi`, filename overrides, styles and colors are preserved.
The default is a cyan Nerd Font cube; set `icons = { glyph = "T" }` without a Nerd
Font (font support cannot be detected automatically). mini.icons' `style = "ascii"`
continues to supply its own ASCII fallback. With no provider, editor defaults remain
unchanged. Set `icons = false` before registration to opt out. Already registered
provider entries are not removed when reconfiguring Tangi.

### Dependency changes

Tangi registers watchers for declarations, project files and Bun lockfiles. Neovim disables recursive watching by default on Linux. To refresh diagnostics without editing the importer, set `capabilities = { workspace = { didChangeWatchedFiles = { dynamicRegistration = true } } }` in `setup`. This can consume many file watches in large workspaces. Without registration, edit the Tangi buffer to refresh dependencies.

### Dev builds

Point `cmd` at a local build:

```lua
require("tangi").setup({
  cmd = { "/path/to/tangi/target/debug/tangi", "lsp" },
})
```

### Completion

Check `:checkhealth vim.lsp` for the actual `tangi lsp` command. Upgrading the parser does not upgrade the server. Try `le`, `Array.`, `from "./` in an import, or `<div cla`. Use `<C-x><C-o>` in Insert mode to request completion manually. For automatic menus use a completion frontend such as blink.cmp with its `lsp` source, or Neovim's `vim.lsp.completion.enable` with `autotrigger = true`. Blink blocks spaces by default; type the first attribute letter or press `<C-Space>` after a tag.

### Integrate with nvim-cmp

```lua
require("tangi").setup({
  capabilities = require("cmp_nvim_lsp").default_capabilities(),
  on_attach = function(_, bufnr)
    vim.keymap.set("n", "K", vim.lsp.buf.hover, { buffer = bufnr })
    vim.keymap.set("n", "gd", vim.lsp.buf.definition, { buffer = bufnr })
  end,
})
```

### Format on save

Set `vim.g.tangi_format_on_save = true` in `init.lua` to opt in.

From the checkout with the matching CLI on PATH, run `nvim --headless -u NONE -i NONE -l scripts/verify-editor.lua` (Neovim 0.11+). It opens a temporary package and tests real editor requests and saves.

## Tree-sitter parser (source installations only)

### nvim-treesitter master branch (legacy)

`:TSInstall tangi` builds the sibling `editors/tree-sitter-tangi` directory. Installation is explicit; opening a file never installs or updates a parser.

### Current nvim-treesitter or standalone Neovim

Build the bundled parser and put it on your runtime path:

```bash
cd <tangi-repo>/editors/tree-sitter-tangi
mkdir -p ~/.local/share/nvim/site/parser
cc -shared -fPIC -I src -o ~/.local/share/nvim/site/parser/tangi.so src/parser.c
```

tangi.nvim will auto-attach tree-sitter highlighting via `vim.treesitter.start` once the parser is available on the runtime path — no nvim-treesitter-specific configuration needed.

`:TangiUpdateParser` explicitly compiles the sibling grammar with `cc` and atomically installs it in Neovim's data directory. Restart Neovim afterward to unload an old grammar, then run `:checkhealth tangi`. Windows users must build a shared parser DLL manually. No user configuration is edited.

Before replacement, a fresh Neovim process validates ABI compatibility and keyword captures; failure preserves the installed parser. If an earlier runtime path shadows the destination, the command refuses to update and identifies the path to remove or reorder.

## Health check

Run `:checkhealth tangi` in your editor to compare exact CLI, plugin and running LSP versions, filetype and query registration, and the loaded parser's actual keyword captures. Missing components are absent, mismatches stale, and missing metadata unknown. A parser has no release version metadata: its version remains unknown while its ABI and syntax compatibility are checked independently.

`tangi doctor --editors` probes a clean Neovim runtime without a project or user config. Config-managed plugins may not be visible; another process's running LSP version is unknown. Use the in-session check for authoritative loaded state. Neither diagnostic installs anything.

A clean probe that cannot see configured highlight queries reports parser compatibility as unknown, not stale.

Release check: `bash scripts/verify-editors.sh /path/to/tangi` compiles a stale grammar in an isolated runtime, checks the explicit upgrade/restart path, verifies actual new keyword captures, and checks health with a real initialized Tangi LSP.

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
├── lua/tangi/
│   ├── init.lua          - setup() entry point
│   ├── filetype.lua      - .tg filetype registration
│   ├── lsp.lua           - LSP autocmd + vim.lsp.start
│   ├── treesitter.lua    - nvim-treesitter parser registration
│   └── health.lua        - :checkhealth tangi
├── ftdetect/tangi.lua     - fallback filetype registration
├── plugin/tangi.lua       - automatic setup unless already configured
└── queries/tangi/highlights.scm
```
