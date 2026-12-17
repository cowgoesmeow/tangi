# Release tasks

[Roadmap and merge policy](README.md) · [Previous release](https://github.com/cowgoesmeow/privfloe/tree/v0.6.0-privfloe.1/floe-roadmap/TASKS.md)

## 0.7.0-privfloe.1 — scalability and developer experience

- [x] 20. [Compiler scaling](https://github.com/cowgoesmeow/privfloe/pull/96). Avoid rescanning source prefixes for token positions. Target: 30% lower large-module compile time.
- [x] 21. [Persistent build cache](https://github.com/cowgoesmeow/privfloe/pull/93). Reuse verified output for closed Floe graphs across invocations. Target: 50% faster unchanged builds.
- [x] 22. [Mixed-language invalidation](https://github.com/cowgoesmeow/privfloe/pull/95). Trace local TypeScript, TSX and Floe dependencies and compare incremental output with clean builds.
- [x] 23. [Language server](https://github.com/cowgoesmeow/privfloe/pull/97). Cancel obsolete work during bursts. Target: 15% lower peak memory and faster diagnostics without losing edits.
- [x] 24. [Editor actions](https://github.com/cowgoesmeow/privfloe/pull/98). Offer imports, unused import removal, primitive type corrections and missing match branches; guard renames.
- [x] 25. [Test runner](https://github.com/cowgoesmeow/privfloe/pull/94). Run isolated suites concurrently, filter by name and rerun dependency users. Target: 40% faster multi-file tests.

Checks mark implementation and independent review, not attainment of a timing goal. See [measurements and limitations](BASELINE.md) for the comparison with 0.6.0.
