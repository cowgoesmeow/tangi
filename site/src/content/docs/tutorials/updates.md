---
title: Keep a live board current
description: Preview changes without mutating published data, choose what to do with overlapping saves and publish a package for TypeScript consumers.
---

Two operators edit the same event. One drags a seat count from 8 to 12, producing four updates. The other requests a fresh post because the original message disappeared. Only the last seat count matters. Losing the repost request would leave everyone looking at a missing board.

## Preview a change without committing it

```tg
export fn preview(board: Map<string, number>, name: string, seats: number): Map<string, number> {
    Map.with(board, name, seats)
}

export fn publish(board: Map<string, number>, changes: Map<string, number>): Map<string, number> {
    for (name, seats) in changes {
        Map.set(board, name, seats)
    }
    board
}
```

Save this as `board.tg`, run `tangi build board.tg`, then run this caller with Bun:

```ts
import assert from "node:assert/strict";
import { preview, publish } from "./.tangi/board.ts";
const board = new Map([["hall", 8]]);
const draft = preview(board, "hall", 12);
assert.equal(board.get("hall"), 8);
assert.equal(draft.get("hall"), 12);
assert.equal(publish(board, draft), board);
assert.equal(board.get("hall"), 12);
```

**Upgrading?** Previously `Map.set` and `Set.add` made copies. They now mutate and return the same receiver. Use `Map.with` and `Set.with` for a new collection, `without` for a copy excluding a key, and `delete` for an in-place removal that reports success. `Array.push` returns the new length, not an array. Copy before sorting or reversing if another caller still owns the original. A readonly receiver can't be mutated.

A loop over a map is live: removing a not-yet-visited entry skips it, and appending a new entry can extend the loop. If your callback writes into that map, take a snapshot with `Map.entries(board)` first. Don't repeatedly delete and reinsert the current key. For an async source, `for await update in updates { publish(board, update) }` pulls the next item as the loop progresses. Where the runtime supports it, `Map.getOrInsertComputed(groups, name, makeGroup)` avoids constructing unused groups on hits.

## Choose what a second request means

A mutex alone doesn't tell you what work you can discard. Choose the observable result first:

- **Share a read.** Two viewers request the same roster. Store the running promise by event ID. Both viewers await it. In cleanup, remove the entry only if it still points at this promise. Otherwise an old completion could erase a newer retry.
- **Serialize writes.** Three payments must all reach the ledger. Chain each write after the previous one settles. Return its own rejection to its caller, but let the next write start after either outcome. Don't accumulate failed promises forever.
- **Replace a pending snapshot.** While one publication runs, retain the newest board and combine outstanding `force` and `repost` flags with Boolean OR. Never replace an in-flight write by simply forgetting its promise. A full snapshot can replace another full snapshot; a sparse patch generally cannot.

For a board with a 1.5-second cooldown, imagine this trace:

| Clock   | Event                        | What observers should see                                                     |
| ------- | ---------------------------- | ----------------------------------------------------------------------------- |
| 0 ms    | Publishing 8 succeeds        | The successful write starts the cooldown.                                     |
| 100 ms  | Request 9, then 10           | One timer owns pending 10.                                                    |
| 200 ms  | Force a repost of 12         | Cancel the timer and start 12 immediately.                                    |
| 250 ms  | Request 13 during that write | Only 13 is pending; do not start a parallel write.                            |
| 300 ms  | The repost fails             | Report that failure. Keep the newer request; don't retry the old one forever. |
| 1500 ms | An obsolete timer fires      | Its identity no longer matches. It must do nothing.                           |

On shutdown, stop admission first. Cancel the outstanding timer, then either drain the latest accepted snapshot or explicitly reject it. Pass an `AbortSignal` to cancellable I/O and await settlement before closing the resource. Aborting a signal doesn't undo an already committed write. These are application policies; the compiler can't choose whether losing a payment or delaying a board is acceptable.

Use a controllable clock to keep that policy testable. Append this decision to `board.tg`. A callback reads time only when a deadline matters. Each scheduled callback captures its own ticket number; don't compare wall-clock timestamps to decide who owns a timer.

```tg
export fn nextWrite(
    force: boolean,
    closing: boolean,
    timer: boolean,
    last: Option<number>,
    now: () -> number,
): string {
    if closing || force {
        "write"
    } else {
        match last {
            None -> "write",
            Some(sent) -> if now() - sent >= 1500 {
                "write"
            } else if timer {
                "keep"
            } else {
                "schedule"
            },
        }
    }
}
```

