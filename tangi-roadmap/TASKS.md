# 0.41.0 · Make intent checkable

[Previous plan](https://github.com/cowgoesmeow/tangi/blob/v0.40.0/tangi-roadmap/TASKS.md) · [Baseline](BASELINE.md) · [Roadmap](README.md)

- Compare checkout and account confirmation with existing syntax. Evaluate typed holes, named/default arguments, guards, multi-value matching, newtypes, explicit discards, error accumulation and type assertions. Record exclusions and reasons. Diagnose discarded promises and results without warning on returned or handled values.
- Bound parallel execution. Verify input order, cancellation and cleanup, timeouts, limited retry, domain failures and rejected promises on Node and Bun. Keep existing chains sequential.
- Give agents deterministic, versioned compiler answers: capabilities, affected declarations, expected types, applicable functions, error causes and safe edits. Use relative files and UTF-8 byte ranges. Refuse stale and overlapping edits without writes and check repairs twice. Never run project code during inspection.
- Compare cold-start tasks with 0.40.0. Document examples for humans and exact contracts for tools. Verify editor parity, qualification, signed artifacts, upgrade and rollback. Verify release assets from outside the source tree as well as inside it.

## Language decisions

Both the checkout and confirmation programs in the [inspection guide](../site/src/content/docs/projects/inspection.md) checked on 0.40 and 0.41. Keep named arguments for an exceptional fee and default parameters for common policy; never default a missing confirmation code. Use an ordered guard for a code match, and a single enum/tuple subject for paired state transitions. A second multi-subject syntax adds no coverage. Keep nominal or opaque IDs at cross-module boundaries, not a wrapper for every local number. A type annotation checks the boundary; a cast would conceal a wrong unit or unchecked code.

Use `collect` for independent checkout field errors, but stop at the first missing confirmation prerequisite with `?`. Preserve E006 for ignored failures. Use explicit bindings for intentional discards rather than new punctuation. Context queries work on incomplete types without adding a hole that could reach production code. Do not promise completion where parsing failed.

Cold CLI comparison: both compilers diagnosed the extra `?` as E005 and offered the same dry-run edit. Only 0.41 returned the enclosing function, explanation, byte edit and revision together. On the minimal 105-byte confirmation fixture, the report took 795 bytes. Applying one deletion passed a fresh check; a stale revision preserved newer source. This measures the compiler loop, not autonomous task completion. Compare actual agents in 0.42.

