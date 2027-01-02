# Tangi roadmap

[Current tasks](TASKS.md) · [Beagle decisions and simplification review](BEAGLE.md) · [0.50 proposals](PROPOSALS.md) · [Measurements](BASELINE.md) · [Compatibility and rollback](COMPATIBILITY.md) · [Previous release](https://github.com/cowgoesmeow/tangi/releases/tag/v0.52.0)

**Goal:** A TypeScript team can move a domain module to Tangi, use it from an unchanged application, debug it in its normal editor, and ship or roll it back without maintaining a second implementation. Tangi should earn its place through precise types, readable data transformations, exhaustive matching and explicit failure handling. Keep JavaScript's ecosystem, framework tooling and deployment model.

This is the long-term plan, starting from 0.32. The milestones below are proposed outcomes, not release dates. Only [TASKS.md](TASKS.md) is a near-term execution list. Keep this document across releases; update the status, evidence and next decision rather than replacing it with another list of themes. There is no 1.0 deadline.

## Why change the plan?

| Recurring work | Evidence from shipped tasks | What should replace case-by-case fixes |
|---|---|---|
| Matching and evaluation | [0.30](https://github.com/cowgoesmeow/tangi/blob/v0.30.0/tangi-roadmap/TASKS.md) 231–232; [0.31](https://github.com/cowgoesmeow/tangi/blob/v0.31.0/tangi-roadmap/TASKS.md) 250–254; [0.32](https://github.com/cowgoesmeow/tangi/blob/v0.32.0/tangi-roadmap/TASKS.md) 270 | One set of rules tested against accepted source, rejected source and executed output |
| Optionality and inference | [0.29](https://github.com/cowgoesmeow/tangi/blob/v0.29.0/tangi-roadmap/TASKS.md) 216–220; 0.30 234, 240–241; 0.31 255–258; 0.32 271, 278 | A supported TypeScript subset, explicit exceptions and comparisons against real strict consumers |
| Fast feedback | 0.29 223; 0.30 238, 243; 0.32 279–286 | Separate budgets for work done, memory retained and time to correct diagnostics |

These are related failures, not proof of a single implementation defect. Plan the rules and measurements once. Change an implementation only when evidence identifies the cause.

## Sequence and status

**0.53: One contract from source to callers.** The [frozen scope](BEAGLE.md) covers the twelve findings from the fresh 0.52 Beagle port. Fix source corruption and check/build disagreements before adding call forms. Success means removing workarounds while preserving consumer types and runtime behavior, not maximizing translated lines.

| ID | Proposed slot | Outcome | Depends on | Status |
|---|---|---|---|---|
| C | 0.33 | [Trust the semantics](#c--trust-the-semantics) | Shipped 0.32 fixtures | Maintained at [42fb5e77](https://github.com/cowgoesmeow/tangi/blob/42fb5e77/tangi-roadmap/TASKS.md#candidate-evidence); reopen on a broken rule |
| T | 0.34 | [Move a module across the TypeScript boundary](#t--move-a-module-across-the-typescript-boundary) | C: values, effects, failure paths | [Shipped 0.34](https://github.com/cowgoesmeow/tangi/tree/v0.34.0/tangi-roadmap) |
| J | 0.35 | [Idiomatic output and precise absence](https://github.com/cowgoesmeow/tangi/tree/v0.35.0/tangi-roadmap) | C and T: evaluation and public boundaries | Shipped 0.35 |
| E | 0.36 | [Simplify application code](#e--simplify-application-code) | T: distinguish inference problems from missing syntax | [Shipped 0.36](https://github.com/cowgoesmeow/tangi/blob/v0.36.0/tangi-roadmap/TASKS.md) |
| S | 0.37 | [Finish the core library](#s--finish-the-core-library) | E: repeated application needs; C: semantics | Shipped 0.37 |
| P | 0.37 | [Meet build and watch budgets](#p--meet-build-and-watch-budgets) | C: clean-build equivalence; T: real projects | Shipped 0.37 |
| L | 0.37 | [Bound editor cost and stale state](#l--bound-editor-cost-and-stale-state) | P: dependency evidence; T: mixed workspaces | Shipped 0.37 |
| A | 0.37 | [Prove adoption and recovery](#a--prove-adoption-and-recovery) | C–L: supported workflows and budgets | Staged rehearsals shipped; native Windows and production evidence remain open |
| E2 | 0.38 | Everyday Floe | Mixed application and editor regressions | Shipped |
| T2 | 0.39 | [Tangi identity and onboarding](https://github.com/cowgoesmeow/tangi/tree/v0.39.2/tangi-roadmap) | Source, editor and distribution migration | Shipped 0.39.2 |
| E3 | 0.40 | [Open a file and start working](https://github.com/cowgoesmeow/tangi/tree/v0.40.0/tangi-roadmap) | T2, L, A | Shipped |
| E4 | 0.41 | [Language ergonomics and agent-readable semantics](https://github.com/cowgoesmeow/tangi/tree/v0.41.0/tangi-roadmap) | E3 | Shipped |
| A2 | 0.42 | Production adoption and autonomous programming | E4 | [Shipped](https://github.com/cowgoesmeow/tangi/tree/v0.42.0/tangi-roadmap) |
| E5 | 0.43 | Preserve absent, false and null settings without widening annotations | A2 | [Released](https://github.com/cowgoesmeow/tangi/releases/tag/v0.43.0) |
| C2 | 0.44 | Contracts, executable invariants, generated properties and shrinking | E5 | [Released](https://github.com/cowgoesmeow/tangi/releases/tag/v0.44.0) |
| C3 | 0.45 | Finite models, deterministic scheduling and replayable counterexamples | C2 | [Released](https://github.com/cowgoesmeow/tangi/releases/tag/v0.45.0) |
| C4 | 0.46 | Restricted proofs with explicit numeric semantics, assumptions and unknown outcomes | C3 | [Released](https://github.com/cowgoesmeow/tangi/releases/tag/v0.46.0) |
| A3 | 0.47 | Protected specifications, semantic context and checked agent refactors | C4 | [Released](https://github.com/cowgoesmeow/tangi/releases/tag/v0.47.0) |
| A4 | 0.48 | Validate mixed TypeScript adoption and rollback on a real application slice | A3 | [Released](https://github.com/cowgoesmeow/tangi/releases/tag/v0.48.0) |
| C5 | 0.49 | First-class contracts, generated properties, structural proofs and caller obligations | C2–C4, A3 | [Shipped 0.49](https://github.com/cowgoesmeow/tangi/tree/v0.49.0/tangi-roadmap); see V00 for suspension |
| D | 0.50 | [Derives and branded values](DESIGN-DECISIONS.md) | C5 suspension | [Shipped](https://github.com/cowgoesmeow/tangi/tree/v0.50.0/tangi-roadmap) |
| J2 | 0.51 | JavaScript interop, mutations and predictable lowering | D | [Shipped](https://github.com/cowgoesmeow/tangi/tree/v0.51.0/tangi-roadmap) |
| B | 0.52 | [Replace Beagle workarounds and test consumer compatibility](https://github.com/cowgoesmeow/tangi/blob/v0.52.0/tangi-roadmap/BEAGLE.md) | J2 | [Shipped and qualified](https://github.com/cowgoesmeow/tangi/blob/v0.52.0/tangi-roadmap/TASKS.md) |
| B2 | 0.53 | [Preserve one contract across source, generated code and consumers](BEAGLE.md) | B | [Scope frozen; implementation pending](TASKS.md) |


## 0.41 — Make intent checkable, including for agents

Use checkout and account confirmation to compare typed holes, named/default arguments, guards, multi-value matching, newtypes, explicit discards, error accumulation and type assertions with existing syntax. Keep one canonical spelling. Admit new syntax only where both programs benefit; record excluded alternatives and why. Include diagnostics for discarded promises and results. Exercise bounded concurrency, ordering, cancellation, timeouts, retry limits, rejection versus domain failure and cleanup under Bun and Node. Never turn sequential effects into parallel calls implicitly.

For autonomous programming, measure a cold start with just the repository, compiler and goal. Return versioned, deterministic JSON for capabilities, affected declarations, expected types, applicable functions, error causes and safe edits. Identify each edit by relative path, source revision and precise byte range. Reject stale or overlapping changes before writing anything. A second check after a successful repair must be clean and a second application must make no changes. Keep human diagnostics readable. No agent-only dialect, guessed casts, hidden network calls, automatic package installs or implicit code execution while inspecting a project.

## 0.42 — Prove autonomous adoption on real work

Run the same tasks against the previous release and candidate: implement checkout, repair a failed async write, add a variant, migrate a TypeScript module and update a consumer of a breaking API. Give the agent no human hints. Verify output with independent tests including ordering, invalid inputs and rollback. Record first-pass success, correction turns, context bytes, changed files, unrelated edits and final correctness. Include stale snapshots, untrusted workspaces and malicious instructions in source comments. No edits outside scope, credential reads or unapproved execution. Report failures as well as successes.

Expose bounded context and version-matched references from the compiler. Compare direct CLI use with opt-in MCP and project instructions before adding another protocol. Prefer queryable signatures and examples over dumping the repository. Keep inference, diagnostics and edits identical across clients. Remove facilities that increase context or side effects without improving task completion.

Prove adoption through affected builds and tests, dependency graphs, unused code, API impact, reversible migration, readable TypeScript, declaration parity, source maps through bundlers, opt-in production sources, test exclusion, table/property/snapshot and type-error tests, coverage, executable documentation and searchable standard-library signatures. Check runtime integrations in disposable projects before documenting them.

Test the same workflows throughout. Start recording costs and friction in C, not six releases later. Run existing regression gates every release. Reserve deep optimization for P and L unless a gate fails. Start arranging native host access and an authorized production rehearsal now; neither is permission to deploy.

## Shared application evidence

Use one set of realistic scenarios instead of inventing a new demo for every task. Record the input, expected result or failure, public types, observable side effects and any manual steps. Use a TypeScript counterpart for comparison, not as the definition of Tangi semantics.

| Scenario | Exercise | Acceptance evidence |
|---|---|---|
| [Checkout](../site/src/content/docs/tutorials/checkout.md) and local `tangi-test` storefronts | Validate input, price an order, handle missing and falsy values, render through TypeScript | Both handlers agree on status, totals and error cases. Count casts, redundant annotations, wrappers and duplicated models. |
| [Account confirmation](../examples/hono-api/src/confirm.tg) and [backend](../site/src/content/docs/tutorials/backend.md) | Await a lookup, propagate absence, save once, distinguish domain failure from rejection | Assert the return value and ordered call trace on every path. No write after a failed lookup. |
| [Readings CLI](../site/src/content/docs/tutorials/readings.md) | Parse strings and JSON, validate batches, group, sort and summarize | Compare empty, invalid, mixed and valid inputs, deterministic output and failure status on Bun and Node. |
| [Packed monorepo](../crates/tangi-cli/tests/packed_monorepo.rs) and [inference fixtures](../crates/tangi-cli/tests/inference_parity.rs) | TypeScript SDK → Tangi library → strict TypeScript consumer | Pack independently, remove producer sources, install in a clean consumer and run accepted and rejected examples. |
| [Wavelength rehearsal](../scripts/verify-wavelength.sh) | Replace bespoke generation, check public declarations and restore the old toolchain | Only use authorized disposable copies of `wavelength-tangi`. Compare generated API, package tests, application output and rollback. Never require private code for a public regression test. |

Keep deterministic reproductions in the repository. Record private-project observations as counts and sanitized examples. If access is missing, mark that evidence unavailable; do not substitute a toy fixture for a production result.

## C — Trust the semantics

**Decision:** Which programs should check, and what must observable execution preserve? Start with [language semantics](../docs/site/src/content/docs/docs/reference/semantics.md), not emitted code snapshots.

1. Map subject types to legal patterns, binding types, coverage and reachability. Include nested unions, records, tuples, array lengths, ranges, guards and wildcards. Distinguish an invalid pattern from an unreachable one.
2. Define evaluation order and multiplicity for calls, pipes, placeholders, record spreads, branches, callbacks and async propagation. Use getters and counters to detect duplicate, skipped or reordered effects.
3. Cross absence, omission, `null`, `undefined`, falsy values and sparse arrays with equality, collection operations and foreign calls. Specify where Tangi intentionally differs from JavaScript.
4. Extend existing checker, runtime and LSP fixtures with bounded combinations. Use a small independent reference calculation or explicit expected trace. Minimize any counterexample and retain it. Do not generate expected results from the emitter under test.

**Exit:** Each supported rule has an executable example and every restriction a negative case with a useful source span. For finite pattern domains, compare coverage predictions with enumeration. Check representative programs through both emitted TypeScript and JavaScript. No unexplained disagreement or outstanding reproducible wrong code. A new pattern or lowering must extend these cases before it ships.

## T — Move a module across the TypeScript boundary

**Decision:** Publish what Tangi understands directly, what requires a typed adapter and what it rejects. Do not build a second TypeScript compiler.

| Boundary | Required cases | Failure to prevent |
|---|---|---|
| Imported calls | Contextual callbacks, generic constraints and defaults, overload selection, rest and optional arguments, promises and pipes | A rejected call succeeds or a result silently widens to `any` |
| Data shapes | Literal unions, discriminants, readonly arrays, tuples, optional keys, index signatures and supported mapped types | Lost narrowing, conflating omitted with explicitly undefined, unsafe indexing |
| Public declarations | Re-exports, aliases, recursive records, branded inputs, generic results, grouped intersections and unions | Public types depend on an unavailable private name or lose assignability |
| Resolution and delivery | ESM export conditions, wildcard exclusions, workspace links, generated siblings, helpers and source maps | A source checkout works but a packed consumer loads the wrong code or cannot resolve a type |

- Give each row direct, adapter or unsupported status at the level of individual constructs. For direct cases compare inference and negative diagnostics to strict TypeScript, including `exactOptionalPropertyTypes` and `noUncheckedIndexedAccess`. Test difficult combinations, not just isolated features.
- Reuse the [real package corpus](../experiments/tsrs-interop/fixtures) and pinned TypeScript versions. Cover a schema library, query builder, HTTP handler and React callback. Use framework tools for JSX, bundling and routing.
- For an adapter, document one minimal typed boundary and why direct support is inappropriate. For unsupported input, diagnose at the caller with a remedy. Never substitute an unchecked cast for inference.

**Exit:** Every matrix case is classified, with no unexplained positive or negative parity differences in the direct set. Supported SDK examples need no casts or duplicate declarations solely to appease Tangi. Type-check callers independently of generated bodies, verify runtime exports, run packed consumers and restore the previous API. New SDK bugs extend the relevant row, not a new general interop initiative.

## E — Simplify application code

**Decision:** Remove accidental work before adding syntax. Keep `const` for values and `fn` for declarations. Do not add a second declaration style, new mutation model or framework DSL without a separate design decision.

1. Write comparable solutions for checkout, confirmation and readings. Include adding a new variant, changing an optional field and introducing an async failure. Record where edits, errors and type changes propagate.
2. Count redundant annotations, casts, conversion helpers, nested control-flow levels and manual build steps per scenario. Distinguish unavoidable business logic from language workarounds. Preserve the before examples and ask whether a TypeScript reader can predict the behavior.
3. Try, in order: fix inference or diagnostics; teach an existing idiom; add a library composition; only then propose syntax. Examine `?`, `collect`, `use`, match, pipes and record updates together. Do not conflate an absent value with a rejected promise.
4. Require the same unmet need in two independent workflows for new syntax. Show the smallest before/after, alternatives, evaluation rules, ambiguity, error messages and migration cost. Get a design decision before implementation.

**Exit:** Every recorded workaround has a removed, documented or deliberately retained disposition with a reason. No supported scenario needs an unchecked cast, repeated effect or manual generated-file edit. Demonstrate reductions against the baseline without hiding work in helpers. If existing constructs suffice, close E without new syntax. Any accepted change includes formatter, parser, LSP, grammars, examples, site and LLM reference coverage.

## S — Finish the core library

**Decision:** Own operations where Tangi's types or semantics improve the result. Reuse platform APIs and npm for the rest. The inventory starts from the [existing registry](../crates/tangi-core/src/stdlib) and [runtime audit](../crates/tangi-core/tests/stdlib_audit_runtime.rs), not a wishlist of method names.

| Family | Settle once | Examples to test |
|---|---|---|
| Array, Map, Set, Record | Equality, ordering, duplicates, own keys, mutation and missing values | Empty and sparse inputs, repeated keys, absent versus undefined, structural equality |
| Option, Result, Promise | Map versus flatten, recovery, fail-fast versus accumulation, sequencing | `Some(false)`, zero, empty strings, first error, multiple errors, rejected promise, callback count |
| String, Number, Math, Regex | Index units, parsing, invalid values and boundary behavior | Unicode, empty separators, zero, non-finite numbers, invalid patterns |
| JSON, HTTP, URL, dates and host APIs | Where typed conversion ends and validation or host behavior begins | Malformed data, missing fields, unavailable runtime, time zones and encoded input |

Inventory each public operation once: signature and generics, callback contract, direct and piped forms where supported, failure behavior, runtime dependencies and documented example. Derive coverage checks from existing metadata where possible. Do not maintain a second handwritten signature registry.

**Admission:** Fill a gap only if two applications repeat a nontrivial operation or a current API violates a contract. Prefer a composable primitive to aliases. Leave schema validation, full date libraries, networking clients, UI state and database frameworks to their ecosystems. Document the import or adapter instead.

**Exit:** Every public operation has a classified contract and coverage or an explicit documented exclusion. New operations require inference, runtime, edge-case and editor examples. Record accepted additions, deprecations with replacements, and deliberate omissions. Reopen for a violated contract or new qualifying use case, not to grow the method count.

## P — Meet build and watch budgets

**Decision:** Eliminate unnecessary work while preserving clean-build behavior. Measure first; these are investigation paths, not predetermined rewrites.

1. Split first-build time into discovery, dependency resolution, parsing/checking, TypeScript probes, emission and writes. Record counts as well as time. Optimize the dominant measured stage first.
2. Separate no-op rebuilds, private body changes, public signature changes and shared-dependency edits. Track files read, checked, emitted and rewritten. A no-op should not rewrite unchanged artifacts; a private edit should not invalidate unrelated packages.
3. Exercise rename, deletion, dependency changes, config and lockfile changes, failed builds and recovery. Compare the resulting file set, public declarations, diagnostics and runtime results against a clean build. Preserve the last successful output on failure.
4. Keep generated runtime and bundle-size checks separate from compiler speed. Reject a faster compiler that changes effects, leaves stale files or shifts the cost into application startup.

**Exit:** First build, repeat build, warm check and watch targets below are met on comparable runs or individually dispositioned under the budget policy. Publish profiles, work counts and clean-build equivalence evidence. Keep only optimizations that materially reduce the measured bottleneck.

## L — Bound editor cost and stale state

**Decision:** Measure time to a correct answer, not just request throughput. Separate live working sets from memory retained after a document closes.

1. Measure 1, 16 and 64 open documents, a short typing burst, dependency churn, close/reopen and return to idle. Attribute memory to source text, syntax, typed trees, indexes, dependency state and queued analyses. Distinguish allocator RSS from live allocations.
2. Profile redundant reanalysis, cancellation and repeated work across requests. Share only immutable state with explicit invalidation. Do not trade lower memory for rechecking the whole project on each keystroke.
3. Replay unsaved edits, dependency close, rename, delete, restart and nested workspace changes. Check completion, hover, definitions, references, formatting, diagnostics and quick fixes against the current document version. Compare saved diagnostics with CLI output.
4. Use actual Neovim and VS Code profiles. Exercise standalone files, different compiler pins, wrappers, sibling dependency watches and tasks finishing out of order. Require one owning client and no stale edits or results.

**Exit:** Open-buffer, churn, burst and worst-edit targets are met or individually dispositioned. Repeated close cycles show no unbounded retained state. Both editors pass the same workflow, including upgrade and rollback. A new editor integration must pass it before being called supported.

## Performance targets

[0.32 measurements](BASELINE.md#032-qualification) are a fixed planning reference, not a substitute for the previous-release control. Values are medians; the dependency-edit row is the median of session maxima.

| Owner | Workload | 0.32 | Stretch target |
|---|---|---:|---:|
| P | First 1,000-file build | 338.3 ms | < 250 ms |
| P | Repeat 1,000-file build | 23.7 ms | < 20 ms |
| P | Shared dependency watch edit | 163.6 ms | < 100 ms |
| P | Warm 50-file check | 5.29 ms | < 4 ms |
| L | 64 open buffers, peak RSS | 533.5 MiB | < 400 MiB |
| L | Worst dependency edit | 82.5 ms | < 60 ms |
| L | Editor burst peak RSS | 63.2 MiB | < 50 MiB |
| L | Dependency churn peak RSS | 149.1 MiB | < 90 MiB |

- **Release gates:** keep all nine fast budgets and 16 calibrated scale limits. Compare staged executables on the same host, calibrate before measuring the candidate, retain raw observations, report ranges and rerun noisy failures with longer alternating pairs at unchanged limits. Report the first failure too. In 0.32 the six-pair dependency tail missed its limit even though twelve pairs passed.
- **Long-term targets:** require two independent comparable runs to mark a target met. A miss is not a release blocker. To close P or L with a miss, record the measured cause, attempted changes, rejected tradeoff, accepted residual cost, explicit approval and a numerical or workload-based trigger for revisiting it. Never silently relax a target.
- **After closure:** compare new releases with both the previous release and the last accepted milestone baseline on comparable hardware. Investigate cumulative drift even when individual releases pass. If hardware or harness changes, remeasure the control before comparing.

## A — Prove adoption and recovery

**Decision:** Can a team safely adopt Tangi incrementally, keep the rest of the application in TypeScript, and leave again?

- Start from an existing TypeScript application and a clean machine. Install through mise, add one Tangi module, configure imports, exercise the editor and build in CI-style isolation. Repeat for a library and an application. Count manual steps and document ownership of generated files and caches.
- Exercise opt-in `./helpers` without adding it to the root entry point. Verify ESM exports, declaration lookup, source maps and useful stack traces. Deploy an artifact without the compiler or producer source. Keep native packaging with napi-rs; do not add another package manager, JSX compiler or framework runtime.
- Rehearse a breaking edit, a compatible upgrade and rollback with the previous pin, lockfile, API snapshot and deployable output. Verify the restored application, not just `tangi --version`. Publish the supported combinations and explicit limits.
- For [#439](https://github.com/cowgoesmeow/tangi/issues/439), capture native Linux x64, Linux ARM64 and Windows x64 install, upgrade and rollback evidence for staged and published binaries. Report Kiri separately. For [#440](https://github.com/cowgoesmeow/tangi/issues/440), obtain explicit authorization for a real production consumer, owner, success criteria and rollback procedure before making changes.

**Exit:** A clean consumer can follow the published instructions without hidden scripts, generated-file edits or a checkout of the compiler. Record native and production evidence separately. If either is unavailable, keep the corresponding issue open and stay on 0.x. A disposable rehearsal is not production evidence.

## Maintenance and release decisions

**Planning rule:** The owner of a milestone records its final decision here: status, reviewed revision, evidence links, exceptions and reopening triggers. Use `Planned → Active → Maintained` or `Blocked` with the exact missing dependency. Work already proven by an existing fixture counts; do not rebuild it for a new milestone.

| Intake | Action |
|---|---|
| Wrong code, lost output, silent type unsoundness or a mandatory budget failure | Interrupt the current milestone, minimize the example, fix it and extend the permanent gate. |
| A supported workflow regresses | Reopen only the broken contract. Add a regression to the owning suite and close it when the evidence passes. |
| A new convenience or SDK request | Record a concrete example and frequency. Apply the E/S admission rules or T classification before scheduling. |
| No new evidence | Run the existing gates. Do not schedule another broad audit or carry a generic improvement task forward. |

At each milestone boundary, compare results with the stated exit, record intentional omissions and select the next unblocked outcome. A release may contain several related fixes; it does not need a task from every area or a fixed task count. A change to a maintained rule must update its tests, documentation and migration guidance in the same change.

### Release workflow

Use [one temporary JJ workspace and one draft PR](../.claude/skills/tangi-release/SKILL.md) to `dev` per release. Commit tasks separately. Request one integrated review before packaging and follow the [candidate gates and rerun rules](../.claude/skills/tangi-release/references/candidate.md). Keep the previous task list linked by tag. Wait for explicit approval before promotion or publication. Remove only the verified, inactive and fully merged release workspace; preserve `default`, `tangi-docs` and other projects.

### Upgrade and rollback

Keep the previous pin, lockfile, API snapshot and deployable output together. Install the published version with `mise install github:cowgoesmeow/tangi@VERSION`, verify the active `tangi --version`, restart the language server and rebuild. Compare public APIs and run callers before switching. Restore application and compiler together if a check fails.

### When to consider 1.0

After the planned outcomes have evidence, use a stabilization period to run existing applications without expanding the language. Require two consecutive published 0.x releases with no unresolved wrong-code or data-loss reports, no unexplained compatibility differences and all mandatory gates passing. Exercise old and new consumers in both directions. A breaking public change restarts that observation period.

Apply the [freeze contract and RC blockers](COMPATIBILITY.md#rc-blockers), including both external issues. Missing native access, production authorization or evidence means no RC. A missed stretch target alone does not. Make the 1.0 decision separately; completing this roadmap does not authorize an RC, deployment or release.
