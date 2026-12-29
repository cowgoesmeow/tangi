---
title: Absence and failure
---

Use `Option<T>` when a value may be absent. Use `Result<T, E>` when failure needs an explanation. Neither replaces input validation or automatically catches a JavaScript exception.

## Optional readings

`Some` carries a value; `None` represents absence.

```floe title="station.fl"
export fn station(name: Option<string>): string {
    match name {
        Some(value) -> value,
        None -> "offshore",
    }
}
```

```ts title="station.ts"
export function station(name: string | undefined): string {
  return name === undefined ? "offshore" : name;
}
```

Both return `"offshore"` for undefined and preserve `""`. Floe erases `Some` to its value and emits `None` as undefined: there is no option wrapper or runtime package. Null is a present singleton value, written `null` in expressions and `T | null` in nullable types. `Option<string | null>` distinguishes `Some(null)` from `None`. Use `Option.fromNullable` only when intentionally collapsing null to absence; use `Option.toNullable` to send absence as null.

## Lazy fallbacks

Use `unwrapOrElse` when computing a fallback takes work. The callback runs only for `None` or `Err`; `Result` also passes the error to it.

```floe title="fallbacks.fl"
export fn stationLabel(name: Option<string>): string {
    name |> Option.unwrapOrElse(() => "offshore")
}

export fn display(reading: Result<string, string>): string {
    reading |> Result.unwrapOrElse((reason) => `Unavailable: ${reason}`)
}
```

```ts title="fallbacks.ts"
export type Result<T, E> = { ok: true; value: T } | { ok: false; error: E };

export function stationLabel(name: string | undefined): string {
  const fallback = (): string => "offshore";
  return name === undefined ? fallback() : name;
}

export function display(reading: Result<string, string>): string {
  const fallback = (reason: string): string => `Unavailable: ${reason}`;
  return reading.ok ? reading.value : fallback(reading.error);
}
```

A successful `"4°C"` stays `"4°C"`; an error `"offline"` becomes `"Unavailable: offline"`. Floe names the recovery operation; TypeScript can implement the same laziness with a conditional. These constant fallbacks are cheap, but moving expensive work inside the callback preserves that behavior.

## Recover from an error

A result keeps the failure path in the return type rather than throwing it away or throwing an exception.

```floe title="average.fl"
fn average(total: number, count: number): Result<number, string> {
    match count {
        0 -> Err("no readings"),
        _ -> Ok(total / count),
    }
}

export fn status(count: number): string {
    match average(10, count) {
        Ok(value) -> if value > 0 { "warm" } else { "cold" },
        Err(reason) -> reason,
    }
}
```

```ts title="average.ts"
type Result<T, E> = { ok: true; value: T } | { ok: false; error: E };

function average(total: number, count: number): Result<number, string> {
  return count === 0 ? { ok: false, error: "no readings" } : { ok: true, value: total / count };
}

export function status(count: number): string {
  const result = average(10, count);
  return !result.ok ? result.error : result.value > 0 ? "warm" : "cold";
}
```

Both return `"no readings"` for `status(0)` and `"warm"` for `status(2)`. This example handles a zero count, not every invalid measurement. Floe provides `Ok`, `Err` and exhaustive matching; plain TypeScript needs a union definition but no third-party result library.

