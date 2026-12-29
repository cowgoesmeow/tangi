---
title: Result
sidebar:
  order: 3
---

Functions for working with `Result<T, E>` (`Ok(v)` / `Err(e)`) values.

## Functions

| Function | Signature | Description |
|----------|-----------|-------------|
| `Result.map` | `(Result<T, E>, (T) -> U) -> Result<U, E>` | Transform the Ok value |
| `Result.mapErr` | `(Result<T, E>, (E) -> F) -> Result<T, F>` | Transform the Err value |
| `Result.withError` | `(Result<T, E>, F) -> Result<T, F>` | Replace the error with an eagerly evaluated value; use `mapErr` for lazy conversion |
| `Result.flatMap` | `(Result<T, E>, (T) -> Result<U, E>) -> Result<U, E>` | Chain result-returning operations |
| `Result.unwrapOr` | `(Result<T, E>, T) -> T` | Extract Ok value or use default |
| `Result.unwrapOrElse` | `(Result<T, E>, (E) -> T) -> T` | Extract Ok or lazily compute a default from the error |
| `Result.isOk` | `(Result<T, E>) -> boolean` | Check if result is Ok |
| `Result.isErr` | `(Result<T, E>) -> boolean` | Check if result is Err |
| `Result.toOption` | `(Result<T, E>) -> Option<T>` | Convert to Option (drops error) |
| `Result.filter` | `(Result<T, E>, (T) -> boolean, E) -> Result<T, E>` | Keep Ok if predicate passes, else Err |
| `Result.or` | `(Result<T, E>, Result<T, E>) -> Result<T, E>` | Return first Ok, else second |
| `Result.orElse` | `(Result<T, E>, (E) -> Result<T, F>) -> Result<T, F>` | Lazy fallback chain |
| `Result.values` | `(Array<Result<T, E>>) -> Array<T>` | Extract all Ok values, discard Errs |
| `Result.partition` | `(Array<Result<T, E>>) -> (Array<T>, Array<E>)` | Split into Ok and Err arrays |
| `Result.mapOr` | `(Result<T, E>, U, (T) -> U) -> U` | Map + default in one step |
| `Result.flatten` | `(Result<Result<T, E>, E>) -> Result<T, E>` | Unwrap nested Results |
| `Result.zip` | `(Result<T, E>, Result<U, E>) -> Result<(T, U), E>` | Combine two Results into a tuple |
| `Result.inspect` | `(Result<T, E>, (T) -> ()) -> Result<T, E>` | Side-effect on Ok value |
| `Result.inspectErr` | `(Result<T, E>, (E) -> ()) -> Result<T, E>` | Side-effect on Err value |
| `Result.all` | `(Array<Result<T, E>>) -> Result<Array<T>, E>` | Collect all Ok values, fail on first Err |
| `Result.collect` | `(Array<Result<T, E>>) -> Result<Array<T>, Array<E>>` | All Ok values, or every error in input order |
| `Result.any` | `(Array<Result<T, E>>) -> Result<T, Array<E>>` | First Ok, or all Errs |
| `Result.guard` | `(Result<T, E>, (E) -> U, (T) -> U) -> U` | Bail with onErr on Err, continue with Ok value (for `use`) |

Collection operations skip absent indices in sparse JavaScript arrays and visit inherited numeric indices, in ascending order within the initial array length. Outputs are dense. `all` stops at the first Err; `any` stops at the first Ok. `values`, `partition` and `collect` visit every present index. Holes after an early result are not visited; a present undefined entry is not a Result and remains an invalid foreign input.

## Examples

```tangi
// Transform success value
const doubled = fetchCount()
  |> Result.map((n) => n * 2)

// Handle errors
const result = fetchUser(id)
  |> Result.mapErr((e) => AppError(e))

// Chain operations
const profile = fetchUser(id)
  |> Result.flatMap((u) => fetchProfile(u.profileId))

// Extract with fallback
const count = fetchCount()
  |> Result.unwrapOr(0)

// Lazy fallback chain
const data = fetchFromPrimary(id)
  |> Result.orElse((e) => fetchFromBackup(id))

// Filter — keep Ok only if predicate passes
const validAge = parseAge(input)
  |> Result.filter((n) => n >= 18, "must be 18+")

// Zip — combine two Results
const pair = Result.zip(fetchUser(id), fetchProfile(id))
// Ok(("Alice", Profile(...))) or first Err

// Collect all Results
const users = [fetchUser(1), fetchUser(2), fetchUser(3)]
  |> Result.all   // Ok([...]) or first Err

// Debug with inspect
const result = fetchUser(id)
  |> Result.inspect((u) => Console.log("got user", u))
  |> Result.mapErr((e) => AppError(e))
```

## Accumulate collection errors

Use `inputs |> Array.map(validate) |> Result.collect` for independent checks.
Unlike `Result.all`, `collect` visits every Result and returns all errors in
input order. When there are no errors it returns all success values in order;
`Result.collect` skips holes in sparse JavaScript arrays. `Result.collect([])` is `Ok([])`. Values and errors, including `0`, `false`,
and `""`, are preserved without conversion. The input expression is evaluated once.

```tangi
const checked = ["0", "bad", "2"] |> Array.map((s) => Number.parse(s)) |> Result.collect
// Err containing every parse error, rather than only the first.
```

