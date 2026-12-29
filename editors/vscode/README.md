# Tangi

Tangi compiles to TypeScript. Write a function in a `.tg` file, import it from your TypeScript app, and use the extension to check types, follow definitions and rename symbols as you work.

[Try the playground](https://tangi.cowgoesmoo.org/playground/) · [Get started](https://tangi.cowgoesmoo.org/start/) · [Editor guide](https://tangi.cowgoesmoo.org/projects/editor/) · [Downloads](https://github.com/cowgoesmeow/tangi/releases)

The example below handles two cases: a visitor with a name and a guest without one. Try removing the guest case. The editor shows which input you missed before you run the app.

## Start with one file

1. Install **Tangi** from Open VSX or the release VSIX and open a `.tg` file.
2. Save this as `main.tg`:

```tangi
export fn greeting(name: Option<string>): string {
    match name {
        Some(person) -> `Hello, ${person}!`,
        None -> "Welcome!",
    }
}
```

3. Wait for **Tangi** in the status bar. On supported systems a missing compiler installs automatically. No terminal setup or project scaffold is needed to edit this file.
4. Hover over `greeting`, try **Format Document**, or remove the `None` arm to see an exhaustiveness diagnostic. Click **Tangi** in the status bar to see the running compiler, its path and how it was selected.

Run **Tangi: Check** from the Command Palette, then **Tangi: Build** to generate TypeScript. Both commands use the editor’s compiler.

## Test the guest case (optional)

For this test, install [Bun](https://bun.sh/) and restart your editor so it can find `bun`. Add the test below the function, save, place the cursor inside the test and run **Tangi: Test Nearest**. Change the fallback message and run it again to see what would break for guests.

```tangi
test "guests get a welcome" {
    assert greeting(None) == "Welcome!"
}
```

Type `efn`, `matcho` or `test` and choose the snippet from completions to insert an exported function, an optional-value match or a test. Use **Tab** to move between fields.

Restricted Mode uses the bundled WebAssembly compiler for single-file diagnostics and formatting, with local completions. Trust a known folder for project imports, hover, navigation, Test Explorer, Run and **Tangi: Preview TypeScript**. Use **Tangi: Compiler Menu** for version selection, updates and logs.

Highlighting covers `export` and package-internal `internal` declarations, including implementations and methods, generic method calls and references, and qualified enum patterns. Use `ifn` for an internal function or method; `efn` remains the exported-function snippet.

## Which compiler runs?

In a trusted workspace the extension checks, in order:

1. An explicit `tangi.serverPath`.
2. The active folder’s project [mise](https://mise.jdx.dev/) pin, if enabled. A missing pinned compiler needs `mise install`; the extension does not replace a project pin.
3. A compatible `tangi` on the editor’s `PATH` (same major and minor by default).
4. A verified compiler in the editor’s extension storage.

If none is available, the extension installs a verified compiler automatically in trusted folders. Managed installs support **Linux x64 and ARM64 (glibc)** and **Windows x64**, with system `tar`. The extension downloads the matching release from GitHub over HTTPS, verifies the archive and executable against SHA-256 digests shipped in the extension, and keeps the executable in editor storage. The VSIX contains a single-file WebAssembly checker, not a native executable. No shell profile or global `PATH` is changed. Other platforms require a compatible local build.

Managed installation is available in release builds. If you built the extension from source, select an existing compiler instead.

For terminal builds and CI, [install mise and Bun](https://tangi.cowgoesmoo.org/start/) and pin the same release in your project:

```sh
mise use github:cowgoesmeow/tangi@0.40.0
mise exec -- tangi --version
```

## Commands

Open the Command Palette and type `Tangi:`.

- **Check**, **Build** and **Test** run saved package sources from the nearest package root (or nearest tsconfig/file directory without a package).
- **Test Nearest** runs only the test containing the cursor, with its exact decoded name. Rename duplicate tests in the same file first.

Tasks rediscover the compiler from the project root, honoring the project mise pin and explicit compiler settings. Save modified project buffers first; tasks never silently save or run stale inputs. Compiler and test failures appear as navigable **Problems** using structured source locations. Non-source failures and full command output appear in **Output → Tangi tasks**. Each workspace folder has its own language client and compiler. Rerun a task after editing; superseded results are discarded.

- **Install Compiler** downloads the extension-matched compiler if it isn't already cached.
- **Check for Compiler Updates** checks the signed stable release. Managed patches do not change mise, PATH or an explicit selection.
- **Select Compiler** chooses an existing executable or returns to automatic discovery.
- **Show Compiler Information** reports the active version, source, path and server state.
- **Restart Language Server** repeats discovery after pin, environment or binary changes.
- **Create Project** runs `tangi init` in a new folder. Choose standalone, library, React or TanStack. Install Bun for project scripts and dependency installation.
- **Open Playground** and **Open Documentation** open the browser.

## Settings

| Setting | Default | Behavior |
| --- | --- | --- |
| `tangi.serverPath` | Empty | Automatic discovery. Set an absolute executable path to override it. |
| `tangi.compiler.autoInstall` | `always` | Automatically install a missing compiler in trusted folders. Set `prompt` to ask first or `never` to disable automatic downloads. User setting only. |
| `tangi.compiler.version` | `bundled` | Use the managed release line or request an exact version. Older releases without signed metadata require a local compiler. |
| `tangi.compiler.checkForUpdates` | `true` | Check signed releases in the background at most once per day. |
| `tangi.compiler.autoUpdate` | `patch` | Apply compatible managed patches, or set to `off` for manual upgrades. |
| `tangi.compiler.useMise` | `true` | Consult project mise pins before PATH. |
| `tangi.trace.server` | `off` | Set to `messages` or `verbose` to trace language-server communication. |

No settings are required. To format only Tangi files on save and ask before downloading a compiler, add these entries to your **User Settings (JSON)**:

```json
{
  "[tangi]": { "editor.formatOnSave": true },
  "tangi.compiler.autoInstall": "prompt"
}
```

## Troubleshooting

- **Highlighting only?** Check workspace trust, then run **Tangi: Show Compiler Information**. For a missing pin review the mise configuration before trusting it, run `mise install`, and restart the server.
- **Wrong version?** Check `tangi.serverPath` and `tangi.compiler.version`. Explicit paths and project pins take precedence; other minor versions may not support all features.
- **Offline or download blocked?** Select an existing binary. For a checksum failure, do not bypass verification. Check the [release downloads](https://github.com/cowgoesmeow/tangi/releases) and retry.
- **Still stuck?** Check **Output → Tangi Language Server** for the selected compiler and startup errors.
