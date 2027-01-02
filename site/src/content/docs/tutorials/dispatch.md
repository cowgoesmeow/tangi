---
title: Dispatch the first available crew
description: Check a form submission, choose a station and tell the dashboard what happened without changing the JavaScript caller.
---

A dispatcher asks for three seats. The browser sends `"3"`. The capacity service returns a number. Comparing strings would put `"10"` before `"3"`, and accepting an empty form as zero would send a vehicle nobody requested. Let's keep that conversion in one place, then use the same domain code from a browser and a worker.

## Decode once

Start in an empty directory with Bun and [Tangi installed](/start/). Save this small existing validator as `schema.ts`. It implements the part of Standard Schema our form needs. If you already have a compatible Zod or ArkType schema, export that instead. You don't need a second validation library.

```ts title="schema.ts"
export const seats = {
  "~standard": {
    version: 1 as const,
    vendor: "dispatch",
    types: undefined as { input: string; output: number } | undefined,
    validate(raw: unknown) {
      if (typeof raw === "string" && /^[1-9][0-9]?$/.test(raw)) {
        return { value: Number(raw) };
      }
      return { issues: [{ message: "Enter 1 to 99 seats", path: ["seats"] }] };
    },
  },
};
```

Create `dispatch.tg`. Append the Tangi blocks in order.

```tg
import { seats } from "./schema"

export type SeatInput = StandardSchema.Input<typeof seats>
export type SeatCount = StandardSchema.Output<typeof seats>

export fn decodeSeats(raw: unknown) {
    StandardSchema.validate(seats, raw)
}

fn encodeSeats(count: SeatCount): SeatInput {
    `${count}`
}

export const seatCodec = { decode: decodeSeats, encode: encodeSeats }
```

`SeatInput` is a string for the form. `SeatCount` is a number for the capacity check. The function takes `unknown` because a caller can bypass the form altogether. It returns a promise in both the synchronous and asynchronous cases. Await it once, then use the success value or show the issue next to the field named by its path. A validator that throws has failed to run; that's a rejection, not a bad form submission.

`seatCodec` pairs the schema's decoder with a policy you choose for writes. The number `3` doesn't tell you what the form looked like. Dispatch sends `"3"` back, with no padding, to satisfy the same one-to-99 rule. A different destination might require `"03"`. Choose that encoding at the boundary rather than guessing an inverse from a transform.

## Let the catalog define the routes

The order of stations is dispatch policy. A second list in a dropdown would drift the first time someone changed the priority. Check each row without losing the exact names a caller can select.

```tg
struct Station { name: string, route: string }

#[satisfies(ReadonlyArray<Station>)]
export const stations = readonly [
    { name: "North", route: "/north" },
    { name: "Harbor", route: "/harbor" },
]
type StationRow = Type.Element<typeof stations>

export fn columns(): ["name", "route"] { Type.keys<Station>() }
```

Rename `route` to `url` in one row. The mistake now surfaces here, before a broken link reaches the board. The TypeScript caller still knows that the first station is `"North"`. `readonly` protects code that respects the types; it doesn't freeze objects in JavaScript. Keeping the array literal intact also lets a build tool inspect it without running the module.

## Stop at the first open station

Ask for capacity in priority order. A lookup can be expensive, and the next station may be offline, so stop as soon as one can help.

```tg
export fn choose(required: number, capacity: (string) -> number): Option<string> {
    const candidates: ReadonlyArray<StationRow> = stations
    let index = 0
    loop {
        match candidates[index] {
            None -> break None,
            Some(station) -> {
                if capacity(station.name) >= required {
                    break Some(station.route)
                } else {
                    index = index + 1
                    continue
                }
            },
        }
    }
}
```

`Station` describes what a row must contain. `StationRow` describes the rows we actually have, including their literal names and readonly fields. The local `ReadonlyArray` view lets us use a changing index without copying the catalog or losing the exact tuple type for callers.

