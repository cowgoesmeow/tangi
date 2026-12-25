---
title: VS Code Extension
---

The Floe VS Code extension provides syntax highlighting, LSP integration, and code snippets.

## Installation

### From Open VSX

Install from [Open VSX](https://open-vsx.org/extension/floeorg/floe), or search for "Floe" in the VS Code extensions panel.

### From Source

```bash
bun install --frozen-lockfile
cd editors/vscode
bun run bundle
bunx --package @vscode/vsce@4.1.1 vsce package --no-dependencies
# Then install the .vsix file
```

## Features

### Syntax Highlighting

Full TextMate grammar for `.fl` files:
- Keywords (`let`, `match`, `type`, `typealias`, `for`, `trait`, `impl`, etc.)
- Operators (`|>`, `->`, `?`)
- JSX elements and attributes
- Template literals with interpolation
- Banned-keyword highlighting (visual warning for `const`, `var`, `function`, `fn`, `class`, etc. — `fn` is reserved and rejected with a "use `let`" error)

### Language Server

Full IDE features powered by `floe lsp`:

- **Diagnostics** - parse errors, type errors, unused variable/import warnings
- **Hover** - type signatures and documentation
- **Signature help** - generic TypeScript parameters and documentation at imported calls
- **Completions** - symbols, keywords, builtins, cross-file with auto-import
- **Pipe-aware autocomplete** - type `|>` and see functions that match the piped type
- **Go to Definition** - jump to symbol definitions across files
- **Find References** - find all usages of a symbol
- **Document Symbols** - outline view of functions, types, and constants
- **Quick Fix: Add return type** - auto-insert inferred return type on exported functions

Enable `"[floe]": { "editor.formatOnSave": true }` in VS Code settings for comment-preserving formatting. Save TypeScript changes before checking them from a Floe buffer.

In a named record literal such as `User { na }`, completion suggests missing
fields with their types and inserts `name: ` with the cursor ready for a value.
Already supplied fields (including shorthand fields and fields after the cursor)
are omitted. Suggestions follow the innermost named record in nested literals and
work before the closing brace has been typed. Completing an existing key preserves
its colon and value; value expressions and record spreads keep normal expression
completion.

The language server checks independent projects concurrently. Rapid edits discard
superseded results, while imported Floe changes and saved TypeScript changes
refresh dependent diagnostics. Requests following an edit or a saved dependency
change wait for that document's current analysis, not for unrelated projects.

### Snippets

| Prefix | Description |
|--------|-------------|
| `let` | Function declaration (def-form) |
| `efn` | Exported function |
| `afn` | Async function |
| `match` | Match expression |
| `matchr` | Match on Result |
| `matcho` | Match on Option |
| `type` | Record type |
| `union` | Union type |
| `comp` | React component |
| `imp` | Import statement |
| `pipe` | Pipe expression |
| `co` | Const declaration |
| `newtype` | Newtype wrapper |
| `opaque` | Opaque type |

## Configuration

| Setting | Description | Default |
|---------|-------------|---------|
| `floe.serverPath` | Path to the `floe` binary | `"floe"` |

## Troubleshooting

**Diagnostics not showing:** Make sure `floe` is installed and in your PATH. Check `floe.serverPath` in settings.

**Extension not activating:** Ensure the file has a `.fl` extension. The extension activates on the `floe` language ID.
