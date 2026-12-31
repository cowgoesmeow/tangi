# Tangi resolution policies for agents

Design reference, not the shipped language specification. Check the target compiler's [current reference](../docs/llms.txt) before generating code. In particular, `#[from]`, the new brand syntax, native codecs and streams below are planned. See [decisions](DESIGN-DECISIONS.md) for rationale and [proposals](PROPOSALS.md) for scope.

When each feature ships, test the positive and negative cases against the candidate compiler. Include the verified precedence, inferred types, failure behavior and repair examples in `docs/llms.txt` and the corresponding site reference in the same change. Never present an unimplemented rule as an available fix. Use the policy IDs below to connect examples, diagnostics and tests.

## Propagation

**PROP-1 · Select the boundary (R05h, R06).** `?` exits the nearest enclosing function or callback. `Ok` and `Some` yield their payload; `Err` and `None` take the corresponding early-return path. Bare `?` does not await. For promised results or options use `.await?` or `|> await?`. Neither operator catches exceptions or rejections. An interop wrapper may already have converted an exception to a `Result` before propagation. Convert absence explicitly with `Option.toResult(error)` when a `Result` is needed.

**PROP-2 · Select an error conversion (R06).** For `Result<T, E>` at `?`, with enclosing result error type `F`, apply the first matching rule:

1. `E` already matches `F`: propagate unchanged.
2. The destination union accepts `E`: propagate unchanged, even if a member could wrap it.
3. The destination error enum provides exactly one direct `#[from]` conversion for `E`: wrap the original payload once in that variant, only on failure.
4. Otherwise reject. Report source and target error types and any ambiguous candidates. Suggest `Result.mapErr` with an explicit constructor or callback. Never choose by declaration order.

Without a declared target, preserve existing inference of error unions. Do not search unrelated enums for conversions. A variant's shape alone never opts it in. Reject duplicate defaults for the same source and destination. Do not chain conversions, coerce ordinary arguments, or apply this policy implicitly to `Stream.andThen` callbacks. Show selected conversions in hover and `tangi expand`.

```tangi
enum ImportError {
    #[from]
    Storage(DatabaseError),
    WriteFailed(DatabaseError),
}

async fn update(id: UserId): Result<User, ImportError> {
    const user = findUser(id).await?
    const saved = saveUser(user)
        |> Result.mapErr(ImportError.WriteFailed)
        |> await?
    Ok(saved)
}
```

Assume both calls return `Promise<Result<User, DatabaseError>>`. Lookup failure becomes `Storage(original)`. Save failure becomes `WriteFailed(original)` and rule 1 prevents a second wrapper. A successful lookup and save return `Ok(saved)`. `#[derive(Error)]` is not required for propagation.

| Case | Expected action |
|---|---|
| `DatabaseError` into `DatabaseError` | Keep original payload. |
| `DatabaseError` into `DatabaseError \| ImportError` | Keep original payload, not `Storage`. |
| `DatabaseError` into `ImportError` above | Select `Storage`. |
| Both variants marked `#[from]` | Diagnose duplicate defaults; remove one or map explicitly. |
| Neither variant marked | Require explicit mapping. |
| Only `DatabaseError → StorageError → ImportError` exists | Reject implicit chaining. Map explicitly at a boundary. |
| `Option<User>` in a result-returning function | Use `Option.toResult(missingUser)?`; never invent an error. |
| `?` in a stream callback | Return from the callback. Consume its results explicitly at the terminal. |

## Error presentation

**ERROR-1 · Select the capability (R06c–R06f).** Use `#[from]` alone for propagation. Add `#[derive(Error)]` to an enum for message and cause access. Deriving it does not opt variants into conversion, classify errors as invalid input or turn data into JavaScript exceptions.

1. Provide each variant a literal message or native template in `#[error(...)]`. Interpolate direct, safely formattable fields only. For one positional payload use `${value}`. Prefer named fields for multiple values. Reject unknown or sensitive fields and expressions such as `${user.fetchName()}`. Do not include an underlying cause implicitly.
2. Either omit all codes or write explicit `code:` strings on every variant. Only the latter generates `.code()` and `EnumName.Code`. If a code is missing, complete the set or remove the codes; never invent a value from a variant name.
3. Use at most one cause per variant. `#[from]` already marks its payload; do not mark a second cause. For contextual variants use `#[cause]` on the underlying field and `Result.mapErr` to supply context. Preserve the original value. A variant without a cause returns `None`.
4. Call `Error.toNative(error)` only when an interop consumer needs a native `Error`. The new stack identifies the conversion point; an original native cause retains its stack. Map public messages, transport statuses and response fields explicitly. Never serialize the entire cause chain by default.

