---
title: Error Handling
---

Tangi replaces exceptions with `Result<T, E>` and replaces null checks with `Option<T>`. Every error path is visible in the type system.

## Result

```tangi
fn divide(a: number, b: number): Result<number, string> {
  match b {
    0 -> Err("division by zero"),
    _ -> Ok(a / b),
  }
}
```

You **must** handle the result:

```tangi
match divide(10, 3) {
  Ok(value) -> Console.log(value),
  Err(msg) -> Console.error(msg),
}
```

Ignoring a `Result` is a compile error:

```tangi
// Error: Result must be handled
divide(10, 3)
```

### TypeScript result-shaped records

An imported union is recognized as `Result<T, E>` only when its success arm
has required `ok: true` and `value: T` fields, and its failure arm has required
`ok: false` and `error: E` fields. Arm order does not matter.
Reversed tags, broad booleans, string tags, optional tags, and optional payloads
are not Results: matching them as `Ok`/`Err` would read the wrong or missing
payload. Normalize such APIs in a TypeScript adapter before using Result
matching or `?` in Tangi.

## The `?` Operator

Propagate errors early instead of nesting matches:

```tangi
fn processOrder(id: string): Result<Receipt, Error> {
  const order = fetchOrder(id)?       // returns Err early if it fails
  const payment = chargeCard(order)?  // same here
  Ok(Receipt(order, payment))
}
```

The `?` operator:
- On `Ok(value)`: unwraps to `value`
- On `Err(e)`: returns `Err(e)` from the enclosing function

Using `?` outside a function that returns `Result` is a compile error.

## The `collect` Block

Normally, `?` short-circuits on the first error. But sometimes you want **all** errors at once -- form validation, batch processing, config parsing. The `collect` block changes `?` from short-circuiting to accumulating:

```tangi
fn validateForm(input: FormInput): Result<ValidForm, Array<ValidationError>> {
    collect {
        const name = input.name |> validateName?
        const email = input.email |> validateEmail?
        const age = input.age |> validateAge?

        ValidForm(name, email, age)
    }
}
```

If the user submits `name: ""`, `email: "bad"`, `age: -1`, all three validators run and the caller gets `Err([NameEmpty, InvalidEmail, AgeTooLow])` -- not just the first failure.

### How it works

Inside `collect {}`:
- Each `?` that hits `Err` **records** the error and continues (instead of returning early)
- Use `?` on a `Result`. For an `Option`, first choose the error to report for `None`.
- A failed assignment leaves the previous value unchanged. Keep checks independent: a failed binding has no usable value.
- If any failed, the block returns `Err(Array<E>)` with all collected errors
- If all succeeded, returns `Ok(last_expression)`

The return type is always `Result<T, Array<E>>`. Every check must use the same error type `E`. Use `Result.mapErr` to convert different errors to a shared type before applying `?`. An independent final check such as `validateAge(input.age)?` still runs after an earlier failure. In an async function, you can match the result of a block containing `Promise.await` directly.

### `collect` vs regular `?`

| | Regular `?` | `collect` |
|---|---|---|
| On first error | Returns immediately | Records error, continues |
| Return type | `Result<T, E>` | `Result<T, Array<E>>` |
| Best for | Sequential operations where later steps depend on earlier ones | Independent validations where you want all errors |

