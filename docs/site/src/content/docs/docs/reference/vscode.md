---
title: VS Code Extension
---

The Floe VS Code extension provides syntax highlighting, LSP integration, and code snippets.

## Installation

### From Open VSX

Install [Floe (Private Fork)](https://open-vsx.org/extension/cowgoesmoo/floe) (`cowgoesmoo.floe`) for this fork. It is independent of the [official Floe extension](https://open-vsx.org/extension/floeorg/floe) (`floeorg.floe`). The original 0.26 GitHub VSIX uses `cowgoesmeow.privfloe`. Enable only one extension to avoid competing language servers.

### From a fork release

Download `floe-vscode-0.31.0-privfloe.1.vsix` and `SHA256SUMS` from the
[public downloads](https://github.com/cowgoesmeow/floe-releases/releases).
Verify the VSIX checksum before installing:

```bash
vsix=floe-vscode-0.31.0-privfloe.1.vsix
awk -v file="$vsix" '$2 == file { hash = $1; count++ }
  END { if (count != 1) exit 1; print hash "  " file }' SHA256SUMS |
  sha256sum --strict -c - && code --install-extension "./$vsix" --force
```

The 0.31 VSIX (`cowgoesmoo.floe` version `0.31.1`) targets `0.31.0-privfloe.1`. Open a `.fl` file in a trusted folder to start discovery. The extension checks an explicit path, project mise pin, compatible `PATH` compiler and verified editor cache, in order. Install missing pins with `mise install`. In Restricted Mode only syntax highlighting and snippets are available. If you installed a 1.x preview, switch to the release channel and install 0.31.1 explicitly or use the `--force` command above.

When prompted, choose **Install compiler** to download a verified binary into editor storage on Linux x64 or ARM64 (glibc), or Windows x64. This requires `tar` and leaves your shell untouched. Click the Floe status bar item to inspect the compiler path and server state. Use **Floe: Select Compiler** for manual selection, or **Floe: Update Compiler** to refresh the managed compiler for this extension version.

### Upgrade and rollback

Keep the previous verified CLI and VSIX. Install the new matching CLI and VSIX
with the command above, run **Developer: Reload Window**, then **Floe: Restart
Language Server**. Open a `.fl` file and check diagnostics, completion and formatting.
To roll back, install the previous verified VSIX with `--force`, restore its matching
CLI (including `floe.serverPath`), and reload the window. Installing the VSIX alone
does not upgrade or select your CLI.

### Build and verify locally

```bash
bun install --frozen-lockfile
bun run dist:vsix
CARGO_TARGET_DIR=target/vsix CARGO_BUILD_JOBS=3 RUSTFLAGS='-D warnings' \
  cargo build --profile ci --locked -p floe
bun run verify:vsix
```

`dist/release/floe-vscode-<release>.vsix` is built from an explicit runtime-file
allowlist, including licenses and dependency notices, without sources, maps,
credentials or compiler binaries. `verify:vsix` downloads disposable VS Code
1.110.0 on Linux x64 if necessary (requires curl, tar and xvfb-run); `VSCODE`
can select another disposable CLI, and `FLOE` selects the exact matching compiler.
It installs into temporary user-data and extension directories, tests the installed
artifact's TextMate keyword/string tokens, language detection, LSP diagnostics,
symbol completion, formatting and restart, then upgrades the same profile and
repeats. It never uses your normal editor profile. By default the lower-version
fixture is built from the current runtime to test installer/version transitions.
For a real prior-release runtime, set `PREVIOUS_VSIX` and `PREVIOUS_RELEASE`.

`bun run dist:matrix` includes the VSIX with all three CLI archives in
`SHA256SUMS`. `bun run verify:release-assets` rejects missing, extra, duplicate,
modified or stale VSIX entries and invalid checksum sets. Local publishing runs
these gates and the editor smoke before upload; after publication it downloads
all public assets into a fresh directory and repeats the checks. Publication
requires explicit approval.

## Features

### Syntax Highlighting

Full TextMate grammar for `.fl` files:
- Keywords (`fn`, `const`, `let`, `match`, `type`, `typealias`, `for`, `trait`, `impl`, etc.)
- Operators (`|>`, `->`, `?`)
- JSX elements and attributes
- Template literals with interpolation
- Banned-keyword highlighting (visual warning for `var`, `function`, `class`, etc.)

### Language Server

Full IDE features powered by `floe lsp`:

- **Diagnostics** - parse errors, type errors, unused variable/import warnings
- **Hover** - type signatures and documentation
- **Signature help** - Floe and standard library parameters, plus generic TypeScript parameters and documentation at imported calls
- **Completions** - symbols, keywords, builtins, cross-file with auto-import
- **Pipe-aware autocomplete** - type `|>` and see functions that match the piped type
- **Go to Definition** - jump to symbol definitions across files
- **Find References** - find usages in open and closed project files
- **Document Symbols** - outline view of functions, types, and constants
- **Quick Fix: Add return type** - auto-insert inferred return type on exported functions

Save your files before running **Floe: Check**, **Floe: Build**, **Floe: Test** or **Floe: Test Nearest**. Test Nearest requires a unique name in the file. With older compilers, use the task output instead of structured diagnostics. Select a diagnostic in **Problems** to navigate to its source. For command output and non-source failures, open **Output → Floe tasks**.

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
| `fn` | Function declaration |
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
| `floe.serverPath` | Explicit executable path, or automatic discovery | Empty |
| `floe.compiler.autoInstall` | `prompt`, `always` or `never` | `prompt` |
| `floe.compiler.version` | Extension target or exact fork version | `bundled` |
| `floe.compiler.useMise` | Check project mise pins | `true` |
| `floe.trace.server` | `off`, `messages` or `verbose` | `off` |

## Troubleshooting

**Diagnostics not showing:** Check workspace trust, then run **Floe: Show Compiler Information**. Check `floe.serverPath` and any project mise pin.

**Wrong compiler or upgrade not taking effect:** Check `floe --version` in the
environment that launches VS Code, and any `floe.serverPath` override. Reload the
window after replacing a VSIX; use **Floe: Restart Language Server** after changing
the compiler path. Check **Output → Floe Language Server** and set
`floe.trace.server` to `"verbose"` when reporting an LSP problem. On Linux, ensure
the executable has execute permission. A mise shim needs an active project/global
tool selection; using the resolved absolute compiler path avoids that ambiguity.

**Extension not activating:** Ensure the file has a `.fl` extension. The extension activates on the `floe` language ID.
