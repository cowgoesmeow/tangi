---
title: Chain steps without losing errors
description: Check a ticket request, reserve seats and issue a receipt. See which work runs on success, on failure and when a promise rejects.
---

Imagine a venue with a four-ticket limit. A sold-out show needs a different message from an invalid request. And if someone asks for five tickets, the box office shouldn’t receive a request at all.

Start with the decision you need to make. **Do you need the value again later?** Give it a name with `?`. **Does the next step only need the previous answer?** Chain the steps. Whether a step talks to a server is a separate question.

Use the [starter project](/start/). Each example stands alone: save the `.tg` file under `src/`, put the caller in `main.ts` at the project root and run `bun run build` followed by `bun main.ts`. The TypeScript version beside each example does the same job; you don’t need to copy it. Prices are in cents. The callers supply the box office functions, so you can run everything offline.

## Stop before calculating a misleading total

A price of zero is a free show. A missing price means the venue hasn’t published one yet. Substituting zero for both would let someone check out for free.

```tangi title="total.tg"
export fn total(price: Option<number>, seats: number): Result<number, string> {
    const cents = price |> Option.toResult("price pending")?
    Ok(cents * seats)
}
```

```ts title="total.ts"
export function total(price: number | undefined, seats: number) {
  if (price === undefined) return { ok: false, error: "price pending" } as const;
  return { ok: true, value: price * seats } as const;
}
```

`Option.toResult` gives the missing price a meaning here, where we know why it matters. `?` then makes a decision: take the number out of `Ok`, or return the `Err` from `total` immediately. The multiplication only sees a number. The final `Ok` tells the caller the calculation succeeded.

```ts title="main.ts"
import { total } from "#tangi/total";
for (const price of [250, 0, undefined]) {
  const bill = total(price, 2);
  console.log(bill.ok ? bill.value : bill.error);
}
```

```text
500
0
price pending
```

If you’re rendering a price badge rather than taking payment, there might be no error to explain. Keep the `Option` and use `price.map((cents) => cents * seats)` instead. An absent price stays absent.

## Keep a local check synchronous

The form has already parsed a whole number or reported a spelling mistake. Now enforce the venue’s limit and calculate a preview at 250 cents per ticket. This runs on every edit, so the UI should get an answer immediately.

```tangi title="preview.tg"
fn allowed(seats: number): Result<number, string> {
    if seats < 1 { Err("select a seat") }
    else if seats > 4 { Err("four tickets maximum") }
    else { Ok(seats) }
}

export fn preview(input: Result<number, string>): Result<number, string> {
    input.flatMap(allowed).map((seats) => seats * 250)
}
```

```ts title="preview.ts"
type Result = { ok: true; value: number } | { ok: false; error: string };
export function preview(input: Result): Result {
  if (!input.ok) return input;
  if (input.value < 1) return { ok: false, error: "select a seat" };
  if (input.value > 4) return { ok: false, error: "four tickets maximum" };
  return { ok: true, value: input.value * 250 };
}
```

`allowed` can refuse the request, so use `flatMap`: its answer becomes the next result. Using `map` there would put a second `Result` inside the first one. Multiplying an accepted count just produces a number, so use `map` for that step.

```ts title="main.ts"
import { preview } from "#tangi/preview";
for (const seats of [2, 5]) {
  const quote = preview({ ok: true, value: seats });
  console.log(quote.ok ? quote.value : quote.error);
}
const typo = preview({ ok: false, error: "enter a whole number" });
if (!typo.ok) console.log(typo.error);
```

```text
500
four tickets maximum
enter a whole number
```

The typo skips both callbacks. Five reaches `allowed` but skips the multiplication. Neither path creates a promise.

## Wait for a seat hold, then format it locally

Two people can see the same preview. Only the box office knows who got the last seats. It returns a hold code on success or a reason such as `sold out`. We want a label only when a hold actually exists.

```tangi title="hold.tg"
export fn hold(
    request: Result<number, string>,
    reserve: (number) -> Promise<Result<string, string>>,
): Promise<Result<string, string>> {
    request.flatMap(reserve).map((code) => `Hold ${code}`)
}
```

