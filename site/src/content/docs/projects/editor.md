---
title: Editor setup
---

## Open VSX and VS Code

1. **Install Tangi.** In an editor that uses Open VSX, search Extensions for [Tangi](https://open-vsx.org/extension/cowgoesmoo/tangi) (`cowgoesmoo.tangi`). In Microsoft VS Code, [download the VSIX](https://github.com/cowgoesmeow/tangi/releases/download/v0.39.2/tangi-vscode-0.39.2.vsix), then choose **Extensions → … → Install from VSIX…** and select the file.
2. **Open a `.tg` file** or save a new one as `price.tg`. If the window says **Restricted Mode**, open the containing folder and trust it only if you know its contents. No project, terminal or settings file is required.
3. **Start typing.** Try the function below. Once **Tangi** appears in the status bar with a version, hover over `priceLabel` to see its signature.

In a trusted window on Linux x64 or ARM64 (glibc) or Windows x64, the extension downloads and verifies a compiler if needed. The first download needs internet access and system `tar`. The compiler stays in editor storage. Restricted Mode provides highlighting and snippets only.

Try a price label for a storefront. A missing price means “Ask us”, not “Free”. Remove the `None` arm to see the editor flag that missing case, then restore it and run **Tangi: Check**.

```tangi title="price.tg"
export fn priceLabel(price: Option<string>): string {
    match price {
        Some(label) -> label,
        None -> "Ask us",
    }
}
```

```ts title="price.ts"
export function priceLabel(price: string | undefined): string {
  return price === undefined ? "Ask us" : price;
}
```

Save the file and run **Tangi: Build** from the Command Palette to generate TypeScript. Checking and building need no separate runtime. For **Tangi: Test** and **Tangi: Test Nearest**, the default test host is [Bun](https://bun.sh/).

### Choosing a compiler

Click **Tangi** in the status bar to see which compiler is running. An explicit `tangi.serverPath` or a project’s mise pin takes priority over a compatible compiler on `PATH` and the managed copy. If the project pins a missing version, review its configuration and run `mise install`. For terminal commands and CI, [install the CLI separately](/start/#install-the-compiler).

Use **Tangi: Select Compiler** to choose an existing executable or return to automatic discovery. **Tangi: Install Compiler** and **Tangi: Update Compiler** target the verified release matched to the extension, without overriding other selections. `tangi.compiler.autoInstall` accepts `always` (default), `prompt` to ask before downloading or `never` to disable automatic downloads. `tangi.compiler.version` defaults to `bundled` or accepts an exact Tangi version. `tangi.compiler.useMise` defaults to `true`. For debugging, set `tangi.trace.server` to `messages` or `verbose`.

Run **Tangi: Create Project** to choose a starter and a new folder. **Tangi: Open Playground** and **Tangi: Open Documentation** open the browser.

### Install the VSIX

Download `tangi-vscode-0.39.2.vsix` and `SHA256SUMS` from [Tangi 0.39.2](https://github.com/cowgoesmeow/tangi/releases/tag/v0.39.2). Compare `sha256sum tangi-vscode-0.39.2.vsix` with its entry in `SHA256SUMS` before installing. Then run:

```sh
code --install-extension ./tangi-vscode-0.39.2.vsix --force
```

The Tangi VSIX (`cowgoesmoo.tangi` version `0.39.2`) targets compiler `0.39.2`.

The VSIX uses the same automatic setup as Open VSX. After an upgrade, run **Developer: Reload Window** or **Tangi: Restart Language Server**. To roll back, install the earlier verified VSIX with `--force` and restore any explicit compiler selection or project pin.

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

Test Nearest requires a unique test name in the file.

Use `:copen` to inspect diagnostics from a check. Press Enter on a quickfix entry to jump to the reported source location.

For cross-language navigation, use a trusted project with Node and a local `typescript` dependency. Save the workspace and run `tangi build` first. The plugin leaves your key mappings and TypeScript language server alone.

In `init.lua`, set `vim.g.tangi_format_on_save = true` to opt in to formatting. Set `vim.g.tangi_lsp = false` if you manage the server yourself, `vim.g.tangi_navigation = false` to disable navigation or `vim.g.tangi_executable` to an absolute CLI path.

After switching compiler versions, rerun `tangi install-neovim` and restart the editor.

## Standalone LSP

For editors with a built-in LSP client, [install the CLI](/start/#install-the-compiler), then run `tangi --version` in the environment your editor inherits. Set the server command to `tangi` and its only argument to `lsp`. For projects managed by mise, use `mise exec -- tangi lsp` from the package directory instead.

Associate `*.tg` with the `tangi` language ID and use standard input and output for the server. Open the [temperature example](/start/) and hover over `aboveZero` to inspect its signature. Go to definition follows a reference to its binding. Signature help shows the active argument for Tangi, standard library and imported TypeScript functions. Completions respect lexical scope and existing aliases. You can import an export without opening its file first, and Find References includes closed project files.

After a dependency changes on disk, hover and completion can briefly wait for the refreshed analysis instead of showing the old types. If you edit the open file immediately after the dependency changes, the language server can check both changes together.

After upgrading the compiler, restart the language server so the editor uses the new version. Conflicting `if` branch diagnostics highlight the result expression. Quick fixes can unquote `"true"` or `"false"` used directly as conditions, but do not convert arbitrary strings or numbers. Preview the same corrections with [the CLI](/reference/cli/#condition-diagnostics).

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
