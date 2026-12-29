---
title: Editor setup
---

## Neovim

With Floe on your path and Neovim 0.11 or newer, close Neovim and run:

```sh
floe install-neovim
floe install-neovim --check
```

The CLI bundles the plugin, native parser and queries for Linux x64/ARM64 and Windows x64. Installation works offline, honors `NVIM_APPNAME` and leaves your configuration alone. Disable other Floe plugins and remove any shadowing parser first. Open a `.fl` file, run `:checkhealth floe`, type `Array.` and press `Ctrl-X Ctrl-O` for completion.

| Task                                                            | Commands                                                    |
| --------------------------------------------------------------- | ----------------------------------------------------------- |
| Format, import a missing name or annotate a binding             | `:FloeFormat`, `:FloeImport`, `:FloeAnnotate`               |
| List functions or inspect the running server                    | `:FloeFunctions`, `:FloeInfo`, `:FloeRestart`               |
| Check, build or run saved tests                                 | `:FloeCheck`, `:FloeBuild`, `:FloeTest`, `:FloeTestNearest` |
| Jump from a TypeScript import to Floe                           | `:FloeDefinition`                                           |
| Find TypeScript callers or view generated code at a Floe export | `:FloeReferences`, `:FloeGenerated`                         |

Test Nearest requires a unique test name in the file. With a pre-0.31 compiler, editor tasks show plain output instead of source locations.

Use `:copen` to inspect diagnostics from a check. Press Enter on a quickfix entry to jump to the reported source location.

For cross-language navigation, use a trusted project with Node and a local `typescript` dependency. Save the workspace and run `floe build` first. The plugin leaves your key mappings and TypeScript language server alone.

In `init.lua`, set `vim.g.floe_format_on_save = true` to opt in to formatting. Set `vim.g.floe_lsp = false` if you manage the server yourself, `vim.g.floe_navigation = false` to disable navigation or `vim.g.floe_executable` to an absolute CLI path.

After switching compiler versions, rerun `floe install-neovim` and restart the editor. To roll back to 0.28, run `floe uninstall-neovim` **before** switching binaries and restore your old plugin. If the CLI reports local edits, move the package aside before retrying.

## Install from Open VSX

