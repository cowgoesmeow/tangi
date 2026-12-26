# Release tasks

[Roadmap](README.md) · [Previous tasks](https://github.com/cowgoesmeow/privfloe/blob/v0.22.0-privfloe.1/floe-roadmap/TASKS.md)

## 0.23.0-privfloe.1 — language ergonomics

- [x] 144. Migrate another Wavelength business module and compare it with the original TypeScript. [#305](https://github.com/cowgoesmeow/privfloe/issues/305) · [PR #313](https://github.com/cowgoesmeow/privfloe/pull/313)
- [x] 145. Improve async matching and error propagation without changing suspension or evaluation order. [#306](https://github.com/cowgoesmeow/privfloe/issues/306) · [PR #317](https://github.com/cowgoesmeow/privfloe/pull/317)
- [x] 146. Preserve literal unions in exported functions and remove the Wavelength image-field workaround. [#307](https://github.com/cowgoesmeow/privfloe/issues/307) · [PR #318](https://github.com/cowgoesmeow/privfloe/pull/318)
- [x] 147. Improve partial record updates, nested spreads and destructuring inference. [#308](https://github.com/cowgoesmeow/privfloe/issues/308) · [PR #316](https://github.com/cowgoesmeow/privfloe/pull/316)
- [x] 148. Improve placeholder composition and callback inference, preserving input evaluation order. [#309](https://github.com/cowgoesmeow/privfloe/issues/309) · [PR #315](https://github.com/cowgoesmeow/privfloe/pull/315)
- [x] 149. Replace allocation-heavy collection pipelines with a single pass where semantics permit. [#310](https://github.com/cowgoesmeow/privfloe/issues/310) · [PR #314](https://github.com/cowgoesmeow/privfloe/pull/314)
- [x] 150. Improve warm CLI checks, repeat builds and editor memory; measure against published 0.22. [#311](https://github.com/cowgoesmeow/privfloe/issues/311) · [PR #319](https://github.com/cowgoesmeow/privfloe/pull/319)

Check strict TypeScript consumers, runtime behavior, editor support and examples for changed language behavior. Review each task before merging and review the integrated candidate before release.
