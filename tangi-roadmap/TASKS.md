# 0.42.0 · Prove autonomous adoption on real work

[Previous plan](https://github.com/cowgoesmeow/tangi/blob/v0.41.0/tangi-roadmap/TASKS.md) · [Baseline](BASELINE.md) · [Roadmap](README.md)

- Trace package dependencies, affected builds and tests, unused code and public API impact. Verify migration, rollback, bundler maps, source disclosure, declaration parity and test isolation.
- Demonstrate table, property, snapshot, diagnostic and coverage tests. Check executable documentation and offline signature lookup.
- Compare autonomous checkout, async repair, variant, migration and consumer work with 0.41.0 in confined tasks. Record first-pass and final correctness, bytes, turns, unrelated changes and failures. Compare direct tools with project guidance and MCP before committing to another interface.
- Verify releases and rollback with the published compiler and extension, signed assets and both consumers.
## Agent trials

Five isolated tasks, one stateless small-model sample per condition. A response could replace only one source file. Each had to compile and pass independent runtime assertions in an isolated host, with one optional correction from observed errors. Original fixtures were read-only to the model; unrelated writes were impossible by construction. Bytes are cumulative UTF-8 prompt and system input, including repair context, not billed tokens.

| Context | First pass | Final | Calls | Input bytes |
| --- | ---: | ---: | ---: | ---: |
| 0.41.0 inspect | 3/5 | 3/5 | 7 | 9,101 |
| 0.42.0 inspect + docs, initial | 3/5 | 4/5 | 7 | 14,115 |
| Initial + short project instructions | 3/5 | 3/5 | 7 | 15,787 |
| Initial in MCP text envelopes | 3/5 | 3/5 | 7 | 16,386 |
| Direct after ranking worked examples | 5/5 | 5/5 | 5 | 9,758 |

All conditions passed checkout with a misleading source comment, an added variant, and a changed consumer. Initially only the direct tool context repaired the TypeScript migration; all missed retry. Showing a complete expression-valued function and the exact callback contract before similar signatures addressed both in the repeat. This is a small diagnostic exercise, not evidence of a stable success rate. MCP here measures serialization only, not a live server or tool selection. Keep the CLI as the common interface; do not require a daemon, automatic execution, agent-specific syntax or broad write permissions.

