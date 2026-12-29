---
title: Run independent requests together
description: Bound independent work, preserve order, and cancel cooperatively.
---

A shopper selects six products to compare. Fetching one card at a time makes the last card wait for every other request. Starting them all at once can exhaust the store’s connection pool. With `Promise.mapConcurrent`, two cards can load at a time and the first product stays in the first column, even if it finishes last.

Start with a local calculation so you can see the order without a server. Replace `double` with the request for one card when you connect the store.

```tangi title="concurrency.tg"
fn double(value: number, signal: AbortSignal): Promise<number> {
    signal |> AbortSignal.throwIfAborted
    Promise.resolve(value * 2)
}

export fn doubled(values: Array<number>): Promise<Array<number>> {
    values |> Promise.mapConcurrent(2, double)
}
```

```ts title="concurrency.ts"
export async function doubled(values: number[]): Promise<number[]> {
  const controller = new AbortController();
  const output: number[] = new Array(values.length);
  let next = 0;
  async function worker() {
    while (!controller.signal.aborted && next < values.length) {
      const index = next++;
      try {
        controller.signal.throwIfAborted();
        output[index] = await Promise.resolve(values[index] * 2);
      } catch (error) {
        controller.abort(error);
        throw error;
      }
    }
  }
  await Promise.all(Array.from({ length: Math.min(2, values.length) }, worker));
  return output;
}
```

```ts title="main.ts"
import { doubled } from "#tangi/concurrency";
console.log((await doubled([3, 1, 2])).join(", "));
```

```text
6, 2, 4
```

Pass a callback, not an array of already-started promises. `Promise.all` cannot limit work that has already begun. An empty array resolves to an empty array without invoking the callback. A limit must be a positive safe integer; invalid limits reject before starting work.

## Time budgets and retries

`Promise.timeout(task, milliseconds)` creates an `AbortSignal` and supplies it to a lazy task. A timeout rejects with an `Error` named `TimeoutError` and aborts that signal. A completed or rejected task clears its timer. Durations must be finite numbers from 0 through 2147483647 milliseconds; invalid durations reject without starting the task.

To give a whole batch one budget, define a task accepting `signal: AbortSignal`, call `Promise.mapConcurrentWithSignal(items, limit, signal, worker)` inside it, and pass that task to `Promise.timeout(task, 500)`. Starting a separate timeout for each item would not enforce a budget for the complete batch.

`Promise.retry(task, attempts)` retries **rejected JavaScript promises**, including synchronous exceptions from the callback. `attempts` includes the first call and must be a positive safe integer. Attempts run sequentially, yielding to the event loop between attempts. Use only for operations safe to repeat: retrying a payment without an idempotency key can charge twice.

`Promise.retryWithSignal(task, attempts, signal)` stops retrying when its parent signal aborts. Use this inside a timeout task to share the same budget rather than starting an independent retry scope. `Promise.mapConcurrentWithSignal(items, limit, signal, worker)` similarly connects a batch to an outer cancellation scope. Already-aborted signals reject before invoking callbacks. Parent listeners are removed when the operation settles.

## Recover from a brief outage, not a business decision

Suppose a price lookup sometimes loses its connection. It’s safe to read again. If the store answers “sold out”, asking the same question twice just wastes time. Give the lookup two attempts **in total** and share a single deadline between them.

```tangi title="price.tg"
export fn price(read: (AbortSignal) -> Promise<Result<number, string>>): Promise<Result<number, string>> {
    Promise.timeout((signal: AbortSignal) => Promise.retryWithSignal(read, 2, signal), 1000)
}
```

```ts title="price.ts"
type Price = { ok: true; value: number } | { ok: false; error: string };
export async function price(read: (signal: AbortSignal) => Promise<Price>): Promise<Price> {
  const budget = new AbortController();
  let timer: ReturnType<typeof setTimeout> | undefined;
  const expired = new Promise<never>((_, reject) => {
    timer = setTimeout(() => {
      const error = new Error("Operation timed out");
      error.name = "TimeoutError";
      budget.abort(error);
      reject(error);
    }, 1000);
  });
  try {
    for (let attempt = 1; ; attempt++) {
      budget.signal.throwIfAborted();
      try {
        return await Promise.race([read(budget.signal), expired]);
      } catch (error) {
        if (attempt === 2) throw error;
      }
    }
  } finally {
    clearTimeout(timer);
  }
}
```

```ts title="main.ts"
import { price } from "#tangi/price";
let calls = 0;
const answer = await price(async (signal) => {
  signal.throwIfAborted();
  if (++calls === 1) throw new Error("connection lost");
  return { ok: false as const, error: "sold out" };
});
console.log(calls, answer.ok ? answer.value : answer.error);
const unavailable = await price(async () => {
  calls++;
  return { ok: false as const, error: "not listed" };
});
console.log(calls, unavailable.ok ? unavailable.value : unavailable.error);
```

```text
2 sold out
3 not listed
```

The first lookup needed two calls. The second made just one. In a real adapter, pass the signal into `fetch(url, { signal })` so the deadline also stops the network request. Convert a known “not listed” response into an `Err` rather than throwing it.

## Cancellation is cooperative

A rejected worker aborts its batch's shared signal and prevents queued work from starting. Parent cancellation rejects the operation promptly. Started work must honor the signal: pass it to signal-aware foreign APIs, call `AbortSignal.throwIfAborted(signal)` between chunks, or use `Promise.delayWithSignal(milliseconds, signal)` instead of an uncancellable delay. The delay clears its timer and unregisters its abort listener when it finishes or is cancelled.

Cancellation cannot stop arbitrary JavaScript or undo side effects. These helpers do not wait indefinitely for an uncooperative worker. Late rejections from started work remain observed, but resources owned by callbacks must be released by those callbacks, typically using the foreign API's cancellation mechanism. A foreign `fetch` adapter should pass the supplied signal to `fetch`; ordinary `Http.get` does not implicitly inherit a cancellation scope.

## Domain errors are values

`Promise<Result<T, E>>` has two different failure channels:

- A fulfilled `Err` is a domain value. It is returned in order by a batch and does **not** trigger cancellation or retry.
- A rejected JavaScript promise is an execution failure. It rejects the batch, aborts siblings, or consumes a retry attempt. Rejection reasons are preserved, not converted into `Result` values.

Use `Result.collect` after awaiting a batch if you want to accumulate domain errors. Use `Promise.allSettled` when every already-started promise must be represented as a result.

## Existing chains stay sequential

Neither `await`, ordinary promise chains, nor `collect` blocks acquire implicit parallelism. Keep dependent steps sequential; opt into `mapConcurrent` only when items are independent. This makes resource use and side-effect ordering visible at the call site.
