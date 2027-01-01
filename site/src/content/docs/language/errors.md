---
title: Absence and failure
---

Use `Option<T>` when a value may be absent. Use `Result<T, E>` when failure needs an explanation. Neither replaces input validation or automatically catches a JavaScript exception.

If you’re deciding between `?`, `map` and `flatMap`, [follow a ticket reservation](/language/chains/) from a local check to a remote booking. You can see exactly which requests run on each path.

## Optional readings

`Some` carries a value; `None` represents absence.

```tangi title="station.tg"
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

Both return `"offshore"` for undefined and preserve `""`. Tangi erases `Some` to its value and emits `None` as undefined: there is no option wrapper or runtime package. Null is a present singleton value, written `null` in expressions and `T | null` in nullable types. `Option<string | null>` distinguishes `Some(null)` from `None`. Use `Option.fromNullable` only when intentionally collapsing null to absence; use `Option.toNullable` to send absence as null.

A generic cache cannot use `Some(value)` to tell a stored JavaScript `undefined` from a cache miss. If the payload can itself be undefined, use a tagged variant such as `enum Entry<T> { Cached(T), Missing, }`. The tag survives even when the payload is absent.

## Change one setting without resetting the others

A form sends only the switches someone touched. An old account may have no recorded preference yet (`null`). If the form sends `false`, the user turned a switch off. If it sends nothing, keep the saved value, even when that value is `null`.

```tangi title="preferences.tg"
export fn updatedEmail(changes: Record<string, boolean>, saved: boolean | null): boolean | null {
    Record.get(changes, "email") |> Option.unwrapOr(saved)
}
```

```ts title="preferences.ts"
export function updatedEmail(
  changes: Record<string, boolean>,
  saved: boolean | null,
): boolean | null {
  return Object.hasOwn(changes, "email") ? changes.email! : saved;
}
```

Try `updatedEmail({ email: false }, true)`: the result is `false`. With `updatedEmail({}, null)` it’s `null`. A default of `false` would silently turn an unanswered question into a decision. A truthiness check would undo a deliberate opt-out.

Here the lookup can only contain a boolean. If the form can also **clear** a preference, use `Option<boolean | null>` instead: `Some(null)` clears it and `None` leaves it alone. A pattern such as `Some(enabled)` names the payload; a bare `enabled` as the entire arm would accept everything.

## Lazy fallbacks

Use `unwrapOrElse` when computing a fallback takes work. The callback runs only for `None` or `Err`; `Result` also passes the error to it.

```tangi title="fallbacks.tg"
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

A successful `"4°C"` stays `"4°C"`; an error `"offline"` becomes `"Unavailable: offline"`. Tangi names the recovery operation; TypeScript can implement the same laziness with a conditional. These constant fallbacks are cheap, but moving expensive work inside the callback preserves that behavior.

## Recover from an error

A result keeps the failure path in the return type rather than throwing it away or throwing an exception.

```tangi title="average.tg"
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

Both return `"no readings"` for `status(0)` and `"warm"` for `status(2)`. This example handles a zero count, not every invalid measurement. Tangi provides `Ok`, `Err` and exhaustive matching; plain TypeScript needs a union definition but no third-party result library.

In a function returning a compatible `Result`, `?` unwraps success or returns the error early. See [npm calls](/projects/interop/#capture-failure-at-the-boundary) for boundary handling. Apply these ideas in [checkout validation](/tutorials/checkout/) and the [readings report](/tutorials/readings/).

## Confirm an account without nesting matches

When a missing value should stop the workflow, convert it to a specific error at the lookup. Only a successful lookup reaches `save`.

```tangi title="confirm.tg"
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