`break` supplies the result of `loop`. Exhausting the list is normal, so the caller gets `None`. A failed capacity request should still escape. Use `while` for work that has no result. A `break` inside a nested loop exits only that loop; it cannot jump out of a callback or `collect` block.

## Start independent reads together

The board needs both the number of free seats and the queue length. Neither request needs the other’s result. Pass functions so we can see exactly when the requests start.

```tg
export fn snapshot(free: () -> Promise<number>, waiting: () -> Promise<number>): Promise<{ free: number, waiting: number }> {
    Promise.props({ free: free(), waiting: waiting() })
}

export fn notify(send: Option<(string) -> string>, render: () -> string): Option<string> {
    send?.(render())
}
```

Both reads start before the join waits. A failed read rejects the join; it doesn't cancel the other request. Use a pool when you need a concurrency limit. For a background update use `Promise.detach(job, report)` with a rejection handler. Reserve `Promise.ignore(job)` for a failure you really intend to lose.

A worker with no display doesn't even render the message. Keep the optional call on its receiver when it needs `this`. For a direct pass-through, return the existing promise. If cleanup must run **after** it settles, await inside `try` before `finally` instead.

## Keep the original error

A JavaScript caller already checks `instanceof Error` and reads a machine-readable code. Avoid throwing a record or catching and wrapping every error at the package boundary.

```tg
#[class(Error)]
export struct DispatchError { readonly code: string }

impl DispatchError {
    fn constructor(self.code, message: string) {
        super(message)
        self.name = "DispatchError"
    }
}
```

When upgrading an explicit constructor from 0.52, replace the object argument in JavaScript with positional arguments in the declared order. `self.code` uses the declared field type and stores the argument after base initialization. Ordinary record construction is unchanged. For optional updates, `Option<string | null>` distinguishes omitted, explicitly cleared and supplied values. A second `Option` would give two meanings to `undefined`; use a tagged mutation when the operations need names.

## Run the whole request

Run `tangi check dispatch.tg` before connecting the form. Your editor shows Tangi errors as you type, then checks the generated TypeScript when you pause. The command waits for both, so it can catch a mismatch between the form and the schema even if you just finished editing. Fix the `.tg` source at the reported call, not the generated file.

Run `tangi build dispatch.tg`. Save this as `try.ts` and run `bun try.ts`.

```ts
import assert from "node:assert/strict";
import {
  choose,
  columns,
  decodeSeats,
  DispatchError,
  notify,
  seatCodec,
  snapshot,
  stations,
} from "./.tangi/dispatch.ts";

const requested = await seatCodec.decode("3");
if (!requested.ok) throw new DispatchError("FORM", requested.error[0].message);
assert.equal(seatCodec.encode(requested.value), "3");
const checked: string[] = [];
const route = choose(requested.value, (name) => {
  checked.push(name);
  return name === "North" ? 10 : 2;
});
assert.equal(route, stations[0].route);
assert.deepEqual(checked, ["North"]);
assert.equal(
  choose(12, () => 10),
  undefined,
);
assert.deepEqual(columns(), ["name", "route"]);
const invalid = await decodeSeats("");
if (invalid.ok) throw Error("empty request accepted");
assert.deepEqual(invalid.error[0].path, ["seats"]);
const started: string[] = [];
const board = snapshot(
  async () => {
    started.push("free");
    return 10;
  },
  async () => {
    started.push("waiting");
    return 3;
  },
);
assert.deepEqual(started, ["free", "waiting"]);
assert.deepEqual(await board, { free: 10, waiting: 3 });
assert.equal(
  notify(undefined, () => {
    throw Error("unnecessary render");
  }),
  undefined,
);
const error = new DispatchError("OFFLINE", "Capacity unavailable");
assert(error instanceof Error && error.code === "OFFLINE");
```

Try changing North's capacity to two and Harbor's to five. Predict both the route and the list of calls before running it. Next, [give a mobile and a fixed crew different result types](/tutorials/roster/) without asking either screen to cast the result.
