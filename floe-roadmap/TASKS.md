# Release tasks

[Roadmap](README.md) · [Previous tasks](https://github.com/cowgoesmeow/privfloe/blob/v0.14.0-privfloe.1/floe-roadmap/TASKS.md)

## 0.15.0-privfloe.1

- [x] 75. [Consumer upgrade](https://github.com/cowgoesmeow/privfloe/pull/210): pinned published 0.14 in `wavelength-floe`, migrated month conversion and checked both directions of the declaration API. The 42 utility tests, backend presenter and isolated 0.13 rollback passed. Candidate tests used disposable copies.
- [x] 76. [Startup](https://github.com/cowgoesmeow/privfloe/pull/212): defer unused fingerprints while preserving content validation on cache hits.
- [x] 77. [Large projects](https://github.com/cowgoesmeow/privfloe/pull/213): reuse resolution-local configuration lookups and select incremental outputs via reverse imports.
- [x] 78. [Editor refresh](https://github.com/cowgoesmeow/privfloe/pull/214): reuse validated dependency state, gate stale reads and measure [churn and latency](BASELINE.md).
- [x] 79. [SDK inference](https://github.com/cowgoesmeow/privfloe/pull/211): check Zod transformations and overloaded TanStack queries in strict consumers and at runtime.
- [x] 80. [Onboarding](https://github.com/cowgoesmeow/privfloe/pull/215): suggest runtime repairs, respect configuration precedence and explain migration boundaries.
- [x] 81. [Platform rehearsal](https://github.com/cowgoesmeow/privfloe/pull/216): install 0.14, upgrade to the candidate and roll back. Strict declarations and Node/Bun consumers passed all three stages on Linux x64, Linux ARM64 via QEMU and Windows x64 via Wine.

[Integration lint fixes](https://github.com/cowgoesmeow/privfloe/pull/217) passed strict Clippy. The [native Windows and production handoffs](COMPATIBILITY.md#native-windows-handoff) remain outstanding before RC1. Neither a Wine run nor an isolated consumer rebuild verifies those environments.
