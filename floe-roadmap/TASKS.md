# Release tasks

[Roadmap](README.md) · [Previous tasks](https://github.com/cowgoesmeow/privfloe/blob/v0.15.0-privfloe.1/floe-roadmap/TASKS.md)

## 0.16.0-privfloe.1

- [x] 82. Upgrade `wavelength-floe` to published 0.15 and migrate experience ordering with caller, API and rollback checks. [Consumer qualification](https://github.com/cowgoesmeow/privfloe/pull/222) · [conditional fix](https://github.com/cowgoesmeow/privfloe/pull/223)
- [x] 83. [Parallelize full-content compiler fingerprints](https://github.com/cowgoesmeow/privfloe/pull/228) with bounded memory.
- [x] 84. [Reuse filesystem probes](https://github.com/cowgoesmeow/privfloe/pull/221) within a project graph and measure 1,000-file builds.
- [x] 85. [Retire stale revisions and coalesce watched edits](https://github.com/cowgoesmeow/privfloe/pull/226). Measure peak memory and latency with changing TypeScript signatures.
- [x] 86. [Control CPU affinity, binary placement and cache isolation](https://github.com/cowgoesmeow/privfloe/pull/225) in paired runs.
- [x] 87. [Convert terminal guards and explain unsafe migrations](https://github.com/cowgoesmeow/privfloe/pull/224).
- [x] 88. [Audit 1.0 compatibility](https://github.com/cowgoesmeow/privfloe/pull/227) and rehearse install, upgrade and rollback on all three archives.

[Integration review fixes](https://github.com/cowgoesmeow/privfloe/pull/229) cover async branch timing, diagnostic accuracy and the Neovim probe. See [measurements](BASELINE.md) for target misses and [RC blockers](COMPATIBILITY.md#rc-blockers) for outstanding native and production evidence.
