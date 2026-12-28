# Floe (Private Fork)

**For cowgoesmoo’s independent private fork of Floe.** This is not the official Floe extension. For upstream Floe, use [floeorg.floe](https://open-vsx.org/extension/floeorg/floe) instead. Enable only one Floe extension at a time.

[Try the playground](https://floe.cowgoesmoo.org/playground/) · [Get started](https://floe.cowgoesmoo.org/start/) · [Editor guide](https://floe.cowgoesmoo.org/projects/editor/) · [Downloads](https://github.com/cowgoesmeow/floe-releases/releases)

If you installed a 1.x preview, switch back to the release channel and install version 0.36.101 explicitly. Update your project pin to `0.36.0-privfloe.2` and restart the language server.

## Start with one file

1. Install **Floe (Private Fork)** and open a folder you trust.
2. Save this as `main.fl`:

```floe
export fn greeting(name: Option<string>): string {
    match name {
        Some(person) -> `Hello, ${person}!`,
        None -> "Welcome!",
    }
}
```

3. If prompted, choose **Install compiler**. No account, private repository access or terminal setup is needed for editor features on supported platforms.
4. Hover over `greeting`, try **Format Document**, or remove the `None` arm to see an exhaustiveness diagnostic. Click **Floe** in the status bar to see the running compiler, its path and how it was selected.

![Floe highlighting and compiler status in VS Code](https://floe.cowgoesmoo.org/editor/floe-code.png)

Syntax highlighting and snippets work without the compiler. Diagnostics, completions, hover, navigation, rename and formatting use `floe lsp`. In Restricted Mode the extension does not start executables or download a compiler.

Highlighting covers `export` and package-internal `internal` declarations, including implementations and methods, generic method calls and references, and qualified enum patterns. Use `ifn` for an internal function or method; `efn` remains the exported-function snippet.

![Floe compiler installation prompt in VS Code](https://floe.cowgoesmoo.org/editor/floe-install.png)

## Which compiler runs?

In a trusted workspace the extension checks, in order:

1. An explicit `floe.serverPath`.
2. The active folder’s project [mise](https://mise.jdx.dev/) pin, if enabled. A missing pinned compiler needs `mise install`; the extension does not replace a project pin.
3. A compatible private-fork `floe` on the editor’s `PATH` (same major and minor by default).
4. A verified compiler in the editor’s extension storage.

If none is available, the default is to **ask**. Managed installs support **Linux x64 and ARM64 (glibc)** and **Windows x64**, with system `tar`. The extension downloads the matching release from GitHub over HTTPS, verifies the archive and executable against SHA-256 digests shipped in the extension, and keeps the executable in editor storage. The VSIX contains no compiler. No shell profile or global `PATH` is changed. Other platforms require a compatible local build.

For terminal builds and CI, [install mise and Bun](https://floe.cowgoesmoo.org/start/) and pin the same release in your project:

```sh
mise use github:cowgoesmeow/floe-releases@0.36.0-privfloe.2
mise exec -- floe --version
```

## Commands

Open the Command Palette and type `Floe:`.

- **Check**, **Build** and **Test** run saved package sources from the nearest package root (or nearest tsconfig/file directory without a package).
- **Test Nearest** runs only the test containing the cursor, with its exact decoded name. Rename duplicate tests in the same file first.

Tasks rediscover the compiler from the project root, honoring the project mise pin and explicit compiler settings. Save modified project buffers first; tasks never silently save or run stale inputs. Compiler and test failures appear as navigable **Problems** using structured source locations. Compilers before 0.31 show plain output instead. Non-source failures and full command output appear in **Output → Floe tasks**. Each workspace folder has its own language client and compiler. Rerun a task after editing; superseded results are discarded.

- **Install Compiler** downloads the extension-matched compiler if it isn't already cached.
- **Update Compiler** checks the managed installation against this extension’s target. Update the extension to get a new verified target. Neither command changes mise, PATH or an explicit selection.
- **Select Compiler** chooses an existing executable or returns to automatic discovery.
- **Show Compiler Information** reports the active version, source, path and server state.
- **Restart Language Server** repeats discovery after pin, environment or binary changes.
- **Create Project** runs `floe init` in a new folder. Choose standalone, library, React or TanStack. Install Bun for project scripts and dependency installation.
- **Open Playground** and **Open Documentation** open the browser.

## Settings

| Setting | Default | Behavior |
| --- | --- | --- |
| `floe.serverPath` | Empty | Automatic discovery. Set an absolute executable path to override it. |
| `floe.compiler.autoInstall` | `prompt` | Ask first, download automatically (`always`), or do neither (`never`). User setting only. |
| `floe.compiler.version` | `bundled` | Target this extension’s release, or require an exact version such as `0.36.0-privfloe.2`. Only the matched release has download checksums; supply other versions yourself. |
| `floe.compiler.useMise` | `true` | Consult project mise pins before PATH. |
| `floe.trace.server` | `off` | Set to `messages` or `verbose` to trace language-server communication. |

Use the editor’s native `editor.formatOnSave` setting under `[floe]` for format on save.

## Troubleshooting

- **Highlighting only?** Check workspace trust, then run **Floe: Show Compiler Information**. For a missing pin review the mise configuration before trusting it, run `mise install`, and restart the server.
- **Wrong version?** Check `floe.serverPath` and `floe.compiler.version`. Explicit paths and project pins take precedence; other minor versions may not support all features.
- **Offline or download blocked?** Select an existing binary. For a checksum failure, do not bypass verification. Check the [release downloads](https://github.com/cowgoesmeow/floe-releases/releases) and retry.
- **Still stuck?** Check **Output → Floe Language Server**. Disable upstream `floeorg.floe` and the original GitHub VSIX `cowgoesmeow.privfloe` if installed.
