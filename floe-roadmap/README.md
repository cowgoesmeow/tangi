# Floe roadmap

[Current tasks](TASKS.md) · [Measurements](BASELINE.md) · [Compatibility](COMPATIBILITY.md) · [Previous roadmap](https://github.com/cowgoesmeow/privfloe/tree/v0.27.0-privfloe.2/floe-roadmap)

Prioritize readable application code, predictable inference, TypeScript adoption and fast feedback. There is no 1.0 deadline. Keep framework work with the framework and native packaging with napi-rs. Use problems found in real projects to choose changes.

## 1.0 RC1 — Stabilization and compatibility

Bring all ten workstreams into one candidate based on `dev`, including the publisher fix from [#430](https://github.com/cowgoesmeow/privfloe/pull/430). Compare against `0.27.0-privfloe.2`. No interim 0.28 or 0.29 release. The [napi-rs experiment](https://github.com/cowgoesmeow/privfloe/issues/408) remains separate.

Arrange native hosts and consumer approval early. Establish compiler correctness and real TypeScript boundaries before changing inference or generated code. Exercise the resulting behavior in both editors and the mixed playground, then measure the combined candidate before freezing contracts.

### Release decision

- Resolve the three known test failures and every reproducible wrong-code finding. Explain changes to accepted source, emitted behavior and public types. Rehearse the [1.x contract](COMPATIBILITY.md) with old and new consumers in both directions.
- Pass all mandatory gates on the reviewed tree, including nine performance budgets. Report regressions and missed stretch targets separately.
- Require native Linux x64, Linux ARM64 and Windows x64 evidence for published controls and staged candidate archives. Record install, upgrade and rollback separately from Kiri guest runs. Verify candidate downloads again after publication.
- Require an explicitly authorized production consumer upgrade and rollback. A local Wavelength rehearsal is useful but insufficient. Keep the candidate in draft if host access, deployment approval or evidence is missing.
- Independently review each task and the combined tree. Report the exact revision, measurements, remaining risks and upgrade notes. Wait for explicit release approval before publishing artifacts, the extension or the website.

## Performance targets

| Median workload | Stretch target |
|---|---:|
| First 1,000-file build | < 250 ms |
| Repeat 1,000-file build | < 30 ms |
| Warm 50-file check | < 4 ms |
| Editor burst peak RSS | < 50 MiB |
| Dependency churn peak RSS | < 90 MiB |

A missed stretch target guides the next round; it does not justify weakening compatibility or performance gates. Record ranges and failed attempts alongside gains in [measurements](BASELINE.md).

## Upgrade and rollback

Keep the previous pin, lockfile, API snapshot and deployable output together. Install the published version with `mise install github:cowgoesmeow/floe-releases@VERSION`, verify the active `floe --version`, restart the language server and rebuild. Compare public APIs and run callers before switching. Restore application and compiler together if a check fails.