```tangi title="quote.tg"
export fn quote(
    order: Result<number, string>,
    lookup: (number) -> Promise<number>,
    discount: (number) -> number,
    save: (number) -> Promise<number>,
): Promise<Result<number, string>> {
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

A failed order must never reach the payment service. Pass a counting callback to see which branch runs. Even the skipped branch returns a promise, so both calls have the same interface.

```ts title="main.ts"
import { quote } from "#tangi/quote";
let saves = 0;
const lookup = async (id: number) => id * 100;
const discount = (price: number) => price - 20;
const save = async (price: number) => {
  saves++;
  return price;
};
const paid = await quote({ ok: true, value: 3 }, lookup, discount, save);
const failed = await quote({ ok: false, error: "cancelled" }, lookup, discount, save);
console.log(paid.ok && paid.value, !failed.ok && failed.error, saves);
```

```text
280 cancelled 1
```

The equivalent pipe is `order |> Result.map(lookup) |> Result.map(discount) |> Result.map(save)`. Append `|> await?` inside an async function to propagate the first failure. Rejections still reject. To store a promise as data, construct `Ok(promise)` explicitly. Array mapping keeps its normal JavaScript behavior: an async callback returns an array of promises, without an implicit wait.

An arrow that uses `.await` or `|> await` is async, even without an explicit `async`. When an async function or lifted chain returns `Promise<Option<T>>`, `T` must not itself be a promise. JavaScript would wait for that promise because `Some(x)` is just `x` at runtime. If the promise really is data, use a record such as `{ pending: task }` to preserve it.

## Skip work when an ID is absent

An anonymous visitor has no account to load. Show a guest label instead of making a request. The first map does I/O, the second is a pure calculation. Neither runs for an absent ID.

```tangi title="credit.tg"
export fn credit(
    id: Option<number>,
    load: (number) -> Promise<number>,
): Promise<Option<number>> {
    id.map(load).map((points) => points * 2)
}
```

```ts title="credit.ts"
export async function credit(id: number | undefined, load: (id: number) => Promise<number>) {
  return id === undefined ? undefined : (await load(id)) * 2;
}
```

```ts title="main.ts"
import { credit } from "#tangi/credit";
let reads = 0;
const load = async (id: number) => {
  reads++;
  return id + 5;
};
console.log(await credit(0, load), (await credit(undefined, load)) ?? "guest", reads);
```

```text
10 guest 1
```

Zero is an ID, so a truthiness test would skip a real account. If the lookup itself can find no account, use `flatMap` with a callback returning `Promise<Option<number>>`. Use `orElse` for a fallback that should run only on a miss.

## Propagate a failure from a function

Use `findUser(id).await?` when a promise resolves to a Result or Option. The `.await` waits for the value; `?` returns its failure from the enclosing function. A bare `?` never waits. Use a separate function if you want to handle a failure locally.

A method named `await` is still called as `object.await()`. To read a record field named `await`, destructure it with an alias such as `{ await: value }`. Parameter defaults cannot await or propagate; do that in the function body.

```tangi title="shipping.tg"
export fn shipping(
    input: Result<number, string>,
    lookup: (number) -> Promise<Option<number>>,
) {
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

An invalid input skips the lookup. A missing price becomes a domain error through `Option.toResult`; zero remains a valid price. Return `Ok` or `Some` explicitly. Without an annotation, Tangi infers the union of the errors returned by `?` and the final expression. A rejected promise still rejects.

## Preserve different failure reasons

Suppose a checkout can fail locally with a message or remotely with an HTTP status. Keep both when the caller can act on them differently. The checkout needs the original quantity as well as the fetched price, so local bindings make the dependency clearer than a chain of callbacks.

```tangi title="checkout.tg"
export fn checkout(
    quantity: Result<number, string>,
    price: () -> Promise<Result<number, number>>,
) {
    const count = quantity?
    const cents = price().await?
    Ok(count * cents)
}
```

```ts title="checkout.ts"
type Result<T, E> = { ok: true; value: T } | { ok: false; error: E };
export async function checkout(
  quantity: Result<number, string>,
  price: () => Promise<Result<number, number>>,
): Promise<Result<number, string | number>> {
  if (!quantity.ok) return quantity;
  const result = await price();
  if (!result.ok) return result;
  return { ok: true, value: quantity.value * result.value };
}
```

```ts title="main.ts"
import { checkout } from "#tangi/checkout";
const unavailable = async () => ({ ok: false, error: 503 }) as const;
const local = await checkout({ ok: false, error: "invalid quantity" }, unavailable);
const remote = await checkout({ ok: true, value: 2 }, unavailable);
const paid = await checkout({ ok: true, value: 2 }, async () => ({ ok: true, value: 150 }));
console.log(!local.ok && local.error, !remote.ok && remote.error, paid.ok && paid.value);
```

```text
invalid quantity 503 300
```

The inferred error is `string | number`. An explicit `Result<number, string>` inside the promise would require converting the numeric status first. Use `mapErr` to keep details, for example to format the status. Use `withError` when every failure should have the same public message.

## Hide parser details at a public boundary

```tangi title="parse-input.tg"
export fn parseInput(text: string): Result<unknown, string> {
    JSON.parse<unknown>(text) |> Result.withError("Malformed JSON.")
}
```

```ts title="parse-input.ts"
export function parseInput(text: string) {
  try {
    return { ok: true, value: JSON.parse(text) as unknown } as const;
  } catch {
    return { ok: false, error: "Malformed JSON." } as const;
  }
}
```

```ts title="main.ts"
import { parseInput } from "#tangi/parse-input";
const zero = parseInput("0");
const bad = parseInput("{");
console.log(zero.ok && zero.value, !bad.ok && bad.error);
```

```text
0 Malformed JSON.
```

The replacement is evaluated even on success. For expensive work, pass a callback to `mapErr` instead. A successful parse proves only that the input was JSON. Validate its shape before reading fields.

## Report independent failures together

Use `collect` when the caller can fix several inputs at once. Both checks below run even if the first fails. If both fail, the errors arrive in input order. For dependent steps, use ordinary `?` so the first failure stops the sequence.

```tangi title="readings.tg"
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