Use regular `?` when operations are dependent (step 2 needs step 1's result). Use `collect` when validations are independent and the user benefits from seeing everything wrong at once.

### Real-world example: API config

```tangi
struct ApiConfig {
    baseUrl: string,
    apiKey: string,
    timeout: number,
}

fn loadConfig(env: Env): Result<ApiConfig, Array<ConfigError>> {
    collect {
        const baseUrl = env |> requireEnv("API_BASE_URL")?
        const apiKey = env |> requireEnv("API_KEY")?
        const timeout = env |> requireEnv("TIMEOUT")? |> Number.parse?

        ApiConfig { baseUrl, apiKey, timeout }
    }
}
// Err([Missing("API_KEY"), ParseError("TIMEOUT: not a number")])
```

### Fallible arrays

For a variable number of independent checks, use ordinary collection functions:

```tangi
// Require every item to parse, accumulating every error.
const checked = inputs |> Array.map((s) => Number.parse(s) |> Result.mapErr((_error) => s)) |> Result.collect
// Result<Array<number>, Array<string>>; empty input is Ok([]).

// Keep useful successes alongside errors instead of failing the whole batch.
const (numbers, errors) = inputs |> Array.partitionMap((s) => Number.parse(s) |> Result.mapErr((_error) => s))
// (Array<number>, Array<string>); empty input is ([], []).
```

`partitionMap` calls the mapper exactly once for each item, left to right.
Both helpers preserve ordering and payloads, including `0`, `false`, and `""`.
Neither stops at an error or catches callback exceptions. Choose `Array.mapResult`
to stop invoking a mapper at the first Err, or `Result.all` to return only the
first error from an already evaluated array. No new syntax is needed.

## Mapping Error Types

When composing functions with different error types, use `Result.mapErr` to convert errors into a domain type. Variant constructors can be passed directly as functions:

```tangi
enum AppError { Validation { errors: Array<string> }, Api { message: string }, }

fn saveTodo(text: string, id: string): Result<Todo, AppError> {
    const todoItem = validateTodo(text, id) |> Result.mapErr(Validation)?
    const saved = apiSave(todoItem) |> Result.mapErr(Api)?
    Ok(saved)
}
```

`Validation` here is used as a function — equivalent to `(e) => Validation(errors: e)`. This works for any non-unit variant.

## Option

`None` compiles to `undefined`; only undefined means absence. Write `T | null`
for nullable data. `Some(null)` is present in `Option<T | null>`.

`Some(x)` and `Value(x)` compile to `x`. Their payload must be distinguishable from
absence. For example, `Some(None)`, `Some(())` and `Value(Clear)` are errors, even
without annotations. Wrap the payload in a record or use a tagged union to
preserve those states. For partial updates, use `Mutation<User>`: omit a key to
preserve it, supply None to clear an Option field, or assign a value directly.

```tangi
fn findUser(id: string): Option<User> {
  match users |> find(.id == id) {
    Some(user) -> Some(user),
    None -> None,
  }
}
```

Handle with match:

```tangi
match findUser("123") {
  Some(user) -> greet(user.name),
  None -> greet("stranger"),
}
```

## npm Interop

When importing from npm packages, Tangi preserves null and converts undefined to Option:

```tangi
import { getElementById } from "some-dom-lib"
// .d.ts says: getElementById(id: string): Element | null
// Tangi sees: getElementById(id: string) -> Element | null
```

The boundary wrapping also converts:
- `T | undefined` to `Option<T>`
- `T | null | undefined` to `Option<T | null>`
- `any` to `unknown`

## Explicit exception boundaries

All calls use native JavaScript behavior, including npm and relative TypeScript
imports. A sync throw escapes; a rejected promise stays rejected. There are no
trusted imports and no implicit Result wrappers. Argument checking still uses
installed TypeScript declarations. `?` propagates an existing Option or Result;
it does not catch exceptions or await promises.

Use a thunk to choose exactly what gets caught:

```tangi
import { parseYaml } from "yaml-lib"

fn decode(text: string) {
  Result.try(() => parseYaml(text), mapErr: Error.fromUnknown)
}
```

Without `mapErr`, `Result.try(() => operation())` returns `Result<T, unknown>`.
With `mapErr: Error.fromUnknown`, it returns `Result<T, Error>`. Only code executed
inside the thunk is caught, including argument expressions placed there. A throw
in the error mapper itself is not a successful recovery.

For a promise-returning thunk, the result is `Promise<Result<T, E>>`; invocation
throws and promise rejections become Err. Await before propagating:

```tangi
import { readFile } from "node:fs/promises"

export async fn loadText(path: string): Result<string, Error> {
  const text = Result.try(() => readFile(path, "utf8"), mapErr: Error.fromUnknown).await?
  Ok(text)
}
```

Do not start the operation before entering the thunk. `Result.try(() => pending)`
cannot catch a throw that already happened while creating `pending`.

Native `throw`, `try`/`catch`/`finally` are also available. A catch value is
`unknown`; normalize it before reading Error properties. A throw has type `never`.
`finally` runs for normal completion and abrupt exits; its value is not the
value of the try expression.

```tangi
fn fail(message: string): never { throw Error(message) }

fn message(): string {
  try { fail("missing") } catch (cause) { Error.fromUnknown(cause).message }
}
```

`Option.orThrow(option, () => Error("missing"))` calls its factory only for None.
`Result.orThrow(result)` throws the original Err value;
`Result.orThrow(result, (cause) => Error.fromUnknown(cause))` maps only Err.
`Some(null)` is present and must not invoke an Option fallback. Normalization
with `Error.fromUnknown` preserves an existing Error's identity; thrown values
need not already be Errors.

## `todo` and `unreachable`

Tangi provides two built-in expressions for common development patterns:

### `todo` - Not Yet Implemented

Use `todo` as a placeholder in unfinished code. It type-checks as `never`, so it satisfies any return type. The compiler emits a warning to remind you to replace it.

```tangi
fn processPayment(order: Order): Result<Receipt, Error> {
  todo  // warning: placeholder that will panic at runtime
}
```

At runtime, `todo` throws `Error("not implemented")`.

### `unreachable` - Should Never Happen

Use `unreachable` to assert that a code path should never execute. Like `todo`, it has type `never`, but unlike `todo`, it does not emit a warning.

```tangi
fn direction(key: string): string {
  match key {
    "w" -> "up",
    "s" -> "down",
    "a" -> "left",
    "d" -> "right",
    _ -> unreachable,
  }
}
```

At runtime, `unreachable` throws `Error("unreachable")`.

### When to Use Which

- **`todo`** = "I haven't written this yet" (development aid)
- **`unreachable`** = "This should never happen" (safety assertion)

For runtime type validation with `parse<T>`, see [Type-Driven Features](/docs/guide/type-driven-features/).

## Comparison with TypeScript

| TypeScript | Tangi |
|---|---|
| `T \| null` | `T \| null` (use `Option.fromNullable` to collapse null deliberately) |
| `try/catch` | `Result<T, E>` |
| `?.` optional chain | `match` on `Option` |
| `!` non-null assertion | Not available (handle the case) |
| `throw new Error()` | `throw Error(...)`, or use `Result.try` at a chosen boundary |
