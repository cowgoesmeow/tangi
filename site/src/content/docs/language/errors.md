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
export function station(name: string | null | undefined): string {
  return name == null ? "offshore" : name;
}
```

Both return `"offshore"` for `undefined` or `null` at the TypeScript boundary and preserve `""`. Floe erases `Some` to its value and emits `None` as `undefined`: there is no option wrapper to allocate. Its generated boundary accepts both nullish values as absence. Floe makes absence handling a match; TypeScript expresses it directly with a union and a check.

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

export function stationLabel(name: string | null | undefined): string {
  const fallback = (): string => "offshore";
  return name == null ? fallback() : name;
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
  lookup: () => Promise<number | null | undefined>,
  save: (id: number) => Promise<string | null | undefined>,
): Promise<Result<string, string>> {
  const id = await lookup();
  if (id == null) return { ok: false, error: "missing account" };
  const receipt = await save(id);
  return receipt == null ? { ok: false, error: "expired" } : { ok: true, value: receipt };
}
```

Both versions preserve ID `0` and a receipt of `""`. A rejected promise still rejects: `Option.toResult` handles absence, not exceptions. For a checkout with several independent missing fields, use `collect` instead.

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
