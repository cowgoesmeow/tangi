# Floe roadmap

[Current tasks](TASKS.md) · [Measurements](BASELINE.md) · [Compatibility](COMPATIBILITY.md) · [0.31 roadmap](https://github.com/cowgoesmeow/privfloe/tree/v0.31.0-privfloe.1/floe-roadmap)

Prioritize readable application code, predictable inference, TypeScript adoption and fast feedback. There is no 1.0 deadline. Keep framework work with the framework and native packaging with napi-rs. Use problems found in real projects to choose changes.

## Release workflow

Use one temporary JJ workspace, one release bookmark and one draft PR to `dev` for the whole release. Resume them across sessions. Each task gets at least one separate commit and independent review, without a task workspace, bookmark or PR.

Verify and independently review the integrated candidate locally. Wait for explicit approval before merging into `dev` and promoting `dev` to `main`. After publication and verification, remove the clean, inactive, fully merged release workspace. Keep `default` and `floe-docs`. See the [release checklist](../.claude/skills/floe-release/SKILL.md).

## 0.32 — Correctness and mixed-language application development

Reject incompatible range patterns, make TypeScript guards sound and check that packed libraries expose what their declarations promise. Exercise independent consumers without workspace links.

Use checkout and account confirmation flows to test optional and asynchronous code. Measure first builds, watch invalidation, diagnostics and editor memory against 0.31. Preserve unsaved edits and project-specific compiler settings.

### Future 1.0 release decision

- Resolve reproducible wrong-code findings. Explain changes to accepted source, emitted behavior and public types. Rehearse the [1.x contract](COMPATIBILITY.md) with old and new consumers in both directions.
- Pass all mandatory gates on the reviewed tree, including nine performance budgets. Report regressions and missed stretch targets separately.
- Require native Linux x64, Linux ARM64 and Windows x64 evidence for published controls and staged candidate archives. Record install, upgrade and rollback separately from Kiri guest runs. Verify candidate downloads again after publication.
- Require an explicitly authorized production consumer upgrade and rollback. A local Wavelength rehearsal is useful but insufficient. Keep the candidate in draft if host access, deployment approval or evidence is missing.
- Independently review each task and the combined tree. Report the exact revision, measurements, remaining risks and upgrade notes. Wait for explicit release approval before publishing artifacts, the extension or the website.

## Performance targets

| Median workload | Stretch target |
|---|---:|
| First 1,000-file build | < 250 ms |
| Repeat 1,000-file build | < 20 ms |
| 64 open buffers, peak RSS | < 400 MiB |
| Worst dependency edit | < 60 ms |
| Shared dependency watch edit | < 100 ms |
| Warm 50-file check | < 4 ms |
| Editor burst peak RSS | < 50 MiB |
| Dependency churn peak RSS | < 90 MiB |

A missed stretch target guides the next round; it does not justify weakening compatibility or performance gates. Record ranges and failed attempts alongside gains in [measurements](BASELINE.md).

## Upgrade and rollback

Keep the previous pin, lockfile, API snapshot and deployable output together. Install the published version with `mise install github:cowgoesmeow/floe-releases@VERSION`, verify the active `floe --version`, restart the language server and rebuild. Compare public APIs and run callers before switching. Restore application and compiler together if a check fails.