To keep successful values even when some checks fail, use
[`Array.partitionMap`](/docs/reference/stdlib/array/).
Both operations consume every item; neither catches exceptions.

## Guard Pattern

`Result.guard` combines with [`use`](/docs/guide/use/) for early returns on errors:

```tangi
use data <- Result.guard(fetchResult, (e) => <ErrorPage error={e} />)
<Dashboard data={data} />
```

See the [Callback Flattening & Guards](/docs/guide/use/) guide for the full pattern.

## Audit and compatibility decisions

All value operations remain data-first. The audit preserves `flatMap` (not `andThen`), `mapErr`, `mapOr(result, default, mapper)` and `filter(result, predicate, error)`. No argument reorders or synonym aliases are introduced.

`unwrapOr` takes an eagerly evaluated default. `unwrapOrElse` invokes its fallback only for Err, passing the error exactly once; an Ok value, including zero/false/empty string, is returned unchanged. `orElse` is still the lazy operation when the fallback returns another Result. `zip` reports the first Err in argument order; `all([])` is Ok([]), while `any([])` is Err([]).

```tangi
const count = fetchedCount |> Result.unwrapOrElse((error) => recoverCount(error))
```

## Adapt errors once, at the boundary

Use `mapErr` before `?` instead of repeating an `Ok`/`Err` match at
every call. A positional variant constructor is already an adapter:

```tangi
export enum SaveError { Invalid(string), Storage(Error), }

export fn saveName(input: Result<string, string>, store: (string) -> Result<number, Error>): Result<number, SaveError> {
  const name = input |> Result.mapErr(Invalid)?
  const id = store(name) |> Result.mapErr(Storage)?
  Ok(id)
}

export async fn saveNameAsync(input: Result<string, string>, store: (string) -> Promise<Result<number, Error>>): Result<number, SaveError> {
  const name = input |> Result.mapErr(Invalid)?
  const id = (store(name) |> await) |> Result.mapErr(Storage)?
  Ok(id)
}
```

Invalid input never invokes `store`. The async version awaits the Result
before transforming its error; it does not need an async `mapErr` API.
`Storage` keeps the original Error object, including its `cause`. Prefer
this to rebuilding an error from its message and losing identity or context.
`mapErr` calls its mapper once for Err and never for Ok.

For independent form checks, put `validator(value) |> Result.mapErr(Invalid)?`
bindings inside `collect`. Errors are reported in check order. Keep dependent
steps such as persistence outside that block, after validation succeeds.
`Result.all` consumes an already evaluated array: it cannot prevent earlier
array element expressions from running. Use ordinary `?` for sequential
short-circuiting.

### Foreign throws and rejections

Untrusted npm imports are the exception boundary: Tangi converts foreign
throws/rejections to Results. Apply `mapErr` to that Result, after `await` for
an asynchronous call. Relative TypeScript imports are trusted by default and
need an explicit adapter if they can throw. Mark an npm import `trusted` only
when intentionally opting out of this protection.

Result operations do not catch exceptions from arbitrary callbacks.
A throwing mapper or store callback still throws; a rejecting async callback
still rejects. Neither `mapErr`, `?`, nor `collect` silently converts those
exceptions to validation errors. If a foreign API needs custom normalization,
write one adapter at its boundary, then reuse the same domain constructor
in synchronous and asynchronous workflows.

The following is a **TypeScript-side adapter**, used by a TypeScript caller
passing callbacks into the generated Tangi functions above. It preserves Error
identity and retains non-Error rejection values as causes:

```typescript
type Result<T> = { ok: true; value: T } | { ok: false; error: Error };
const normalize = (cause: unknown): Error =>
  cause instanceof Error ? cause : new Error("foreign operation failed", { cause });

export function attempt<T>(operation: () => T): Result<T> {
  try { return { ok: true, value: operation() }; }
  catch (cause) { return { ok: false, error: normalize(cause) }; }
}

export async function attemptAsync<T>(operation: () => Promise<T>): Promise<Result<T>> {
  try { return { ok: true, value: await operation() }; }
  catch (cause) { return { ok: false, error: normalize(cause) }; }
}
```

The supported direction for this example is TypeScript → generated Tangi:

```typescript
import { saveName, saveNameAsync } from "./save-name";

const input = { ok: true as const, value: "Ada" };
const saved = saveName(input, name => attempt(() => database.insert(name)));
const savedAsync = await saveNameAsync(
  input,
  name => attemptAsync(() => database.insertAsync(name)),
);
```

Here `database` is the application's foreign client; `insert` returns a number
and `insertAsync` returns `Promise<number>`. Tangi receives already-normalized
Results through the typed callbacks, not imported TypeScript adapter signatures.
The strict-TypeScript/runtime regression exercises this callback direction.

Do **not** directly import these Error-returning adapters into Tangi as an
equivalent recipe. The native TypeScript interop projector cannot currently
materialize ES2022 `Error.cause?: unknown` in the complete imported Result and
reports E059. If Tangi must import a local adapter, expose a projectable domain
payload (for example a string error message) instead; that is a different,
lossy contract and does not preserve the original Error identity or cause.

Keep these adapters local to a boundary that actually needs them, rather than
wrapping every Result operation. `attempt` is synchronous: use `attemptAsync`
for promises so that rejections are caught too. Its `await` also catches a
synchronous throw while starting the operation. Error causes require an
ES2022-or-newer TypeScript library target.