In a function returning a compatible `Result`, `?` unwraps success or returns the error early. See [npm calls](/projects/interop/#trust-at-the-boundary) for boundary handling. Apply these ideas in [checkout validation](/tutorials/checkout/) and the [readings report](/tutorials/readings/).

## Confirm an account without nesting matches

When a missing value should stop the workflow, convert it to a specific error at the lookup. Only a successful lookup reaches `save`.

```floe title="confirm.fl"
export async fn confirm(
    lookup: () -> Promise<Option<number>>,
    save: (number) -> Promise<Option<string>>,
): Result<string, string> {
    const id = lookup() |> Promise.await |> Option.toResult("missing account")?
    save(id) |> Promise.await |> Option.toResult("expired")
}
```

```ts title="confirm.ts"
type Result<T, E> = { ok: true; value: T } | { ok: false; error: E };
export async function confirm(
  lookup: () => Promise<number | undefined>,
  save: (id: number) => Promise<string | undefined>,
): Promise<Result<string, string>> {
  const id = await lookup();
  if (id === undefined) return { ok: false, error: "missing account" };
  const receipt = await save(id);
  return receipt === undefined ? { ok: false, error: "expired" } : { ok: true, value: receipt };
}
```

Both versions preserve ID `0` and a receipt of `""`. A rejected promise still rejects: `Option.toResult` handles absence, not exceptions. For a checkout with several independent missing fields, use `collect` instead.

## Chain sync and async transformations

Use the same mapper for both. The first promise moves the chain to `Promise<Result<…>>` or `Promise<Option<…>>`. A synchronous chain stays synchronous. Use `map` for a value and `flatMap` when the callback can return another failure.

```floe title="quote.fl"
export fn quote(order: Result<number, string>, lookup: (number) -> Promise<number>, discount: (number) -> number, save: (number) -> Promise<number>): Promise<Result<number, string>> {
    order.map(lookup).map(discount).map(save)
}
```

```ts title="quote.ts"
type Result<T, E> = { ok: true; value: T } | { ok: false; error: E };
export async function quote(
  order: Result<number, string>,
  lookup: (n: number) => Promise<number>,
  discount: (n: number) => number,
  save: (n: number) => Promise<number>,
): Promise<Result<number, string>> {
  if (!order.ok) return order;
  const price = await lookup(order.value);
  return { ok: true, value: await save(discount(price)) };
}
```

The equivalent pipe is `order |> Result.map(lookup) |> Result.map(discount) |> Result.map(save)`. Append `|> await?` inside an async function to propagate the first failure. Rejections still reject. To store a promise as data, construct `Ok(promise)` explicitly. Array mapping keeps its normal JavaScript behavior: an async callback returns an array of promises, without an implicit wait.

An arrow that uses `.await` or `|> await` is async, even without an explicit `async`. When an async function or lifted chain returns `Promise<Option<T>>`, `T` must not itself be a promise. JavaScript would wait for that promise because `Some(x)` is just `x` at runtime. If the promise really is data, use a record such as `{ pending: task }` to preserve it.

## Propagate a failure from a function

Use `findUser(id).await?` when a promise resolves to a Result or Option. The `.await` waits for the value; `?` returns its failure from the enclosing function. A bare `?` never waits. Use a separate function if you want to handle a failure locally.

A method named `await` is still called as `object.await()`. To read a record field named `await`, destructure it with an alias such as `{ await: value }`. Parameter defaults cannot await or propagate; do that in the function body.

```floe title="shipping.fl"
export fn shipping(input: Result<number, string>, lookup: (number) -> Promise<Option<number>>) {
    const id = input?
    const price = lookup(id).await
    const cents = price |> Option.toResult("missing price")?
    Ok(cents + 300)
}
```

```ts title="shipping.ts"
type Result<T, E> = { ok: true; value: T } | { ok: false; error: E };
export async function shipping(
  input: Result<number, string>,
  lookup: (id: number) => Promise<number | undefined>,
) {
  if (!input.ok) return input;
  const cents = await lookup(input.value);
  if (cents === undefined) return { ok: false, error: "missing price" } as const;
  return { ok: true, value: cents + 300 } as const;
}
```

An invalid input skips the lookup. A missing price becomes a domain error through `Option.toResult`; zero remains a valid price. Return `Ok` or `Some` explicitly. Without an annotation, Floe infers the union of the errors returned by `?` and the final expression. A rejected promise still rejects.

## Report independent failures together

Use `collect` when the caller can fix several inputs at once. Both checks below run even if the first fails. If both fail, the errors arrive in input order. For dependent steps, use ordinary `?` so the first failure stops the sequence.

```floe title="readings.fl"
export fn checkPair(first: Result<number, string>, second: Result<number, string>): Result<number, Array<string>> {
    collect {
        const start = first?
        const end = second?
        end - start
    }
}
```

```ts title="readings.ts"
export type Result<T, E> = { ok: true; value: T } | { ok: false; error: E };

export function checkPair(
  first: Result<number, string>,
  second: Result<number, string>,
): Result<number, string[]> {
  if (first.ok && second.ok) return { ok: true, value: second.value - first.value };
  const errors: string[] = [];
  if (!first.ok) errors.push(first.error);
  if (!second.ok) errors.push(second.error);
  return { ok: false, error: errors };
}
```

All checks must share an error type. Convert different errors with `Result.mapErr` before collecting. Inside an async function, a block containing `Promise.await` also produces a `Result` you can match directly.
