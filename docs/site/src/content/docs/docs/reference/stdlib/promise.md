---
title: Promise
sidebar:
  order: 14
---

Functions for working with `Promise<T>` values.

## Functions

| Function | Signature | Description |
|----------|-----------|-------------|
| `Promise.await` | `Promise<T> -> T` | Unwrap a Promise (compiles to `await`) |
| `Promise.all` | `Array<Promise<T>> -> Promise<Array<T>>` | Wait for all, fail on first rejection |
| `Promise.race` | `Array<Promise<T>> -> Promise<T>` | First to settle (resolve or reject) |
| `Promise.any` | `Array<Promise<T>> -> Promise<T>` | First to resolve, fail if all reject |
| `Promise.allSettled` | `Array<Promise<T>> -> Promise<Array<Result<T, Error>>>` | Wait for all, return Results |
| `Promise.resolve` | `T -> Promise<T>` | Wrap a value in a resolved Promise |
| `Promise.reject` | `E -> Promise<T>` | Create a rejected Promise |
| `Promise.delay` | `number -> Promise<()>` | Wait for milliseconds |

## `Promise.await`

`Promise.await` is a stdlib function with signature `Promise<T> -> T`. It compiles to JavaScript's `await` keyword. Using `Promise.await` anywhere in a function body causes the compiler to infer `async` on the emitted function -- no `async` keyword is needed in Tangi. `await` is also available as a bare shorthand in pipes: `expr |> await`.

```tangi
fn fetchUser(id: string): Promise<User> {
  const response = fetch(`/api/users/${id}`) |> await
  response.json() |> await
}
// Compiles to: async function fetchUser(id: string): Promise<User> { ... }
```

The return type must explicitly use `Promise<T>`, making async behavior visible to callers. The compiler enforces this -- using `await` in a function with a non-`Promise` return type is a compile error:

```tangi
// Error: function `bad` uses `await` but return type is `string`, not `Promise<string>`
fn bad(): string {
  getData() |> await
}

// OK
fn good(): Promise<string> {
  getData() |> await
}
```

This parallels how `?` requires the function to return `Result<T, E>`. Both operators change the function contract, and both require explicit return types.

For functions without a return type annotation, the compiler infers `Promise<T>` automatically:

```tangi
fn fetchName(id: string) {
  const user = fetchUser(id) |> await
  user.name
}
// Inferred return type: Promise<string>
```

## `async fn` sugar

`async fn f(): T { ... }` is sugar for `fn f(): Promise<T> { ... }` — write the inner type and the compiler wraps it automatically. This keeps signatures readable when the return type has several layers (`Result<Option<T>, Error>`, etc.):

```tangi
// Verbose — three nested generics
fn findByCode(code: string): Promise<Result<Option<Snippet>, Error>> {
  // ...
}

// Sugar — the `Promise<>` wrapper is implied by `async`
async fn findByCode(code: string): Result<Option<Snippet>, Error> {
  // ...
}
```

Behavior:

- The return type annotation is the **inner** type (what the body actually produces). Callers see `Promise<T>`.
- The function body returns `T` directly (no manual wrapping).
- Callers still use `|> await` to unwrap the `Promise<T>`.
- `async fn f(): Promise<T> { ... }` is an error — `async` already implies the wrapper.
- Plain `fn f(): Promise<T> { ... }` still works for cases where you want to be explicit, or for non-async functions that return promises (e.g. storing them in `Array<Promise<T>>`).

Both forms compile to the same `async function` in TypeScript.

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

## Examples

```tangi
// Wait for all fetches
const users = Promise.all([fetchUser(1), fetchUser(2), fetchUser(3)]) |> Promise.await

// Race — first response wins
const fastest = Promise.race([fetchFromCDN(url), fetchFromOrigin(url)]) |> Promise.await

// allSettled returns Array<Result<T, Error>> — natural fit for Tangi
const results = Promise.allSettled([fetchA(), fetchB(), fetchC()]) |> Promise.await
const successes = results |> Array.filter(Result.isOk)

// Delay
Promise.delay(1000) |> Promise.await  // wait 1 second
```

`Promise.allSettled` returns `Array<Result<T, Error>>` instead of JavaScript's `{status, value, reason}` shape, so you can use all Result helpers on the output.
