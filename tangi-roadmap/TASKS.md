# 0.46.0 · Prove restricted application rules

[Previous plan](https://github.com/cowgoesmeow/tangi/blob/v0.45.0/tangi-roadmap/TASKS.md) · [Baseline](BASELINE.md) · [Roadmap](README.md)

- Check pure typed implementation and postcondition functions, with an optional satisfiable precondition, using local Z3. Never execute the module.
- Specify Boolean and signed 32-bit integer inputs, exact safe arithmetic, and unsupported constructs. Only report proof on unsatisfiability of the violation.
- Test real solver outcomes, witness values, invalid assumptions, missing solver, unsupported programs and the human guide. Include machine-readable outcomes.
- Compare against 0.45.0, including rollback, both consumers and the signed distribution matrix.
