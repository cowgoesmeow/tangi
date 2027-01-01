---
title: Choose where failures become values
description: Parse a setting, call JavaScript, and decide which failures a caller must handle.
---

A settings screen receives text. A JavaScript SDK can throw. A filesystem call can reject. These are different boundaries: don't make every imported call fallible, and don't let an invalid setting silently become zero.

Use [Tangi 0.52.0 and Bun](/start/). Start with `tangi init boundary-demo`, enter the directory and run `bun install`. Save the following module as `src/settings.tg`.

## Reject a half-written number

```tangi title="settings.tg"
export fn copies(text: string): Result<number, string> {
    const count = Number.parseInteger(text).mapErr((_) => "Enter a whole number")?
    if count < 1 { Err("Choose at least one copy") } else { Ok(count) }
}
```

```ts title="settings.ts"
export function copies(text: string) {
  const value = text.trim();
  if (!/^[+-]?\d+$/.test(value)) return { ok: false as const, error: "Enter a whole number" };
  const count = Number(value);
  if (!Number.isSafeInteger(count)) return { ok: false as const, error: "Enter a whole number" };
  return count < 1
    ? { ok: false as const, error: "Choose at least one copy" }
    : { ok: true as const, value: count };
}
```

Try `"2"`, `"0"` and `"2 boxes"`. The last input must not become two copies. `Number.parse` accepts a complete numeric input; `Number.parseInteger` additionally requires an integer. `BigInt.parse` and `Boolean.parse` also return `Result`, rather than using JavaScript's truthiness or a partial parse. In particular, text that says `"false"` should not turn a switch on. Check the error before changing saved settings.

## Catch only the operation you own

All JavaScript calls, including npm calls, are native calls in 0.51. They return their declared value and can throw. Imports do not select a different exception policy. Use `Result.try` where your application chooses to turn failure into data.

Create this small local JavaScript boundary as `src/boundary.ts`:

```ts title="boundary.ts"
export function decode(text: string): { copies: number } {
  const document: unknown = JSON.parse(text);
  if (
    typeof document !== "object" ||
    document === null ||
    !("copies" in document) ||
    typeof document.copies !== "number" ||
    !Number.isSafeInteger(document.copies) ||
    document.copies < 1
  )
    throw new Error("Expected a positive copy count");
  return { copies: document.copies };
}
export async function fetchText(url: string): Promise<string> {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`HTTP ${response.status}`);
  return response.text();
}
```

Replace `src/settings.tg` with this complete module (it keeps the parser from the first chapter):

```tangi title="settings.tg"
import { decode, fetchText } from "./boundary"

export fn copies(text: string): Result<number, string> {
    const count = Number.parseInteger(text).mapErr((_) => "Enter a whole number")?
    if count < 1 { Err("Choose at least one copy") } else { Ok(count) }
}

export fn readDocument(text: string): Result<{ copies: number }, string> {
    Result.try(() => decode(text), mapErr: (_) => "Invalid settings")
}

export async fn loadDocument(url: string): Result<{ copies: number }, string> {
    const text = Result.try(() => fetchText(url), mapErr: (_) => "Could not load settings").await?
    readDocument(text)
}
```

The first capture returns `Result<{ copies: number }, string>`. The second returns `Promise<Result<string, string>>`: it captures a synchronous throw while starting the request **and** a rejection from the returned promise. `.await?` waits, then returns an `Err` early. Without `mapErr`, the error payload remains `unknown`, including thrown strings or null. Use `Result.try(() => decode(text), mapErr: Error.fromUnknown)` when you need an `Error` instead. Merely awaiting a native promise does not catch its rejection.

Build with `tangi check src/` and `bun run build`. In a root-level `main.ts`, call the generated module through the [package import mapping](/start/#package-imports):

```ts title="main.ts"
import { copies, readDocument } from "#tangi/settings";

for (const input of ["2", "0", "2 boxes"]) console.log(input, copies(input));
console.log(readDocument('{"copies":2}'));
console.log(readDocument("{"));
console.log(readDocument('{"copies":0}'));
```

Run `bun main.ts`. The last two documents fail for different reasons: `"{"` is malformed, while `{"copies":0}` is valid JSON but not a usable print job. The adapter checks both before handing a count to Tangi. A schema or codec can take over that job for a larger record. Try changing the boundary to throw before returning its promise; the explicit capture should still produce the same public error.

## Keep unexpected failures exceptional

Use native `throw` and `try`/`catch`/`finally` when cleanup or an exceptional exit is the right contract. A throw has type `never`, so it can inhabit a branch that does not return a value. A catch receives an unknown thrown value: JavaScript can throw strings as well as errors. Normalize it with `Error.fromUnknown` before reading error details.

For a missing value that violates your program's assumptions, `option.orThrow(() => error)` creates the error only on absence. `result.orThrow()` can throw an `Error` payload directly. For other failures, supply a mapper such as `result.orThrow((reason) => Error.fromUnknown(reason))`. A user entering `"2 boxes"` should normally receive an `Err`, not crash the screen.

```tangi title="cleanup.tg"
export fn withCleanup(work: () -> string, cleanup: () -> ()): string {
    try {
        work()
    } catch (error) {
        throw Error.fromUnknown(error)
    } finally {
        cleanup()
    }
}
```

Give `withCleanup` a successful callback, then one that throws. In both cases the cleanup callback runs; the successful value returns normally, while the failure leaves as an exception. Catching and rethrowing here normalizes the thrown value without pretending it was a successful result.

Keep the capture small. Wrapping an entire handler can accidentally turn a programming bug into a misleading “invalid JSON” message. A `finally` block handles cleanup whether the operation returns or throws. Keep its body focused on cleanup; explicit throwing or propagation from finally is diagnosed because it could replace the original outcome.

Continue with [an editable delivery](/language/dispatch/) to preserve another user's changes, or [the interoperability cookbook](/tutorials/cookbook/) to run one consumer against both implementations.
