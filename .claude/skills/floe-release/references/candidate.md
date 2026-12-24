# Preparing a candidate

1. Fetch `main` and `dev` with `jj git fetch --remote origin -b main -b dev`. Compare them with the latest private release. Check open issues against shipped changes before planning. Refresh `floe-roadmap/README.md` and `TASKS.md`; link the previous tag rather than carrying completed tasks forward. Preserve comparable measurements in `BASELINE.md`.
2. Start `release/privfloe-X.Y.Z` from `dev` in an isolated JJ workspace. Open a draft PR to `dev` in `cowgoesmeow/privfloe`. Use `X.Y.Z-privfloe.N` consistently across Cargo, package manifests, locks and release notes.
3. Give each task a workspace and bookmark from the current release head. Confirm `pwd`, `jj status` and the parent before editing. Target the release bookmark with the task PR. Have a separate reviewer inspect the exact diff, tests and user-visible behavior. Fix blockers and re-review changed work. Merge only the reviewed SHA; fetch the updated release bookmark before integrating dependent work.
4. Review the integrated candidate independently. Report the draft PR, exact head, results, regressions, unresolved risks and website upgrade notes. **Stop for release approval.** Do not deploy the website while preparing a candidate. A changed candidate needs fresh verification and review.

## Local evidence

- Use `bun install --frozen-lockfile` in each new workspace. Run focused regressions and affected callers first. For syntax, check both documentation audiences, examples, formatting, LSP and every editor grammar. Test the installed parser path as well as grammar generation; a cached Neovim parser can hide a correct change.
- Run `bun run verify` with `FLOE_PLAYWRIGHT_PROJECT` pointing to an absolute project with Playwright and Chromium. It builds `target/ci/floe`; use that executable for `python3 -m pytest tests/lsp/ --floe-bin=./target/ci/floe`. Include compiler tests, lint, docs, example builds, package and adoption checks. Exercise Bun, Node, Chromium pages and workers for test-runner changes.
- Run `bun run verify:performance` and compare against a fresh previous-release control on the same host. Separate first/repeat builds, service/standalone runs and memory. Report regressions even when budgets pass. Keep benchmarks separate from compilation and other noisy jobs.
- Run `bun run dist:matrix` on Linux x64 glibc. It verifies native packages first and uses Kiri for Linux ARM64 and Windows x64. Keep credentials and the JJ workspace out of builders. Check `dist/release/SHA256SUMS` from its directory. No macOS builds or hosted workflows.
