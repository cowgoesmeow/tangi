# Tangi language design decisions

This is the agreed direction after 0.49.0, **not a list of shipped features**. It records why we chose these designs so future proposals, compiler work and project guidance do not reopen decisions by accident. For current behavior consult the release's [language reference](../docs/llms.txt). For individual decisions, exceptions, open questions and tentative sequencing see [PROPOSALS.md](PROPOSALS.md). Keep [tutorial examples](DOC-EXAMPLES.md) separate until verified against a release candidate.

## What makes a feature worth adding?

1. Start with a realistic task. Compare the entire Tangi solution with idiomatic TypeScript, including validation, errors, cleanup and interoperability. Shorter is useful when it makes responsibilities clearer. Prefer a named lambda over a clever shorthand if it reduces the chance of a mistake.
2. Prefer ordinary values, functions and platform protocols. Adopt useful ideas from Effect without requiring an effect interpreter, dependency container, custom scheduler language or hidden execution context. Reach for a library operation before adding syntax.
3. Keep important choices visible: checked construction, structural comparison, transformations, retries, concurrent work, discarding failures and generated public capabilities. Infer mechanical details such as nested codec types and whether a computation needs to await.
4. Preserve observable JavaScript behavior. Evaluation order, repeated side effects, promise rejection, object identity, cancellation and cleanup are part of the contract. Do not remove checks or change timing to improve a benchmark.
5. Support both Tangi and TypeScript callers. An exported function, adapter or constructor can have consumers outside the local compilation unit. Never erase a public capability just because the current app does not call it.
6. Design for readers and agents together. A human tutorial should explain the problem and why the solution helps. Machine references should specify syntax, types, lowering, errors and limits. Give editors and agents the same source locations and reasons the compiler used.

## Declarations, data and construction (D01–D06, D11–D12)

Use compiler-controlled Rust-style `#[...]` attributes on declarations and fields from the outset. Support markers, positional arguments and `key: value` arguments. Each attribute defines its valid targets. Reject misspellings, conflicts, unsupported combinations and generated-name collisions at the source. Generate associated operations and existing trait implementations, not free-function aliases or runtime decorators.

```tangi
brand WorkspaceId = string

#[validate((n) => n > 0, message: "Expected a positive value")]
brand Positive = number

#[derive(Eq, Patch)]
struct Settings {
    workspaceId: WorkspaceId
    retries: Positive = Positive.literal(3)
    enabled: bool = true
}
```

- Construct `WorkspaceId(raw)` explicitly. Ordinary brands widen to their representation but a raw string or a different brand cannot stand in for `WorkspaceId`. Preserve nominal identity across imports, re-exports and packages without runtime wrappers.
- Replace the old `opaque` keyword with `#[opaque]` on brands, structs and enums. Migrate existing declarations. Construction and access to the representation stay in the defining module unless explicitly exposed. No generated public bypass.
- `#[validate]` checks a brand without changing the value. Accept named or inline Boolean predicates, `Result<(), E>` checks and async equivalents. Run repeated checks in declaration order, at most once per decode. Constructors fail fast. Use `message:` for Boolean failures. Put validated brands in fields instead of direct field validators. Keep transformations and third-party validators outside attributes.
- `Positive(input)` stays fallible even for a literal. `Positive.literal(3)` yields a checked `Positive` with no runtime check. The compiler must evaluate every check in a bounded deterministic subset matching JavaScript semantics. Allow known immutable constants, simple arithmetic, comparisons, Boolean logic, eligible named predicates and simple string operations. Reject invalid or unsupported cases. No execution of arbitrary code, hidden constructor bypass or general `comptime` facility.
- Keep `Settings { ... }` in Tangi. Export callable TypeScript constructors automatically for exported non-opaque structs. `Settings.Input` in both languages describes construction inputs; the initialized record has all its declared fields. No `Constructor` derive.
- Evaluate omitted defaults once per instance in declaration order. `self.field` may reference earlier fields only. Explicit `false`, zero and empty strings win. Use factories for async or fallible setup and methods for computed values. Prefer `Option.unwrapOr` or `unwrapOrElse`; infer `unwrapOrDefault` only for accessible, fully defaulted structs. No implicit primitive, enum or brand defaults.
- Use `...` for type composition and left-to-right value spreads. Migrate old `..` updates without changing evaluation order. Check required fields, duplicate explicit fields and overwritten initializers. Named construction such as `PublicUser { ...user }` actually removes undeclared fields at runtime, shallowly. Anonymous spreads retain JavaScript behavior. No builder derive or conditional record syntax.