## Validator classification

**VALIDATE-1 · Interpret the validator outcome at a codec boundary (D05d, R06g–R06h).** Await async checks once. Preserve the original value on success. Direct brand construction keeps its declared typed failures; the following classification is for decoding, not a rewrite of the constructor signature.

| Outcome | Action |
|---|---|
| `true` or `Ok(())` | Continue to the next check. |
| `false` | Record an issue using the predicate's optional `message:` and `code:`. |
| `Err(Issue)` | Keep the issue and attach the enclosing path. |
| `Err(E)` with explicit `ValidationIssue` derive | Convert to an issue using the declared message and explicit code when present. Attach the enclosing path. |
| Other typed `Err(E)` | Stop with `CodecFailure<E>` retaining the cause, path and prior issues, even in `All` mode. |
| Throw or rejected promise | Propagate through the existing exception or rejection channel. |

Use `#[derive(Error, ValidationIssue)]` for an entire input-error enum. `Error` alone, a `code:` string or a variant name never authorizes automatic classification. Use `Issue.from(error)` for an explicit local conversion. Do not expose raw inputs or cause chains as issue text.

Classify each `#[validate]` check at its own call site, before combining constructor error types. Separate checks may produce `LengthError` and `CharacterError` with identical runtime tags; invoke each type's issue conversion directly. Never rerun checks to collect more errors. An async check makes the constructor async.

Do not derive automatic codec classification for one check returning `UsernameError | DatabaseError` across both categories, even with distinct tags. Split independent checks or move the availability lookup to an ordinary operation after decoding. Do not turn an outage into an issue to satisfy the checker. `All` and `UpTo(n)` collect only input failures. Standard Schema adapters report those issues and throw or reject execution failures.

## Fallible collection terminals

**COLLECT-1 · Choose by the desired outcome (R07).** Never discard a `Result` in a statement or a callback whose return value is ignored. This is a compiler error. Handle it, retain it or propagate at a compatible boundary. Do not replace a discarded result with a silent ignore or invent an acknowledgement syntax.

- Use `Stream.tryForEach` for fallible effects, including on arrays. Concurrent workers stop admission on the first observed `Err`, cancel cooperatively and await cleanup. Completed effects are not rolled back. Do not pass `order:` to effect terminals.
- Use `Stream.map` and `Stream.tryCollect` for the first failure in emission order, or ordinary `collect` to retain every outcome. Never switch between these just to silence a diagnostic.
- `Stream.tryFind` returns `Result<Option<T>, E>`: `Ok(None)` means no match, not failure. `Stream.tryReduce(initial, reducer)` returns the initial value on empty input inside `Ok`. Both run sequentially. Await async terminals before propagating.
- Write the initial argument first for Tangi `Array.reduce` and `Stream.reduce` too. Do not reorder native JavaScript `array.reduce(callback, initial)`.

**GROUP-1 · Select the output you need (R07g–R07h).** Use `Array.groupBy` for records of original rows, `Stream.countBy` for frequencies and `Stream.reduceBy` for a summary per key. The latter two produce maps using JavaScript `Map` key equality, not derived structural equality. Pass `initial: lazy Stats {}` or a factory, never an already constructed mutable accumulator. Run the initializer once per distinct key and include the first row in the reduction.

## Boundary codecs

**CODEC-1 · Representation (S07).** Explicit field mappings and explicitly supplied nested codecs win over exact policy mappings, then recursive structural inference. Diagnose unresolved or ambiguous fields by path. Respect nominal brands. `.override` inherits from its named base; a new derive does not. Explicit `.rename` beats naming conventions. Reject duplicate keys. Do not apply a parent policy inside an explicitly supplied nested codec.

