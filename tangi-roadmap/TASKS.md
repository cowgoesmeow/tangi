# 0.45.0 · Explore and replay finite schedules

[Previous plan](https://github.com/cowgoesmeow/tangi/blob/v0.44.0/tangi-roadmap/TASKS.md) · [Baseline](BASELINE.md) · [Roadmap](README.md)

- Check the initial state, explore every reachable transition in breadth-first order, and report a shortest failing schedule. Reject invalid bounds and state IDs instead of silently dropping transitions.
- Replay explicit action lists with the same checks. Demonstrate a scheduling bug with a known smallest counterexample.
- Check the generated API in strict TypeScript, actual test hosts, the browser, and the language server. Explain why finite exploration does not cover unmodelled application behavior.
- Compare against 0.44.0, including rollback, both consumers and the signed distribution matrix.
