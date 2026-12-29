---
title: Editor setup
---

## Neovim

With Tangi on your path and Neovim 0.11 or newer, close Neovim and run:

```sh
tangi install-neovim
tangi install-neovim --check
```

The CLI bundles the plugin, native parser and queries for Linux x64/ARM64 and Windows x64. Installation works offline, honors `NVIM_APPNAME` and leaves your configuration alone. Disable other Tangi plugins and remove any shadowing parser first. Open a `.tg` file, run `:checkhealth tangi`, type `Array.` and press `Ctrl-X Ctrl-O` for completion.

| Task                                                             | Commands                                                        |
| ---------------------------------------------------------------- | --------------------------------------------------------------- |
| Format, import a missing name or annotate a binding              | `:TangiFormat`, `:TangiImport`, `:TangiAnnotate`                |
| List functions or inspect the running server                     | `:TangiFunctions`, `:TangiInfo`, `:TangiRestart`                |
| Check, build or run saved tests                                  | `:TangiCheck`, `:TangiBuild`, `:TangiTest`, `:TangiTestNearest` |
| Jump from a TypeScript import to Tangi                           | `:TangiDefinition`                                              |
| Find TypeScript callers or view generated code at a Tangi export | `:TangiReferences`, `:TangiGenerated`                           |

Test Nearest requires a unique test name in the file. With a pre-0.31 compiler, editor tasks show plain output instead of source locations.

Use `:copen` to inspect diagnostics from a check. Press Enter on a quickfix entry to jump to the reported source location.

For cross-language navigation, use a trusted project with Node and a local `typescript` dependency. Save the workspace and run `tangi build` first. The plugin leaves your key mappings and TypeScript language server alone.

In `init.lua`, set `vim.g.tangi_format_on_save = true` to opt in to formatting. Set `vim.g.tangi_lsp = false` if you manage the server yourself, `vim.g.tangi_navigation = false` to disable navigation or `vim.g.tangi_executable` to an absolute CLI path.

After switching compiler versions, rerun `tangi install-neovim` and restart the editor. When moving from Floe, uninstall its bundled plugin with the old compiler before switching and disable other Floe clients. If the CLI reports local edits, move the package aside before retrying.

## Install from Open VSX