For example, the following caller owns a single board. It replaces only unsent snapshots. It clears the pending slot before starting I/O so another edit during that write survives. A real application would connect `fire` to a timer and `send` to its publisher. Here both are under test control.

```ts
import { nextWrite } from "./.tangi/board.ts";
let now = 100;
let last = 0;
let serial = 0;
let ticket: number | undefined;
let pending: { seats: number; repost: boolean } | undefined;
let active: Promise<void> | undefined;
let closing = false;
const trace: string[] = [];
const abort = new AbortController();
const sends: Array<PromiseWithResolvers<void>> = [];
function pump() {
  if (active || !pending) return;
  const action = nextWrite(pending.repost, closing, ticket !== undefined, last, () => now);
  if (action === "keep") return;
  if (action === "schedule") {
    ticket = ++serial;
    trace.push("schedule " + ticket);
    return;
  }
  ticket = undefined;
  const job = pending;
  pending = undefined;
  trace.push((job.repost ? "repost " : "send ") + job.seats);
  const write = Promise.withResolvers<void>();
  sends.push(write);
  const cancel = () => write.reject(abort.signal.reason);
  abort.signal.addEventListener("abort", cancel, { once: true });
  active = write.promise
    .then(
      () => {
        last = now;
      },
      (error) => {
        trace.push(error.message);
      },
    )
    .finally(() => {
      abort.signal.removeEventListener("abort", cancel);
      active = undefined;
      pump();
    });
}
function request(seats: number, repost = false) {
  if (closing) throw new Error("closed");
  pending = { seats, repost: repost || Boolean(pending?.repost) };
  pump();
}
function fire(owner: number) {
  if (owner !== ticket) return;
  ticket = undefined;
  pump();
}
request(9);
request(10);
now = 200;
request(12, true);
now = 250;
request(13);
now = 300;
sends[0]!.reject(new Error("offline"));
await active;
now = 1500;
fire(1);
assert.deepEqual(trace, ["schedule 1", "repost 12", "offline", "schedule 2"]);
fire(2);
sends[1]!.resolve();
await active;
request(14);
closing = true;
pump();
abort.abort(new Error("cancelled"));
await active;
assert.throws(() => request(15), /closed/);
assert.deepEqual(trace.slice(4), ["send 13", "schedule 3", "send 14", "cancelled"]);
```

This test reports a failed write once and drains the last snapshot on close until cancellation. It doesn't silently convert failure into success for a waiting caller: this is a fire-and-report board, not a payment queue. For acknowledged writes, return each caller its own completion promise instead.

## Choose a clock

`Date.now()` is now a millisecond number. Use `new Date()` for an object and a monotonic clock for measuring elapsed work in a process. For “every Monday at nine in Paris”, use a civil date and an explicit time zone. Adding 24 hours across a daylight-saving transition can change the local hour. In a host with Temporal, `Temporal.PlainDate.from("2026-03-29").add({ days: 1 })` gives the next calendar date. Tangi doesn't install a polyfill: check both your runtime and its type declarations.

## Publish one source of truth

Keep the board in a Tangi package. Point Tangi siblings at the source, TypeScript editors at declarations and JavaScript callers at the built module. Give subpaths the same three destinations. For `src/board.tg`:

```json
{
  "name": "@events/board",
  "type": "module",
  "exports": {
    ".": {
      "tangi": "./src/board.tg",
      "types": "./dist/board.d.ts",
      "import": "./dist/board.js",
      "default": "./dist/board.js"
    }
  }
}
```

Run `tangi build src --root-dir src --out-dir dist --emit js` before opening a TS consumer. `--emit dts` is useful when another builder owns the JS. It can't refresh executable code. Keep the source alongside the declaration maps for navigation.

At the workspace root use `tangi build --workspace --explain`. Use `-p @events/board` for one package and its Tangi dependencies. If a dependency fails, a previous successful build can still be on disk. Check `tangi doctor` before debugging an old result in the browser. Watch rebuilds packages; your own application runner still controls restarts.

Review inferred public signatures with `tangi check --fix --dry-run` before writing with `tangi check --fix`. If a type cannot be named safely, choose the public type yourself instead of widening it. In particular, keep the input-dependent overloads from [the roster tutorial](/tutorials/roster/) rather than replacing them with a union-only signature.
