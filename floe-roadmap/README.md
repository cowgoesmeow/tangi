# Floe roadmap

[Task list](TASKS.md) · [Draft release #73](https://github.com/cowgoesmeow/privfloe/pull/73) · [Previous plans](https://github.com/cowgoesmeow/privfloe/tree/v0.4.0-privfloe.3/floe-roadmap)

## 0.5.0-privfloe.1 — faster feedback

Keep work proportional to the edit. Recheck changed Floe modules and their importers, share bundler requests and let unrelated editor projects progress independently. Recovery must preserve useful symbols without hiding diagnostics. Test dependency changes through an actual editor and run both playgrounds against the same compiler build.

Compare [fixed workloads](BASELINE.md) on the same host. A faster response that misses an edit or publishes a stale diagnostic is a failure.

Use mise for CLI installation. Build Linux x64 locally and Linux ARM64 and Windows x64 through Kiri. The one-time macOS archives remain on `0.4.0-privfloe.2`.

## How a change ships

1. Branch one task from the draft release branch. Include a regression case or a reproducible acceptance check.
2. Have a separate reviewer inspect the proposed change, affected callers and tests. Resolve findings and re-review changed work. Run focused local checks before merging the reviewed head into the release branch.
3. Keep the task list current. For the integrated candidate, verify examples, editor behavior, docs and `bun run dist:matrix` locally. Keep hosted CI off.
4. Report results and remaining risks. Wait for explicit approval before merging the draft to `dev`, promoting to `main`, tagging or publishing.