The Tangi extension target is [cowgoesmoo.tangi](https://open-vsx.org/extension/cowgoesmoo/tangi), version `0.39.0`. It is not published yet. Tangi is independent of the original [Floe project](https://github.com/floeorg/floe); disable old Floe extensions rather than running competing language servers.

Until publication, package the extension from an authorized source checkout and select your [source-built compiler](/start/#use-from-source) with `tangi.serverPath`. After publication, open a `.tg` file in a trusted folder and choose **Install compiler** if prompted. The extension verifies both the archive and executable, and stores the compiler privately without modifying `PATH`. Managed downloads require system `tar` and support Linux x64 and ARM64 (glibc) and Windows x64. Highlighting and snippets also work in Restricted Mode.

Click **Tangi** in the status bar to see the compiler version, path, source and language server status. Automatic discovery checks `tangi.serverPath`, your project’s mise pin, a compatible `PATH` compiler, then the managed cache. Install missing project pins with `mise install` after reviewing the project configuration. For shell builds and CI, [pin the CLI separately](/start/).

Use **Tangi: Select Compiler** to choose an existing executable or return to automatic discovery. **Tangi: Install Compiler** and **Tangi: Update Compiler** target the verified release matched to the extension, without overriding other selections. `tangi.compiler.autoInstall` accepts `prompt` (default), `always` or `never`. `tangi.compiler.version` defaults to `bundled` or accepts an exact Tangi version. `tangi.compiler.useMise` defaults to `true`. For debugging, set `tangi.trace.server` to `messages` or `verbose`.

Use **Tangi: Check**, **Tangi: Build**, **Tangi: Test** or **Tangi: Test Nearest** from the Command Palette after saving your work.

Run **Tangi: Create Project** to choose a starter and a new folder. **Tangi: Open Playground** and **Tangi: Open Documentation** open the browser.

## Install the VSIX

After publication, download `tangi-vscode-0.39.0.vsix` and `SHA256SUMS` from the [Tangi 0.39.0 release target](https://github.com/cowgoesmeow/tangi-releases/releases/tag/v0.39.0). These assets are not available yet. Verify the asset against its entry in `SHA256SUMS` before installing (for example `sha256sum tangi-vscode-0.39.0.vsix` on Linux). Then run:

```sh
code --install-extension ./tangi-vscode-0.39.0.vsix --force
```

The Tangi VSIX (`cowgoesmoo.tangi` version `0.39.0`) targets compiler `0.39.0`. Disable old Floe extensions, including `cowgoesmeow.floe` and `cowgoesmoo.floe`. They do not provide Tangi support.

Install the matching CLI with the [project pin](/start/). Make it available on the editor's `PATH`, or set `tangi.serverPath` to the absolute path of that executable. Run **Developer: Reload Window** or **Tangi: Restart Language Server** after upgrades. To roll back to a release with a VSIX, install that verified VSIX with `--force`, restore its matching CLI and project artifact, and restart again.

## Connect the language server

Run `tangi --version` in the environment your editor inherits. If the editor can't find the project pin, start it from a mise-enabled shell or configure its language client to launch `mise exec -- tangi lsp` from the package directory.

Associate `*.tg` with the `tangi` language ID and use standard input and output for the server. Open the [temperature example](/start/) and hover over `aboveZero` to inspect its signature. Go to definition follows a reference to its binding. Signature help shows the active argument for Tangi, standard library and imported TypeScript functions. Completions respect lexical scope and existing aliases. You can import an export without opening its file first, and Find References includes closed project files.

After a dependency changes on disk, hover and completion can briefly wait for the refreshed analysis instead of showing the old types. If you edit the open file immediately after the dependency changes, the language server can check both changes together. Version 0.17 can reuse loaded TypeScript libraries when a dependency is edited; package discovery and configuration changes still invalidate the session.

After upgrading the compiler, restart the language server so the editor uses the new version. In 0.17, conflicting `if` branch diagnostics highlight the result expression. Quick fixes can unquote `"true"` or `"false"` used directly as conditions, but do not convert arbitrary strings or numbers. Preview the same corrections with [the CLI](/reference/cli/#condition-diagnostics).

Match-arm snippets follow the subject’s type, including variants imported from another module. Renaming a local binding expands constructor and pattern shorthand when necessary to preserve the original field name.

Try the [checkout example](/language/errors/#preserve-different-failure-reasons). Type a dot after `price()`: the receiver is a promise, so completion offers `await`. Accept it and append `?` to return an unsuccessful price immediately. Compare that with `quantity?`, where the Result is already available. If you type `price()?`, fix the missing await rather than changing the declared error type.

## Highlighting and formatting

The VSIX includes its own syntax grammar. Neovim uses the parser and queries bundled with the matching CLI.

Use `tangi fmt src/` to rewrite files. Run `tangi fmt --check src/` in automation to report formatting problems without changing the working tree. See the [CLI reference](/reference/cli/).

## Check and test while editing

Run the existing watchers in two terminals from the same package:

```sh
# Terminal 1: check every selected Tangi module, including modules without tests.
tangi check --watch

# Terminal 2: rerun affected suites using the existing test runtime.
tangi test --watch
```

For portable ES suites, select an installed host with `tangi test --watch --host node` or `--host bun`. Configured runtime requirements still apply; a host flag does not make browser, worker or runtime-specific code portable.

The test watcher checks suites and their dependencies, not every unrelated module, so it does not replace the check watcher. A type-correct change can pass checking but fail an assertion. Wait for both watchers to report completion after the latest edit; their results are independent, not one atomic combined status. Both recover after compilation errors or failed tests.

Do not join the commands with `&&`: the first watcher runs until stopped, so the second would never start. Stop both terminals with Ctrl-C, or use your existing task runner to supervise and stop both processes. This workflow does not require a separate compiler service or a new runtime, and test reruns retain normal host isolation.
