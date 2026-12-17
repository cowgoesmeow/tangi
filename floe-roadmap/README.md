# Floe roadmap

[Task list](TASKS.md) · [Draft release #61](https://github.com/cowgoesmeow/privfloe/pull/61) · [Previous plans](https://github.com/cowgoesmeow/privfloe/tree/v0.4.0-privfloe.2/floe-roadmap)

## 0.4.0-privfloe.3 — trustworthy results

A successful command should mean Floe checked everything it promised. Reject malformed interpolations rather than compiling part of them. Run tests in the same module context as application code. Make warnings visible without turning them into errors and distinguish a clean formatting check from a skipped file.

Remove repeated source scans in lowering. Measure compiler, test runner, editor and bundler performance on [fixed inputs](BASELINE.md) before changing caching or concurrency. Compare like-for-like release binaries on the same host; keep fixture setup outside timings. A faster run that misses an edit or diagnostic is a failure.

Use mise for CLI installation. Build Linux x64 locally and Linux ARM64 and Windows x64 through Kiri. The macOS downloads remain on the previous release only.

## 0.5.0 — faster feedback

Use the baseline to decide where to reuse work. Start with watch mode and bundler requests, then reduce editor contention. Preserve correctness under atomic saves, project changes, concurrent edits and failures. Avoid a daemon unless measurements justify its lifecycle cost. Verify the docs playground with the same compiler users download.

## How a change ships

1. Branch one task from the draft release branch. Include a regression case or a reproducible acceptance check.
2. Have a separate reviewer inspect the proposed change, affected callers and tests. Resolve findings and re-review changed work. Run focused local checks before merging the reviewed head into the release branch.
3. Keep the task list current. For the integrated candidate, verify examples, editor behavior, docs and `bun run dist:matrix` locally. Keep hosted CI off.
4. Report results and remaining risks. Wait for explicit approval before merging the draft to `dev`, promoting to `main`, tagging or publishing.
