# Verification, distribution and release gates

## Test contract

Reuse existing Rust fixtures and local checks where possible. Each case declares expected compile result, diagnostic codes/spans (negative cases), optional TS consumer files, expected runtime values and selected target. A test runner should create a clean temp project, compile, validate generated TS with pinned official TypeScript, execute output on Node and optionally Bun, compare structured results, and retain logs on failure. Never treat compiler success alone as proof of semantics. Use spec-defined expected outcomes rather than legacy output for known bugs.

| Suite | Minimum cases |
|---|---|
| Syntax | valid/invalid syntax, Unicode, recovery, precedence |
| Names | aliases, shadowing, same-name declarations across modules, built-in collisions |
| Types | inference, generics, overloads, closures, recursion, invalid calls, variance policy |
| Match | exhaustive/nonexhaustive, guards, payloads, scrutinee exactly once |
| Pipes | precedence, partial application, argument checking, lexical shadowing |
| Error handling | early Result return, sync throw, rejected promise, nested wrappers, trusted calls |
| Boundary | null vs undefined vs omitted, nested Option/Result, unknown validation, invalid record fields |
| Interop | TS→Floe, Floe→TS, reexports, npm, aliases, workspace, ambient types, conditional exports |
| Emit | strict TS, JS execution, declarations, source maps, hygienic generated names |
| Build | clean reproducibility, stale output pruning, failed build, path containment, concurrent build policy |
| Incremental | source/dependency/config/compiler/version changes, rename/delete, clean equivalence |
| Editor | hover, definition, diagnostics, UTF-16 positions, dependency changes |
| Formatter | idempotence, AST equivalence ignoring trivia, comment contents and attachment |

Example semantic fixture (pseudocode; adapt to frozen syntax): a foreign function increments a counter and returns a variant; match against multiple guarded arms; assert counter equals one. For invalid pipe arguments assert a source diagnostic and no emitted deployable output. For async error conversion exercise both immediate throw and rejection, and verify trusted functions do not catch either implicitly.

## Local verification stages

1. `cargo fmt`, Clippy, Rust tests, existing CLI/LSP/grammar jobs.
2. Compiler semantic fixtures (positive, negative, runtime); fuzz smoke seeds.
3. Check all generated example bodies and new fixtures with strict official TypeScript, no `@ts-nocheck` and zero diagnostics.
4. TSRS/reference differential suite, version-pinned; test snapshots and virtual files.
5. Mixed project build and consumer declaration checking; Node and Bun runtime tests.
6. Clean vs incremental comparison and output containment tests.
7. Release artifact smoke test on fresh Linux runner; add macOS/Windows only when supported.

Fail on unexpected diagnostics, wrong output, panic, timeout or empty test selection. Keep intentional unsupported fixtures as explicit expected diagnostics, not skipped successes. No permanent `continue-on-error` for release gates.

## Performance and robustness

Record baseline cold compilation, warm single-file update, foreign query latency, LSP request p50/p95, memory RSS and emitted runtime performance. Use pinned project fixtures, identical hardware and versions, repeat measurements. Initial gate: no unexplained regression greater than 20% on measured critical paths (proposed policy; adjust after baseline). Correctness takes precedence over speed. Fuzz parser/checker/lowering with bounded source sizes and timeouts; retain crash reproducers. Include recursive types, nested generics, pathological patterns and malformed source. Prevent deep recursion crashes with cycle detection or bounded diagnostics.

`bun run verify` includes the [mutation corpus](../crates/floe-core/tests/robustness.rs) with a 30-second timeout. Inputs are limited to 8 KiB. Replay with `timeout 30s cargo test --locked --profile ci -p floe-core --test robustness -- --nocapture --test-threads=1` after building the suite. The last printed mutation identifies a failing case. Keep minimized failures as individual regressions.

For a paired Linux comparison, save the baseline `target/ci/floe` outside the build directory, build the candidate with the same locked profile and Rust flags, then run `taskset -c 3 bun run verify:performance /path/to/baseline` on an idle host (choose an available performance core). The [probe](../scripts/verify-performance.ts) alternates binary order over six pairs. It reports p50/p95 and fails on a median increase over 20%. Foreign latency measures a warm edit through diagnostics for a generic TS call, not just TSRS internals. RSS is the LSP process high-water mark. Do not compare absolute times across hosts or profiles.

