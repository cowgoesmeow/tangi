# 0.40.0 · Open a file and start working

[Previous plan](https://github.com/cowgoesmeow/tangi/blob/v0.39.2/tangi-roadmap/TASKS.md) · [Baseline](BASELINE.md) · [Long-term targets](README.md)

One release, one candidate. A new user installs the extension, opens `price.tg` without a project and gets useful feedback. A team opening a pinned TypeScript monorepo keeps its chosen compiler. Neither workflow should require an editor settings file.

## Distribution and updates

- [ ] Generate a versioned `manifest.json` from verified release archives. Reuse the existing VSIX pin generator. Include schema version, compiler version, channel, host, architecture, libc where relevant, archive name, byte size and archive/executable SHA-256 digests. Sign the manifest and embed the matching copy in the extension. Publish immutable `/releases/<version>/manifest.json` and a signed `/releases/stable.json` pointer only after the referenced downloads pass verification. Use the same data in the CLI updater, installers, Neovim, extension and downloads page.
- [ ] Ship Linux x64 and ARM64 (glibc) and Windows x64, distinguishing emulated from native checks. Accept macOS only with SDK access, signing, notarization and native CLI and parser tests. Do not list a target without verified artifacts.
- [ ] Publish to Open VSX and provide a standalone VSIX for VS Code. Keep editor version, compatible range and default compiler independent. Verify downloaded extension contents and pins.
- [ ] Check for updates in the background at most once per 24 hours, with HTTP caching, offline startup and a manual check. Verify signatures and reject unsupported schemas, mismatched hosts, corrupt downloads and stale release metadata. Keep installed versions side by side. Switch atomically only after the new server starts; recover the previous working version on failure.
- [ ] Default to compatible patch updates for managed compilers only. Offer a release-notes link and explicit upgrade or defer for new minor/major releases. Never rewrite a project pin, configured executable or PATH installation. Support disabling checks and automatic updates independently.

## First use and everyday work

- [ ] Start with no project, CLI, runtime or settings. Reuse a verified cache offline. Show download progress, then the active version. Detect the extension host, not the UI machine, in SSH, WSL and development containers. Explain unsupported systems, unavailable pins and failed downloads with actionable recovery options.
- [ ] In Restricted Mode provide isolated single-file diagnostics, completion and formatting without running project code, resolving workspace executables, reading project configuration or following imports outside the open document. Keep builds, tests and workspace execution trust-gated. Test trust transitions and ensure only one server owns the file.
- [ ] Make the status bar a compiler menu: active/latest version, origin, server state, check, update, switch, pin with confirmation, restart, release notes and logs. Preserve `tangi.compiler.autoInstall`, `tangi.compiler.version`, `tangi.compiler.useMise` and `tangi.serverPath`. Add `tangi.compiler.autoUpdate` (default `patch`) and `tangi.compiler.checkForUpdates` (default `true`). Use native format-on-save settings.
- [ ] Add Run and Test CodeLens for runnable entry points and tests. Explain unavailable runtimes before execution. Offer edits for missing match arms, imports and invalid error propagation. Show a live, read-only TypeScript preview of unsaved Tangi code. Drop outdated results and never overwrite project files to render a preview.
- [ ] Follow definitions and references between `.tg`, `.ts` and `.tsx`, including package re-exports, inline tests and stale builds. Keep normal TypeScript navigation intact. Exercise the same checkout example in VS Code and Neovim.
- [ ] **VS Code file icon:** verify the existing `.tg` language icon in Explorer and tabs in light and dark themes. Check readability at 16 px. Respect file icon theme overrides; document how to enable language icons without replacing the user's theme.
- [ ] **Neovim file icon:** provide an optional `.tg` glyph and color for `nvim-web-devicons` and `mini.icons`. Preserve user overrides, support lazy loading, provide a plain-text fallback and require no icon plugin or special font for editing. Verify both providers and a bare Neovim install.
- [ ] Support Zed and Helix with the same grammar, highlighting and language server. Group Windsurf, VSCodium, RSCode, Cursor and VS Code in the installation guide.
- [ ] Run saved programs on Bun or Node with mapped errors and exact exit status. Test unsaved previews, Test Explorer, pipeline and propagation hints, type-directed completion, actionable explanations and cross-language navigation.

## Release evidence

- [ ] Test fresh install, offline restart, patch upgrade, manual version switch, rollback, pinned and unsupported platforms, failed verification, multi-root isolation and remote hosts. Record real host coverage, first diagnostic latency and warm-start cost against 0.39.2.
- [ ] Keep the human guide extension-first, then Neovim, then standalone LSP. Verify the listing, snippets, screenshots, site examples and agent references against the packaged release. After publication verify the local CLI, Neovim, `floe-test` and `wavelength-floe` upgrades.
