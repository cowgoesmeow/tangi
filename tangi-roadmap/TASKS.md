# 0.41.0 · Make intent checkable

[Previous plan](https://github.com/cowgoesmeow/tangi/blob/v0.40.0/tangi-roadmap/TASKS.md) · [Baseline](BASELINE.md) · [Roadmap](README.md)

- Compare checkout and account confirmation with existing syntax. Evaluate typed holes, named/default arguments, guards, multi-value matching, newtypes, explicit discards, error accumulation and type assertions. Record exclusions and reasons. Diagnose discarded promises and results without warning on returned or handled values.
- Bound parallel execution. Verify input order, cancellation and cleanup, timeouts, limited retry, domain failures and rejected promises on Node and Bun. Keep existing chains sequential.
- Give agents deterministic, versioned compiler answers: capabilities, affected declarations, expected types, applicable functions, error causes and safe edits. Use relative files and UTF-8 byte ranges. Refuse stale and overlapping edits without writes and check repairs twice. Never run project code during inspection.
- Compare cold-start tasks with 0.40.0. Document examples for humans and exact contracts for tools. Verify editor parity, qualification, signed artifacts, upgrade and rollback. Verify release assets from outside the source tree as well as inside it.
