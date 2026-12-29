# Promotion and installation

## After explicit release approval

1. Confirm the draft's head, base and tree still match the reviewed candidate. Merge the release PR into `dev`, then open and merge `dev` → `main`. Require the expected head and base for both merges. Check each resulting tree against the reviewed tree; merge commit IDs will differ. Stop on drift.
2. Create a lightweight tag `vX.Y.Z` at the verified main commit in `cowgoesmeow/tangi`. Never move a published tag. Prepare notes with upgrade steps, measured tradeoffs and a link to the documentation.
3. Run `bun run release:publish /absolute/path/to/notes.md`. The publisher builds from the tagged revision, verifies the matrix and editor smoke, and publishes the three native archives, VSIX and SHA256SUMS on that tag. Use a disposable VS Code with `VSCODE` or let the script download one. Never replace an existing release or publish integration packages to npm.
4. Verify the latest release, downloaded checksums, fresh mise install and isolated editor smoke. With approval, publish the exact verified VSIX to Open VSX under `cowgoesmoo.tangi` and compare the registry download with the GitHub asset.
5. After release, update the website in the release workspace. In `site/` run frozen install, build, check, examples, and `bun run cf deploy dist --dry-run` with the released compiler. Confirm only static assets for `tangi-docs` before `bun run deploy`. Verify live pages and text exports at https://tangi.cowgoesmoo.org/.
6. On each authorized native target with mise and Node installed, run `node scripts/verify-native.mjs PREVIOUS CURRENT` (versions without `v`). This uses public downloads and isolated mise directories. Record the OS, architecture and all three results; Wine and QEMU results are separate. Never send private source or credentials to a test host.

## Required after every verified release

Set `version` to the published version **without** `v` and `tool=github:cowgoesmeow/tangi`.

- **Local CLI:** check `command -v tangi` first. Use `mise install "$tool@$version"` and `mise exec "$tool@$version" -- tangi --version`. Installing does not activate a version. If `~/.local/bin/tangi` is a standalone copy, stage the verified binary beside it, check and build a temporary `.tg` example, run the generated code, then rename atomically. Confirm the active path and version outside a project override. If the bundled Neovim package is installed, refresh it with `tangi install-neovim` and verify `tangi install-neovim --check`.
- **Consumer pins:** in both sibling workspaces `floe-test` and `wavelength-floe`, inspect existing edits and update only the Tangi version in `mise.toml`. Preserve platform options and unrelated changes. Where `mise.lock` exists, run `mise lock --dry-run "$tool@$version"` then `mise lock "$tool@$version"`; never refresh unrelated tools. Run `mise install "$tool"` in each root and confirm `mise exec -- tangi --version` matches the published CLI. Run `mise exec -- bun run test` in `floe-test` and in `wavelength-floe/packages/testcore`. Leave changes local unless asked to commit or push. Never clean consumer workspaces. Report any unavailable workspace or failed check explicitly.
- **Default Tangi workspace:** fetching bookmarks does not advance an empty JJ working copy. Verify it is clean, empty and still based on the previous release before moving it to the new `main`. Leave active work alone.
