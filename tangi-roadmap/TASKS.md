# 0.44.0 · Executable contracts and smaller failures

[Previous plan](https://github.com/cowgoesmeow/tangi/blob/v0.43.0/tangi-roadmap/TASKS.md) · [Baseline](BASELINE.md) · [Roadmap](README.md)

- Give callers, implementations and state transitions separate named checks for preconditions, postconditions and invariants. Failing checks must reach the host and the test runner.
- Generate reproducible bounded inputs and shrink failing examples. Report the seed, original and reduced witness; never describe passing samples as proof.
- Exercise success, failure and replay in Tangi and strict TypeScript. Document where to check inputs, results and state, and what cannot be inferred.
- Qualify editor and standalone use, upgrade and rollback against 0.43.0, both downstream consumers and calibrated performance.