Install [Floe (Private Fork)](https://open-vsx.org/extension/cowgoesmoo/floe) (`cowgoesmoo.floe`) for this fork. It is independent of the [official Floe extension](https://open-vsx.org/extension/floeorg/floe) (`floeorg.floe`). The original 0.26 GitHub VSIX uses `cowgoesmeow.privfloe`. Enable only one extension to avoid competing language servers.

Open a `.fl` file in a trusted folder. Starting with Open VSX **0.26.3**, choose **Install compiler** if prompted. The extension verifies both the archive and executable, and stores the compiler privately without modifying `PATH`. Managed downloads require system `tar` and support Linux x64 and ARM64 (glibc) and Windows x64. Highlighting and snippets also work in Restricted Mode.

Click **Floe** in the status bar to see the compiler version, path, source and language server status. Automatic discovery checks `floe.serverPath`, your project’s mise pin, a compatible `PATH` compiler, then the managed cache. Install missing project pins with `mise install` after reviewing the project configuration. For shell builds and CI, [pin the CLI separately](/start/).

Use **Floe: Select Compiler** to choose an existing executable or return to automatic discovery. **Floe: Install Compiler** and **Floe: Update Compiler** target the verified release matched to the extension, without overriding other selections. `floe.compiler.autoInstall` accepts `prompt` (default), `always` or `never`. `floe.compiler.version` defaults to `bundled` or accepts an exact fork version. `floe.compiler.useMise` defaults to `true`. For debugging, set `floe.trace.server` to `messages` or `verbose`.

Use **Floe: Check**, **Floe: Build**, **Floe: Test** or **Floe: Test Nearest** from the Command Palette after saving your work.

Run **Floe: Create Project** to choose a starter and a new folder. **Floe: Open Playground** and **Floe: Open Documentation** open the browser.

## Install the VSIX

Download `floe-vscode-0.38.0-privfloe.1.vsix` and `SHA256SUMS` from the [0.38 release](https://github.com/cowgoesmeow/floe-releases/releases/tag/v0.38.0-privfloe.1). Verify the asset against its entry in `SHA256SUMS` before installing (for example `sha256sum floe-vscode-0.38.0-privfloe.1.vsix` on Linux). Then run:

```sh
code --install-extension ./floe-vscode-0.38.0-privfloe.1.vsix --force
```

The 0.38 VSIX (`cowgoesmoo.floe` version `0.38.1`) targets `0.38.0-privfloe.1`. Disable the old `cowgoesmeow.privfloe` extension if you installed the original 0.26 GitHub VSIX. If you installed a 1.x preview, switch to the release channel and install 0.38.1 explicitly or use the `--force` command above.

Install the matching CLI with the [project pin](/start/). Make it available on the editor's `PATH`, or set `floe.serverPath` to the absolute path of that executable. Run **Developer: Reload Window** or **Floe: Restart Language Server** after upgrades. To roll back to a release with a VSIX, install that verified VSIX with `--force`, restore its matching CLI and project artifact, and restart again.

## Connect the language server

Run `floe --version` in the environment your editor inherits. If the editor can't find the project pin, start it from a mise-enabled shell or configure its language client to launch `mise exec -- floe lsp` from the package directory.

Associate `*.fl` with the `floe` language ID and use standard input and output for the server. Open the [temperature example](/start/) and hover over `aboveZero` to inspect its signature. Go to definition follows a reference to its binding. Signature help shows the active argument for Floe, standard library and imported TypeScript functions. Completions respect lexical scope and existing aliases. You can import an export without opening its file first, and Find References includes closed project files.

After a dependency changes on disk, hover and completion can briefly wait for the refreshed analysis instead of showing the old types. If you edit the open file immediately after the dependency changes, the language server can check both changes together. Version 0.17 can reuse loaded TypeScript libraries when a dependency is edited; package discovery and configuration changes still invalidate the session.

After upgrading the compiler, restart the language server so the editor uses the new version. In 0.17, conflicting `if` branch diagnostics highlight the result expression. Quick fixes can unquote `"true"` or `"false"` used directly as conditions, but do not convert arbitrary strings or numbers. Preview the same corrections with [the CLI](/reference/cli/#condition-diagnostics).

Match-arm snippets follow the subject’s type, including variants imported from another module. Renaming a local binding expands constructor and pattern shorthand when necessary to preserve the original field name.

Try the [checkout example](/language/errors/#preserve-different-failure-reasons). Type a dot after `price()`: the receiver is a promise, so completion offers `await`. Accept it and append `?` to return an unsuccessful price immediately. Compare that with `quantity?`, where the Result is already available. If you type `price()?`, fix the missing await rather than changing the declared error type.

## Highlighting and formatting

The VSIX includes its own syntax grammar. Neovim uses the parser and queries bundled with the matching CLI.

Use `floe fmt src/` to rewrite files. Run `floe fmt --check src/` in automation to report formatting problems without changing the working tree. See the [CLI reference](/reference/cli/).

## Check and test while editing

Run the existing watchers in two terminals from the same package:

```sh
# Terminal 1: check every selected Floe module, including modules without tests.
floe check --watch

# Terminal 2: rerun affected suites using the existing test runtime.
floe test --watch
```

For portable ES suites, select an installed host with `floe test --watch --host node` or `--host bun`. Configured runtime requirements still apply; a host flag does not make browser, worker or runtime-specific code portable.

The test watcher checks suites and their dependencies, not every unrelated module, so it does not replace the check watcher. A type-correct change can pass checking but fail an assertion. Wait for both watchers to report completion after the latest edit; their results are independent, not one atomic combined status. Both recover after compilation errors or failed tests.

Do not join the commands with `&&`: the first watcher runs until stopped, so the second would never start. Stop both terminals with Ctrl-C, or use your existing task runner to supervise and stop both processes. This workflow does not require a separate compiler service or a new runtime, and test reruns retain normal host isolation.