```ts title="hold.ts"
type Result<T> = { ok: true; value: T } | { ok: false; error: string };
export async function hold(
  request: Result<number>,
  reserve: (n: number) => Promise<Result<string>>,
): Promise<Result<string>> {
  if (!request.ok) return request;
  const held = await reserve(request.value);
  if (!held.ok) return held;
  return { ok: true, value: `Hold ${held.value}` };
}
```

`reserve` still makes a decision, so it still needs `flatMap`. This time it returns a promise. The next `map` waits for that decision and receives the code, never a promise or a result wrapper. Even an invalid request gives the caller one promise to await.

```ts title="main.ts"
import { hold } from "#tangi/hold";
const calls: number[] = [];
async function reserve(n: number) {
  calls.push(n);
  return n === 1
    ? ({ ok: true, value: "A7" } as const)
    : ({ ok: false, error: "sold out" } as const);
}
const requests = [
  { ok: false, error: "invalid" },
  { ok: true, value: 2 },
  { ok: true, value: 1 },
] as const;
for (const request of requests) {
  const result = await hold(request, reserve);
  console.log(result.ok ? result.value : result.error);
}
console.log("requests:", calls.join(","));
```

```text
invalid
sold out
Hold A7
requests: 2,1
```

Notice the missing third request. The local error cost no network call. The second request did reach the venue, but the message never acquired a misleading `Hold` prefix.

## Put it together: issue a receipt once

Now the buyer presses **Confirm**. The box office needs the seat count, and the receipt needs both that count and the booking code. Keeping the count in a local variable lets the last line use it without sending extra data through every callback.

```tangi title="book.tg"
fn checkLimit(n: number): Result<number, string> {
    if n < 1 || n > 4 { Err("choose one to four tickets") } else { Ok(n) }
}

export fn book(
    parsed: Result<number, string>,
    reserve: (number) -> Promise<Result<string, string>>,
    issue: (string) -> Promise<Result<string, string>>,
) {
    const seats = parsed.flatMap(checkLimit)?
    const receipt = reserve(seats).flatMap(issue).map((id) => `Receipt ${id}`).await?
    Ok(`${receipt} for ${seats}`)
}
```

```ts title="book.ts"
type Result<T> = { ok: true; value: T } | { ok: false; error: string };
export async function book(
  parsed: Result<number>,
  reserve: (n: number) => Promise<Result<string>>,
  issue: (code: string) => Promise<Result<string>>,
): Promise<Result<string>> {
  if (!parsed.ok) return parsed;
  const seats = parsed.value;
  if (seats < 1 || seats > 4) return { ok: false, error: "choose one to four tickets" };
  const held = await reserve(seats);
  if (!held.ok) return held;
  const issued = await issue(held.value);
  if (!issued.ok) return issued;
  return { ok: true, value: `Receipt ${issued.value} for ${seats}` };
}
```

Read `.await?` as two steps. First wait for the chain’s answer. Then return early if it failed, exactly as with the synchronous `?` above. The compiler infers an async function from the wait. `?` alone never waits for a promise.

Try four bookings. Instead of trusting the final message, record which operations actually ran.

```ts title="main.ts"
import { book } from "#tangi/book";
for (const n of [5, 4, 3, 2]) {
  const calls: string[] = [];
  const answer = await book(
    { ok: true, value: n },
    async (count) => {
      calls.push("reserve");
      return count === 4 ? { ok: false, error: "sold out" } : { ok: true, value: `B${count}` };
    },
    async (code) => {
      calls.push("issue");
      return code === "B3" ? { ok: false, error: "hold expired" } : { ok: true, value: code };
    },
  );
  console.log(calls.join(" → ") || "local", "|", answer.ok ? answer.value : answer.error);
}
```

```text
local | choose one to four tickets
reserve | sold out
reserve → issue | hold expired
reserve → issue | Receipt B2 for 2
```

The fourth line is the only one that produced a receipt. The third is worth keeping in a test: a successful hold doesn’t guarantee a completed booking. This code calls `issue` at most once per attempt; a real service still needs an idempotency key if the browser retries.

**What if the connection drops?** A rejected promise is different from a fulfilled `Err("sold out")`. It still rejects `book`. Catch transport failures at the [service boundary](/tutorials/cookbook/) if your caller needs a typed reason. If you want to show several independent form errors before contacting the venue, [collect them together](/language/errors/#report-independent-failures-together) instead of stopping at the first one.