## Equality, sorting, patches and inspection (D07–D10, D13–D14)

- `==` and `!=` lower to strict JavaScript equality and inequality. Objects compare by identity. No loose equality. Migrate existing structural comparisons, including in properties and runtime checks. `#[derive(Eq)]` or a custom `impl Eq` provides explicit structural comparison: `a.eq(b)`, `Point.eq(a, b)` and `a |> Point.eq(b)` share one implementation.
- Prefer non-mutating `Array.sortBy` and `Array.sortWith`, named selectors and composable `Compare.asc` / `Compare.desc`. Preserve ties. No `Ord` or `Hash` derive. Keep native maps and sets; composite keys are a separate question.
- `#[derive(Patch)]` explicitly opts into both `.diff(other)` and immutable `.patch(changes)` using the same `User.Patch`. No `Diff` derive or `Value` wrapper. Omitted values and `Unchanged` preserve the field; `Clear` applies only to clearable fields. Replacements preserve falsy values. Never reapply defaults.
- Declaration-level `#[patch(only: [...])]` and `skip` are mutually exclusive. Replace shallowly unless `nested` selects required records that also derive `Patch`. Compare callable fields by reference; never call or serialize them implicitly.
- `Patch` compares stored data structurally for known records, arrays, enums and brand representations, independently of custom `Eq`. Unsupported foreign references and callbacks use identity. Comparison does not change the replacement strategy or record mutation history.
- `Debug.inspect` reports source and a redacted view, evaluates once and returns the original input. Redact `#[sensitive]` fields and types in generated diagnostics and warn at known logging sinks. Sensitivity never changes equality, patches or serialization. Project public records explicitly.
- Validate derives and expose signatures during checking; generate bodies on demand. A derive adds only its own public capabilities. Accept compatible handwritten requirements, reject missing requirements and actual collisions without renaming. Preserve exported TypeScript operations, ordinary data objects and type-only nested names. Methods, pipes and associated calls share one implementation.

## Boundary formats belong to codecs (S01–S09)

A domain model can have several wire representations. Avoid codec attributes, hidden global policies and hard dependencies on a validation library.

```tangi
const UserApi = Codec.derive<User>({ createdAt: Date.iso })
const UserDb = UserApi.override({ createdAt: Date.epochMillis })
    .renameAll(Case.snake)
const UserJson = Json.text.to(UserApi)
const UserSchema = StandardSchema.derive(UserApi)
```

- Use `Codec.derive<T>()`, explicit field mappings or `Codec.make({ decode, encode })`. `.override` specializes immutably. A fresh derive does not inherit another codec's mappings. Expose `Decoded` and `Encoded` on the codec. Infer nested unambiguous representations; report the full path to ambiguous fields such as dates, maps and big integers.
- `.to(codec)`, `.to<T>()` and `.to({ decode, encode })` decode left to right and encode in reverse. Check both directions. Infer async and fallibility independently; do not wrap infallible encoding in `Result`. Async transformations are allowed, sequential by default. Prefer deterministic conversions over embedding I/O in codecs.
- Explicit field and nested mappings override `Codec.policy` mappings, which override recursive inference. `.rename()` wins over `.renameAll()`. Reject collisions. Do not rewrite explicitly supplied nested codecs. No global registration or schema composition DSL.
- Configure a statically known derived record before composing. Resolve mappings once; custom and composed codecs cannot be structurally edited. The three `.to` forms share composition semantics. Standard Schema reuses decoding; JSON Schema representability matters only on explicit export.
- For one custom transformation with both invalid input and operational failures, return `Result<T, CodecFailure<E>>` explicitly. Never infer categories from `Issue | E`. Preserve paths, prior issues and causes without nested failure wrappers.
- Ordinary missing or `undefined` fields use declared defaults first, then `None` for options, otherwise fail. Use `Option.fromNull` for nullable boundaries. Omit absent object fields. Preserve array positions and reject ambiguous null encodings. Never revalidate brands on encoding or patch application. `Codec.derive<User.Patch>()` preserves omission versus `Clear` versus replacement, rejects explicit `undefined` and never applies defaults.
- Native decoding fails fast unless `errors: All` or `errors: UpTo(n)` requests independent issues. `Issue` carries path segments, code and message without raw data by default. Keep `ValidationError` distinct from `CodecFailure<E>` with path, cause and prior issues. Stop dependent work on failure. Never relabel thrown exceptions, rejected promises or infrastructure failures as bad input.
- Consume Standard Schema v1 with `StandardSchema.decode(schema, input)`. Normalize uncertain async behavior to a promise. Export adapters explicitly with `StandardSchema.derive(codec)` or `.derive<T>()`; reuse the decoder, default to collecting all issues and preserve exported adapters for downstream consumers. Standard Schema does not describe the inverse.
- `StandardJsonSchema` is opt-in. Distinguish accepted input, domain output and canonical encoded output. Target Draft 2020-12 and Draft 07. Reject unfaithful representations by default. Explicit `mode: Structural` records omissions at the root in `x-tangi` with `exact: false`, paths and reasons. Never silently substitute another shape or leak implementation details. Use public `///` docs as descriptions. No OpenAPI generation.
- Preserve native `JSON.stringify`. Checked `Json.encode`, `Json.decode` and `Json.text.to(...)` report unsupported values instead of silently losing data. A recursive `JsonValue` alias is deferred.

