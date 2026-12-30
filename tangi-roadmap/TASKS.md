# 0.49.0 · First-class correctness

[Previous plan](https://github.com/cowgoesmeow/tangi/blob/v0.48.0/tangi-roadmap/TASKS.md) · [Baseline](BASELINE.md) · [Roadmap](README.md)

1. Parse, format, type-check and emit native requires, ensures, invariant, implies and the scoped result binding. Cover early returns, async completion and name collisions.
2. Generate, replay and shrink typed property inputs. Run generated tests on every test target and strip them from production.
3. Execute and prove the same clauses. Reject inconsistent assumptions and changed trusted specifications. Never convert an unsupported expression or solver failure into success.
4. Verify records, payload and unit variants, options and matches, including failing paths and concrete witnesses.
5. Diagnose statically invalid arguments and prove path-sensitive obligations in callers. Keep runtime checks for dynamic and foreign calls.
6. Require the original three-clause Wavelength visibility rule, the idempotence property, a broken patch and a weakened guarantee as acceptance cases.
7. Exercise both documentation audiences, examples, browser playground, formatter, language server, diagnostics, all editor grammars and installed parsing.

Promotion requires integrated review, local verification, measured archives, rollback checks and explicit approval of the tested head on [PR 27](https://github.com/cowgoesmeow/tangi/pull/27).
