# 0.43.0 · Preserve intent in partial updates

[Previous plan](https://github.com/cowgoesmeow/tangi/blob/v0.42.0/tangi-roadmap/TASKS.md) · [Baseline](BASELINE.md) · [Roadmap](README.md)

- Distinguish a payload binding from a bare match catch-all. Retain the warning for a suspicious whole-arm capture.
- Infer a nullable fallback for a non-null option in qualified and piped calls. Preserve false and present null. Reject unrelated fallback types and unsafe result annotations.
- Check the emitted declarations, runtime, editor diagnostics and documentation. Exercise every combination of three nullable flags, three optional edits and two volunteer states using disposable inputs.
- Rehearse upgrade and rollback against 0.42.0. Compare clean builds with incremental outputs, qualify the signed matrix and record results on the draft PR.
