# Promotion and installation

## After explicit release approval

1. Confirm the draft's head, base and tree still match the reviewed candidate. Merge the release PR into `dev`, then open and merge `dev` → `main`. Require the expected head and base for both merges. Check each resulting tree against the reviewed tree; merge commit IDs will differ. Stop on drift.
2. Tag the resulting private `main` commit `vX.Y.Z-privfloe.N` and publish release notes in `cowgoesmeow/privfloe`. Include upgrade notes, measured tradeoffs and a link to the public downloads. Never move a published tag.
3. Run `bun run release:publish` from the matching version. `scripts/publish.sh` fetches the private tag, rebuilds the matrix and publishes only archives and checksums to `cowgoesmeow/floe-releases`. Never expose private source. If a release already exists, inspect it rather than replacing it.
4. Verify both repositories' latest tags. Download the public release into a fresh directory, run `sha256sum -c SHA256SUMS`, and inspect the contents of `floe-linux-{x64,arm64}.tar.gz` and `floe-windows-x64.zip`. The private release normally has no binaries. Verify a fresh mise install against the downloaded native executable.
5. Once downloads are live, update the fork website at `https://floe.cowgoesmoo.org/`. Locate the separate `floe-docs` workspace with `jj workspace list`, confirm ownership and preserve its site sources, which may be uncommitted. Use the released Cargo version and verified CLI. Update `site/src/content/docs/start.md`, affected guides and examples. From `site/`, run `bun install --frozen-lockfile`, `bun run check`, `bun run examples`, `bun run build` and `bun run cf deploy dist --dry-run`. Confirm only static assets for `floe-docs` before `bun run deploy`. Check the live release link, install command and changed pages in a browser. Compare the public text exports with `dist/`. Never deploy upstream `docs/site` or publish private sources.
6. On each authorized native target with mise and Node installed, run `node scripts/verify-native.mjs PREVIOUS CURRENT` (versions without `v`). This uses public downloads and isolated mise directories. Record the OS, architecture and all three results; Wine and QEMU results are separate. Never send private source or credentials to a test host.

## Only when requested

Set `version` to the published version **without** `v` and `tool=github:cowgoesmeow/floe-releases`.

- **Local CLI:** check `command -v floe` first. Use `mise install "$tool@$version"` and `mise exec "$tool@$version" -- floe --version`. Installing does not activate a version. If `~/.local/bin/floe` is a standalone copy, stage the verified binary beside it, check and build a temporary `.fl` example, run the generated code, then rename atomically. Confirm the active path and version outside a project override.
- **Wavelength:** only change its pin when explicitly asked. In its root, inspect existing edits and run `mise lock --dry-run "$tool@$version"` then `mise lock "$tool@$version"`. Preserve platform options and unrelated changes. Avoid a global lock upgrade. Run `mise install "$tool"`, `mise exec -- floe --version` and `(cd packages/testcore && mise exec -- bun run test)`. Check for unrelated lockfile changes from install hooks. Never clean Wavelength workspaces.
- **Default Floe workspace:** fetching bookmarks does not advance an empty JJ working copy. Verify it is clean, empty and still based on the previous release before moving it to the new `main`. Leave active work alone.