## Configuration and application boundaries (E02–E07)

Use `Config.derive<T>()` to produce an environment codec, `.decode(source)` for tests and `Config.load<T>()` or `Config.load(codec)` for the host environment. The host loads `.env`. No implicit file reads, global singleton or second validation framework.

Flatten nested paths to screaming snake case with `_` by default. Allow `prefix:` and `separator:`, explicit `.rename()` and `.override()`; reject collisions. Convert strings before checking brands. Missing keys alone trigger defaults. Optional groups stay absent until any recognized key is present, even an empty value. Required groups always decode. Collect independent errors by default, reporting environment keys and domain paths without raw values.

Use explicit structural dependency records and factory closures. No `Context`, `Layer`, service registry or invisible arguments. Effect inspection is advisory only: trace observed dependencies in the CLI, hover and structured queries, and identify unknown foreign effects. Do not claim purity. Defer `uses` constraints until the language matures.

## Evaluation and resource ownership (E04, R01–R03)

- Outside pipes, `_` creates partial parameters left to right. Fixed arguments are evaluated once at creation. Inside a pipe, `_` refers to its input. Prefer clear named lambdas for nontrivial transformations and per-call evaluation. Keep existing dot shorthand without recommending or extending it. No automatic currying, numbered holes or arbitrary placeholder expressions. Preserve timing and receiver binding in editor rewrites.
- `lazy expr` and `lazy { ... }` are ordinary repeatable zero-argument closures. Invoking twice can charge a customer twice. Delay is not caching. `Memo.once` and zero-argument `#[memo]` share one value. Keyed `Memo.create` and `#[memo]` accept one argument and require explicit positive LRU capacity. Use JavaScript `Map` key semantics. No TTL or automatic disposal.
- Cache returned values including `Err` and `None`. Share pending promises but never retain throws or rejections. Eviction does not cancel work; stale settlements cannot modify a replacement. `Memo.singleflight` only shares overlapping work until settlement. Cancellation belongs to the underlying operation's owner.
- Keyed memoized functions support `.invalidate(key): bool`; keyed and once functions support `.clear(): ()`. Associated `Memo` and pipe calls share the implementation. Remove entries immediately without cancelling pending work or invalidating inner caches. Singleflight has no controls. Recursive calls and inlining preserve cache lookup and evaluation counts.
- Interleave `using`, `await using` and local `defer` in one reverse registration order per block, including loop iterations and early exits. Deferred expressions and blocks capture like ordinary closures. Explicitly await asynchronous cleanup with `defer cleanup().await`. Handle typed failures locally; no control flow escapes a deferred closure. Preserve native disposal exceptions and suppression.
- Use `Disposable.create` or `createAsync` for reusable adapters. Only `using` bindings unwrap Tangi wrappers, retaining them for disposal. Native resources bind as-is. `Disposable.stack()` and `asyncStack()` construct native stacks; `.use()` keeps its native return type. `transfer(value)` moves ownership into a wrapper and disposes the source stack without running its moved registrations.
- Use native promises and `AbortSignal`. No `with` extension, alternate scope wrapper, `Fiber`, `spawn`, concurrent block or `Schedule` abstraction.

## Error propagation (R06)