Configure derived records before `.to`. Move `.rename`, `.renameAll` or `.override` onto the known record codec, never onto `Codec.make` or the composed value. For example, write `Json.text.to(Codec.derive<User>().renameAll(Case.snake))`. Policies supply static derivation defaults, not ambient settings.

**CODEC-3 · Mixed failures (S03d).** A custom callback returning both input and execution failures must explicitly return `Result<T, CodecFailure<E>>` or its async equivalent. Never classify `Issue | E` by shape. Propagate existing failure context without wrapping `CodecFailure` again. A single `ValidationIssue` type converts at the call site.

**CODEC-2 · Execution (D05, S02–S04).** Decode left to right, encode in reverse. Infer async behavior and fallibility independently in each direction. Validate shape before invoking typed transformations. Check a brand once per decoded value in declaration order. Do not repeat checks during encoding or patch application. Stop dependent work on failure. Native decoding fails fast unless `All` or `UpTo(n)` is requested; Standard Schema adapters default to `All`. Execution failures stop collection and retain causes. Rejections are not validation issues.

## Omission, defaults and updates

**DATA-1 · Choose the operation first (D03, D12, D14, S07, E07).**

| Operation | Missing | Present |
|---|---|---|
| Record construction or full decode | Apply declared defaults once in declaration order; otherwise follow required/optional rules. | Validate supplied values. Preserve `false`, `0` and `""`. Never repair malformed input with a default. |
| Patch | Preserve the old value; never run defaults. | Replace normally; `Unchanged` preserves and `Clear` removes only clearable values. |
| Environment group | Optional group absent only when no recognized key is present. Required groups always decode. | Any recognized key, including an empty one, activates group validation. Ignore unrelated keys. |

For ordinary missing or `undefined` fields use the declared default, else `None` for options, else diagnose the missing field. Validate `null` as a value; use `Option.fromNull` for nullable boundaries. In patches omission means unchanged, explicit `undefined` is invalid, and `null` means `Clear` only where allowed. Never apply defaults to patches. Reject ambiguous encodings. In named record spreads, apply left-to-right precedence and emit only destination fields; anonymous spreads keep JavaScript behavior.

## Evaluation and caching

**MEMO-1 · Choose when to evaluate (SR05).** Fixed partial arguments and receivers are evaluated once when the partial is created. Use a named lambda to evaluate them per call. `lazy expr` returns a repeatable zero-argument closure, not a cached value. Never implicitly invoke it to satisfy a non-callable parameter.

- Use `Memo.once` or zero-argument `#[memo]` for one shared result. For a single key use `Memo.create(fn, capacity: 128)` or `#[memo(capacity: 128)]`. Choose a positive LRU entry bound for the workload. Object keys compare by identity, not derived equality. Include all relevant tenant, authorization and version context in the cache's scope or key.
- Cache `Err`, `None`, `false`, zero and empty strings. Retry after a throw or rejection. Pending promises occupy entries; eviction neither cancels work nor guarantees deduplication. Never let a stale settlement alter a replacement.
- Use `Memo.singleflight` for concurrent requests that should share a promise but fetch again after settlement. It does not impose concurrency limits or manage cancellation for individual callers. Never give multiple `using` bindings ownership of one cached disposable.

**MEMO-2 · Invalidate only the owning cache (SR05e–f).** `load.invalidate(id)` and `Memo.invalidate(load, id)` return whether a keyed entry existed. `load.clear()` and `Memo.clear(load)` clear keyed or once caches and return unit. Both operations remove references immediately without cancelling pending work. Old callers retain their promises; stale settlements cannot touch replacements. Clearing an outer cache does not clear an inner `singleflight`, which has no invalidation methods. Do not promise a fresh read through a still-pending shared operation. Recursion must use the memoized entry even under inlining.

## Generated capabilities

**DERIVE-1 · Request only the public operations needed (SR06).** `Patch` does not expose `.eq()`; `ValidationIssue` needs error presentation supplied explicitly. Use ordinary member resolution, falling back to an unambiguous associated call when available. Resolve actual name conflicts at the declaration. Inspect generated signatures with `tangi expand`, not invented helper names.

**PATCH-1 · Compare stored data, then choose the replacement shape.** Ignore custom domain equality for change detection. Compare known records, ordered arrays, enums and brand representations structurally. Compare callbacks and unsupported foreign references by identity. A changed record is replaced whole unless selected for nested patching. Comparing the same mutated object to itself cannot recover an earlier snapshot.

