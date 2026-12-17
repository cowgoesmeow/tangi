# Release tasks

[Roadmap and merge policy](README.md) · [Previous release](https://github.com/cowgoesmeow/privfloe/tree/v0.5.0-privfloe.1/floe-roadmap/TASKS.md)

## [0.6.0-privfloe.1](https://github.com/cowgoesmeow/privfloe/pull/83) — compiler correctness and production readiness

- [x] 14. [Strict generated TypeScript](https://github.com/cowgoesmeow/privfloe/pull/85). Check fresh bodies even when project options weaken strictness or exclude generated files.
- [x] 15. [Incremental watch emission](https://github.com/cowgoesmeow/privfloe/pull/84). Reuse unaffected TS and JS output; compare against clean builds after edits, errors and deletions.
- [x] 16. [Diagnostic UX](https://github.com/cowgoesmeow/privfloe/pull/87). Highlight the mismatched value and show expected and actual types with contextual help in the CLI and editor.
- [x] 17. [Editor overhead](https://github.com/cowgoesmeow/privfloe/pull/86). Share document text and convert batches of diagnostic ranges in source order without losing Unicode positions.
- [x] 18. [npm compatibility](https://github.com/cowgoesmeow/privfloe/pull/88). Check Valibot schemas and date-fns subpaths against real declarations, runtime behavior and invalid calls.
- [x] 19. [Regression budgets](https://github.com/cowgoesmeow/privfloe/pull/89). Enforce paired compiler and editor comparisons with [tested thresholds](BASELINE.md#release-budgets).