Use inferred or declared unions when callers can handle the original errors. For a stable domain boundary, mark a single-payload enum variant `#[from]` to authorize one direct conversion by `?`. Preserve the original value and prefer unchanged propagation over wrapping. Use `Result.mapErr` for additional context or a different variant. No implicit catch, conversion chains or new operator. See [agent policies](AGENT-POLICIES.md#propagation) for precedence, diagnostics and examples to migrate into release documentation.

### Error descriptions and JavaScript interop (R06c–R06f)

`#[derive(Error)]` keeps enum values as ordinary tagged data. Generate `.message()` on demand from each variant's `#[error(...)]` string or native template literal. Permit direct, safely formattable fields only, never `#[sensitive]` data or arbitrary computation. Explicit `code:` on every variant enables `.code()` and the exact `SurveyError.Code` union. Without codes, generate neither. Never derive public identifiers from variant names.

`.cause()` preserves the original typed payload as an option over the possible cause types. A variant has at most one cause, selected by `#[cause]` or implied by `#[from]`. Only `#[from]` authorizes propagation. Use `Error.toNative` explicitly at a JavaScript boundary; retain original native causes and their stacks. Do not allocate a stack for each domain failure, embed cause details in messages, expose raw errors over HTTP or infer serialization, status codes or validation policy.

### Validation classification (D05d, R06g–R06h)

For simple Boolean predicates, `#[validate(...)]` accepts optional `message:` and `code:`. For domain errors use `#[derive(Error, ValidationIssue)]` to opt an entire enum into issue conversion by codecs. `Error` alone is presentation; `ValidationIssue` is a separate capability. Direct brand construction still returns the original typed error. `Issue.from(error)` explicitly converts a particular failure without globally classifying its type.

Classify each independent check at its call site. A single brand check mixing input and execution failures requires explicit separation before decoding, even when its variants have different tags. Only input failures participate in collection. Execution failures stop decoding and retain their cause, path and prior issues. Keep throws and rejections distinct. See [validator classification](AGENT-POLICIES.md#validator-classification).

Direct construction and decoding share one ordered list of checks. Treat Boolean checks as `Result<(), Issue>` semantically, without requiring an intermediate allocation. Constructors fail fast and infer the union of individual error types; any async check makes construction async. Decoders honor the issue budget without repeating checks. Use shared bounded constant evaluation for `.literal()`. Keep transient facts like availability in ordinary business operations. Struct constructors assemble typed values and apply defaults; `User.Input` is not a wire format.

## Shared concurrency and lazy streams (R04–R05)

`Pool.create(limit: 10, maxPending: 100)` shares capacity. Use `run` for one deferred operation or `tryRun` for immediate typed admission (`Full`, `Closed`, `Aborted`). Execution happens on the admitted promise. Process sequences with `Stream` and `pool:`. Refusal rejects on consumption; there is no synchronous typed batch admission. Keep existing `Promise.mapConcurrent` for one-off batches.

- Waiting capacity defaults to unbounded; zero requires immediate start. Bound submissions, not bytes. No silent loss or hidden waiting promises. Schedule batches incrementally and fairly. Expose active, pending and limit counts. Cancellation removes queued work; active slots remain occupied until settlement. `close` drains accepted work, `abort` signals it, and `await using` closes gracefully.
- `Stream<T>` and `AsyncStream<T>` use native iterables and async iterables. One `Stream` namespace, method and pipe syntax, no wrapper class. Arrays enter directly; `Stream.from` is optional. Preserve source replayability without implicit caching. `Stream.defer(lazy ...)` creates a source for each consumption.
- Work begins on consumption. Async callbacks promote the pipeline to async, sequentially by default. Concurrent transformations and effect terminals accept `concurrency:` and/or `pool:`. Apply both limits independently. Workers may take a native `AbortSignal` second. Only transformations choose emission order (input by default or `order: Completion`); this never orders effects.
- Share admission machinery across concurrent operations and use one bounded window per concurrent stage. Sequential pipelines need no scheduler. Do not fuse stages if it changes demand, limits, failure selection, cancellation or observable effects.
- Bound each stage's outstanding work, including completed but unconsumed results. `Stream.buffer(n)` adds explicit read-ahead. Admit a shared stream as one incremental producer, never occupying idle worker slots. Stop pulling on early termination, propagate native cancellation, observe pending work and close upstream iterators, awaiting async cleanup.
- `Stream<Result<T, E>>` and its async counterpart preserve per-item outcomes. `?` exits its own callback, never a distant consumer. Rejection and cancellation are separate from typed failure. `collect` retains all outcomes. `tryCollect` stops on the first emitted failure. `collectResults` accumulates errors in emission order, optionally stopping at `UpTo(n)`. `partitionResults` keeps both successes and errors. None of these rolls back completed writes.

Use callback-local `?` for business logic. For distinct pipeline stages, `Stream.mapOk` transforms a success and `Stream.andThen` chains a fallible callback with a compatible error type. Both pass earlier failures through untouched. `Stream.skipErrors(handler)` requires handling each failure before dropping it. Prefer `Result.mapErr` and `Result.inspectErr` in callbacks over another family of methods. No implicit lifting through nested containers or automatic `Result` flattening.

## Compilation and distribution (D01, E01)

Erase abstractions where safe, specialize known structures, and share small ordinary implementations only where runtime state is necessary. A compiler hint `#[inline]` is not a guarantee. Do not infer that eager array fusion is legal from the laziness of streams. Preserve public declarations, source maps, effects, argument evaluation, error paths and disposal.

- `stdlib: "auto"` selects virtual modules for supported source bundlers, a declared local workspace package for configured independent consumers, or self-contained embedded helpers. Explicit `embedded` and `external` override selection. Never depend on incidental package installation state.
- No separate public npm runtime. `tangi add std --workspace` sets up a private local package with committed manifest and ignored generated output. `tangi std sync` materializes helpers; `--check` verifies freshness. Doctor diagnoses missing or incompatible helpers and suggests sharing duplicated implementations. No implicit installs, lifecycle scripts or manifest edits during builds.
- One canonical implementation ships with the compiler. Use Rust for lowering, TypeScript for low-level primitives and Tangi where practical without bootstrap cycles. Share implementation code, not mutable instances.

## Correctness, tooling and documentation (V00, Q04–Q05)

Suspend formal verification until semantics mature. Disable `requires`, `ensures`, `invariant`, `implies`, `tangi prove`, `tangi verify` and solver workflows, without a hidden flag. Existing clauses can run production guards: diagnose and migrate them to explicit checks, never silently erase them. Retain ordinary runtime checks, `assert`, `property`, seeded `tangi test`, shrinking, replay and finite `Model.explore` / `Model.replay`. Do not describe tests as proofs.

Generate ordinary property inputs and construct real brands through checked constructors or public factories. Shrink and replay the raw inputs. Unexpected rejection fails the test. Exercise emitted code with property and fuzz tests across defaults, codecs, nested patches and diffs, including omissions, nulls, falsy values, round trips and evaluation counts.

Support `tangi expand` and `tangi build --explain-optimizations` with structured optimization reporting, stable reasons and source locations. Explain applied and skipped optimizations without claiming measured speedups. Make generated capabilities discoverable via completion, hover and navigation to their origin. Preserve `///` Markdown for editors, agents and TypeScript declarations.

Use a typed optimization stage after normalization, outside routine editor queries. Optimize conservatively by default. `--no-optimize` retains required lowering. Prefer direct code for simple operations, specialized code for known data and shared implementations for substantial reusable work. Deduplicate embedded helpers per build output without dropping unchanged dependents. Preserve standalone packaging and the existing virtual and external modes.

Lower compatible lazy streams to loops. Fuse eager arrays only when observably equivalent. Preserve evaluation count, order, exceptions, identity, demand and cleanup. Eliminate nonescaping generated wrappers when safe. Empty and effectively unchanged patches preserve identity in both modes. Copy only changed branches and honor explicit new references without repeating structural comparison. Compare emitted behavior against independent expectations and measure representative builds before claiming a speedup.

## Fallible collections and simplicity (R07)

Use the initial value first in Tangi reductions, including `Array.reduce`. Migrate old calls; do not infer argument order. Use `Stream.tryForEach`, `Stream.tryReduce` and `Stream.tryFind` for explicitly fallible work on iterables, including arrays. Do not duplicate these under `Array`. Sequential reducers depend on the previous accumulator. Concurrent side effects use the existing stream scheduler and stop on the first observed typed failure. Discarding a `Result` accidentally is a compiler error.

For each new interaction, first try an existing rule, an ordinary function or a loop. Keep the requested behavior, but avoid separate APIs for every combination of container, failure, concurrency and ordering. If a convenience operation needs its own exceptions to existing rules, compare it with the explicit code it replaces before accepting it.

Use `Stream.reduceBy(key:, initial:, reducer:)` for one accumulator per key and `Stream.countBy(key)` for frequencies. Both return a `Map` in first-seen key order. The initializer is always a factory (`lazy` or a closure), run once per key, never a shared default object. Reduce every item including the first; empty input produces an empty map. Keep `Array.groupBy` for callers that need the original groups.

## Implementation freeze

Implement the accepted contracts in release order. Preserve existing named argument semantics and add explicit `#[must_use]` without weakening discarded-result checks. Extend the existing CLI and editor data contracts (A01–A12); no separate agent engine. Keep Wavelength integration mandatory. Measure invalidation and editor latency before replacing cache infrastructure. Deferred features do not block 0.50.0.