**DISCLOSURE-1 · Project before publishing.** `#[sensitive]` protects supported diagnostic and inspection output, not the underlying value. `Debug.inspect` returns its original input. Never assume a patch, encoded payload, spread or arbitrary log statement excludes sensitive data. Use a named public projection and encode that type.

## Repair workflow (A01–A12)

**REPAIR-1 · Establish context.** Query the installed compiler's capabilities before suggesting syntax. Use offline explanations and inspection for applicable alternatives. Unknown effects do not imply purity. Keep semantic choices separate from safe, revision-checked corrections.

**REPAIR-2 · Preserve the failure.** Check, save the minimized input and original assertion, reproduce, inspect callers and identify affected tests. After editing, replay and run affected tests. Compare public changes against a trusted pre-edit API snapshot. Never regenerate expectations from the repaired output. Preview generated tests before writing.

**REPAIR-3 · Scope the claim.** Report unit tests, generated cases and reachable states separately. Name missing evidence. Passing examples do not establish exhaustive coverage. Treat inferred effect changes separately from proven incompatibilities.

## Optimization boundaries

**OPT-1 · Preserve semantics before optimizing (D01g, SR07).** Use `Stream` for intentional lazy interleaving. Never replace eager array stages with a stream solely to silence a skipped fusion report. Inspect `tangi build --explain-optimizations --json` for decisions, not timings. Compare with `--no-optimize` to isolate optional passes. Verify effects, errors, cleanup and identities, not just output contents.

**PATCH-2 · Preserve sharing in both modes.** Empty patches and unchanged replacements preserve the original reference. Nested changes copy only changed branches. An explicit new array replaces the old one even when `.diff()` would have omitted it as structurally equivalent.

## Resource cleanup

**CLEANUP-1 · Register at the point of acquisition (R01, SR04).** Use `using` or `await using` for disposable resources. Use `defer expr` or `defer { ... }` for local cleanup. On every block exit, including `?` and loop exits, run all reached registrations in reverse order across both forms. Evaluate deferred expressions at cleanup, not registration. Statements inside one closure still run in source order.

- Write `defer cleanup().await` for asynchronous cleanup. Handle `Result` inside the closure. Never propagate with `?` into the surrounding function, discard a result or leave a promise unawaited. Keep fallible success criteria such as committing a transaction in the main flow. Do not convert disposal exceptions into typed errors.
- Use `Disposable.create` or `createAsync` for a factory that returns ownership. Only `using` bindings unwrap these adapters. Native stack `.use()` returns the original wrapper; access its `.value` explicitly. Call `resources.transfer(value)` after successful initialization, not before. The returned wrapper now owns cleanup.

## Streams and concurrency

**STREAM-1 · Decide what to do with failures (R05).** `collect` preserves each `Result`; `tryCollect` stops on the first emitted failure; `collectResults` accumulates errors in emission order, optionally stopping at `UpTo(n)`; `partitionResults` keeps successes and failures. `mapOk` transforms successful values, `andThen` chains compatible fallible work and `skipErrors(handler)` explicitly handles and drops failures. Never silently flatten nested results.

**STREAM-3 · Shared admission (SR03).** Submit a deferred operation with `pool.run` or use `pool.tryRun` for immediate typed admission. Await the admitted promise separately. Use `Stream` with `pool:` for every batch; refusal rejects at consumption. Never wrap a pipeline in a task holding a slot in the same pool: at capacity this can deadlock. A stream worker's optional second argument is an `AbortSignal`, not an index.

**STREAM-2 · Scheduling (R04–R05).** Sequential unless `pool:` or `concurrency:` requests overlap. Both limits apply when combined. Order defaults to input order; `order: Completion` changes emission, not side-effect ordering. With input failures at indices 2 and 3, if 3 finishes first, ordered `tryCollect` reports 2 and completion-ordered `tryCollect` reports 3. Stop upstream and clean up on termination; do not promise rollback. A fulfilled `Err` is not a rejected promise. Pool admission failure is separate from task failure. Cancellation is cooperative; release active slots only on settlement.
