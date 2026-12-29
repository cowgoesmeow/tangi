---
title: Option
sidebar:
  order: 2
---

Functions for working with `Option<T>` (`Some(v)` / `None`) values.

Only undefined denotes `None`. `Some(null)` is present in `Option<T | null>`;
mapping it calls the callback with null. `false`, zero, NaN and empty text
are present too. Undefined-capable payloads such as `Some(None)` are rejected;
use a record or tagged union to preserve nested states. `Option.flatten` is not available because nested erased Options cannot represent all states; use `flatMap` to chain operations instead. `flatMap` callbacks return a single representable Option, not a nested Option.

## Functions

| Function | Signature | Description |
|----------|-----------|-------------|
| `Option.map` | `(Option<T>, (T) -> U) -> Option<U>` | Transform the inner value if present |
| `Option.flatMap` | `(Option<T>, (T) -> Option<U>) -> Option<U>` | Chain option-returning operations |
| `Option.unwrapOr` | `(Option<T>, T) -> T` | Extract value or use default |
| `Option.unwrapOrElse` | `(Option<T>, () -> T) -> T` | Extract value or lazily compute a default |
| `Option.isSome` | `(Option<T>) -> boolean` | Check if value is present |
| `Option.isNone` | `(Option<T>) -> boolean` | Check if value is absent |
| `Option.fromNullable` | `(T \| null) -> Option<T>` | Deliberately turn null into None |
| `Option.toNullable` | `(Option<T>) -> T \| null` | Turn None into null for a null-only destination |
| `Option.toResult` | `(Option<T>, E) -> Result<T, E>` | Convert to Result with error for None |
| `Option.toResultElse` | `(Option<T>, () -> E) -> Result<T, E>` | Return `Ok(value)` for a present value, including `0`, `false` or `""`. Call the error factory once only for `None`. |
| `Option.filter` | `(Option<T>, (T) -> boolean) -> Option<T>` | Keep Some if predicate passes, else None |
| `Option.or` | `(Option<T>, Option<T>) -> Option<T>` | Return first Some, else second |
| `Option.orElse` | `(Option<T>, () -> Option<T>) -> Option<T>` | Lazy fallback chain |
| `Option.values` | `(Array<Option<T>>) -> Array<T>` | Extract all Some values, discard None |
| `Option.mapOr` | `(Option<T>, U, (T) -> U) -> U` | Map + default in one step |
| `Option.zip` | `(Option<T>, Option<U>) -> Option<(T, U)>` | Combine two Options into a tuple |
| `Option.inspect` | `(Option<T>, (T) -> ()) -> Option<T>` | Side-effect without changing the value |
| `Option.toErr` | `(Option<E>) -> Result<(), E>` | Convert to Err if present (for `{ data, error }` patterns) |
| `Option.all` | `(Array<Option<T>>) -> Option<Array<T>>` | Collect all Some values, None if any missing |
| `Option.any` | `(Array<Option<T>>) -> Option<T>` | Return first Some, or None |
| `Option.guard` | `(Option<T>, U, (T) -> U) -> U` | Bail with fallback on None, continue with unwrapped value (for `use`) |

At a JavaScript boundary, lookup cannot distinguish a missing key from a stored undefined value. Use `Map.has` or `Record.has` for membership, independently of lookup returning None. Containers may store Option payloads, but `Map.get` and `Record.get` cannot return an erased `Option<Option<T>>`; wrap the stored payload in a record when lookup must preserve both states. A stored null remains present when permitted by the payload type.

## Examples

```tangi
// Transform without unwrapping
const upper = user.nickname
  |> Option.map((n) => String.toUpperCase(n))
// Some("RYAN") or None

// Chain lookups
const avatar = user.nickname
  |> Option.flatMap((n) => findAvatar(n))

// Extract with fallback
const display = user.nickname
  |> Option.unwrapOr(user.name)

// Lazy fallback chain
const config = localConfig
  |> Option.orElse(() => envConfig)
  |> Option.orElse(() => defaultConfig)

// Convert to Result for error handling
const name = user.nickname
  |> Option.toResult("User has no nickname")

// Filter — keep Some only if predicate passes
const longName = user.nickname
  |> Option.filter((n) => String.length(n) > 3)

// Zip — combine two Options
const pair = Option.zip(firstName, lastName)
// Some(("Alice", "Smith")) or None

// Nullable SDK results need an explicit policy before using Option helpers
const { data, error } = supabase.rpc("get_entries", { query }) |> Promise.await
error |> Option.fromNullable |> Option.toErr?
const rows = data |> Option.fromNullable |> Option.unwrapOr([])

// Collect all Options
const allNames = [Some("Alice"), Some("Bob"), None]
  |> Option.all   // None (one is missing)

// Optional JSX rendering — render if present, nothing if absent
<div>
  {user.nickname |> Option.map((nick) => <Badge>{nick}</Badge>)}
</div>
// None renders nothing (undefined is ignored by React)
```

## Guard Pattern

`Option.guard` combines with [`use`](/docs/guide/use/) for early returns when a value is missing:

```tangi
// Bail with fallback if None, continue with unwrapped value
use user <- Option.guard(maybeUser, <LoginPage />)
<ProfilePage user={user} />
```

See the [Callback Flattening & Guards](/docs/guide/use/) guide for the full pattern.

## Audit and compatibility decisions

All value operations remain data-first. The audit preserves `flatMap` (not `andThen`), `mapOr(option, default, mapper)` and `guard(option, fallback, continuation)`; no argument reorder or synonym aliases are introduced.

`unwrapOr` takes an eagerly evaluated default. `unwrapOrElse` calls its zero-argument fallback only for None, at most once. `orElse` remains the lazy operation when the fallback itself returns an Option. These operations test presence, not truthiness: Some(0), Some(false) and Some("") are present.

```tangi
const display = nickname |> Option.unwrapOrElse(() => computeDisplayName())
```

## Required input without eager error construction

Choose a domain error when absence becomes a failure:

```tangi
enum InputError { Missing(string), }

fn requireName(value: Option<string>): Result<string, InputError> {
  value |> Option.toResultElse(() => Missing("name"))
}
```

`toResultElse` avoids a manual Some/None match and constructs the error only
when missing. Use `toResult` when the error is already available. Only undefined
at a JavaScript boundary means absence; null is present when the payload permits
it, as are `""`, `0` and `false`. Presence is not validation: apply an explicit predicate or
validator if an empty name or a zero quantity is invalid.

After conversion, use ordinary `?` for dependent steps or `collect` for
independent required fields. Do not convert a Result to Option just to
transform its error: `Result.toOption` intentionally discards the error;
`Result.mapErr` preserves the failure information.