For the 19-file mixed graph, run `cargo test --locked --profile ci -p floe-core --test project_state profile_mixed_graph -- --ignored --nocapture` alone. Each of 20 rounds compares one entry’s code including inline map, dependencies and diagnostics with a fresh compiler. Cold starts include project construction; edits reuse a primed TSRS revision. Export changes and deletion reuse syntax, not the foreign session. Config and lockfile changes reopen the project. Timings exclude fixture writes and the clean oracle. Linux VmHWM covers the whole test process, including the oracle.

## Build and integration spec

Initial supported deployment: ESM, Linux, pinned Node and Bun, Bun package installation, existing tsconfig. Target output may be `.ts/.tsx` for migration or `.js/.mjs` plus `.d.ts` for deployment. Compiler and plugins are development dependencies. Prebuilt consumers do not need a compiler. Document any shared runtime helper package/version if introduced. Release binary and native packages must use matching ABI versions and include dependency license notices. Pin exact compiler version in each project; no automatic upgrades.

Proposed npm/Bun consumer scripts (not implemented commands):

```json
{
  "scripts": {
    "check": "floe check src && bun check --no-script",
    "build": "floe build src --emit js,dts",
    "test": "bun test"
  }
}
```

If a project needs bundling, run the chosen bundler after or through the compiler integration; the exact paths and tsconfig need to be established by the mixed-project fixture. Never imply these scripts work unchanged in upstream alpha.5.

N-API target (later): persistent Compiler session with project root, updateFiles, check, compile, close; results include code/declarations/maps/structured diagnostics. Asynchronous worker ownership must respect TSRS snapshot lifetimes and Oxc arenas; test concurrent request cancellation and shutdown. CLI remains usable without native JS binding. Bun/Vite plugins share output manifest, project root and watch invalidation instead of separate path calculators.

## Dogfooding stages

1. Small mixed backend: TS Hono routes and DB adapter, Floe domain validation and error propagation, tests in TS. Test deployment on Node/Bun. Keep authentication, authorization and other critical logic in established TS until stable.
2. LLM agent or data transformation project: TS SDK/streaming adapter, Floe domain state, pure transformations and error handling. Test real async calls and generic results. Keep complex third-party type-heavy integrations in TS until support is proven.
3. Optional React UI slice: typed props/hooks/JSX; only after automatic runtime and declaration cases pass.

Each project should have a clean rebuild, rollback to last pinned compiler, generated TS escape hatch, independent test suite and no hidden compiler warnings. Track compiler bugs found during use as regression fixtures. Avoid putting the experimental compiler in safety-critical or financially sensitive paths initially.

## Personal stable release checklist

- [x] [Supported subset and ABI](../docs/spec/semantics.md) documented; negative fixtures exercise unsupported forms.
- [x] ABI 1 confirmed: keep erased Option and reject ambiguous payloads. No tagged wire migration.
- [x] P0 semantic fixtures pass; no known critical semantic issue in the tested subset.
- [x] Strict TypeScript checks pass without suppression on all four examples.
- [x] Bidirectional imports and declarations verified at runtime and compile time.
- [x] Determinism, stale-file pruning, watch invalidation and clean equivalence tested.
- [x] Source maps and essential editor diagnostics tested; format-on-save remains guarded.
- [x] TSRS/Oxc, toolchain and lockfiles pinned; notices checked and Linux x64 packs reproducible on the same host.
- [x] [Both services](STABILIZATION.md#task-22--release-readiness) tested in fresh trees before, during and after rollback.
- [x] [Release notes](../CHANGELOG.md#unreleased) state limitations, compatibility matrix and migration instructions.

- [x] Local strict Clippy gate: `cargo clippy --locked --profile ci -- -D warnings`.

This is a scoped personal-production release, not a claim of full language conformance or universal ecosystem support.
