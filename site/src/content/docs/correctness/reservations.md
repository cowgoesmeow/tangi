---
title: Sell the last seat once
description: Combine contracts, generated requests, finite histories and a solver proof in one reservation desk.
---

Ada cancels her paid booking. Ben takes the newly available seat. Then Ada’s browser retries the cancellation. A handler that increments availability on every cancellation now shows another seat for sale. A handler that blindly refunds every request pays Ada twice. Testing a single book-and-cancel cycle misses both failures.

## Separate the quantity from the owner

Start in an empty directory with Bun, Tangi and [Z3](/correctness/escrow/). The venue accepts a group only if everyone fits. Save `capacity.tg`. A return value of zero means decline, not a partial sale.

```tg title="capacity.tg"
export fn grant(free: number, requested: number): number {
    if requested <= free { requested } else { 0 }
}

fn legal(free: number, requested: number): boolean {
    free >= 0 && requested > 0
}

fn fits(free: number, requested: number, seats: number): boolean {
    seats >= 0 && free - seats >= 0 &&
        ((requested <= free && seats == requested) || (requested > free && seats == 0))
}
```

```sh
tangi prove capacity.tg grant --requires legal --ensures fits
```

Expect `proved` for the admitted signed 32-bit inputs. Change the comparison to `<` and the last exact fit fails. Restore `<=`. Even with the proof, two requests can each see `free = 1`. We still need a decision about who owns the seat.

## Turn a booking into a decision

For the last seat, model two distinct paid booking IDs. Each can book once, cancel once and retry either action. Save `desk.tg`. Each booking record is 0 (unused), 1 (active) or 2 (cancelled and refund requested). A cancellation before a booking is a no-op here. A new purchase after cancellation requires a new booking ID.

```tg title="desk.tg"
import { grant } from "./capacity"

export struct Decision {
    status: number,
    refund: boolean,
}

export fn decide(status: number, other: number, cancel: boolean): Decision {
    Contract.requires(status >= 0 && status <= 2, "bad booking status")
    const free = if other == 1 || status == 1 { 0 } else { 1 }
    const accept = status == 0 && !cancel && grant(free, 1) == 1
    const refund = cancel && status == 1
    const next = if refund { 2 } else if accept { 1 } else { status }
    Contract.ensures(!refund || next == 2, "refund without cancellation")
    Decision { status: next, refund: refund }
}
```

Use validated status IDs from storage. Availability is derived from ownership; no retry can increment a separate counter. Returning a decision rather than calling a payment API lets us try thousands of events without sending money.

## Try whole queues, then every event order

Save `desk.test.tg`. For a group queue, if a party can’t fit, the smaller party behind it may still book. For the final seat, pack Ada’s status and Ben’s status into one number: `3 * ada + ben`. There are nine pairs. Reserve ID 9 for an illegal refund, so a duplicate payment remains observable even when the booking row looks unchanged.

```tg title="desk.test.tg"
import { grant } from "./capacity"
import { decide } from "./desk"

test "a rejected party leaves room for the next one" {
    Property.arrays(41, 200, (xs) => {
        const left = xs |> Array.reduce((free, x) => {
            const size = Math.abs(x) + 1
            const sold = grant(free, size)
            Contract.invariant(sold == 0 || sold == size, "split party")
            free - sold
        }, 12)
        left >= 0 && left <= 12
    })
    assert grant(2, 3) == 0
    assert grant(2, 2) == 2
}

fn step(state: number, action: number): number {
    const ada = Math.floor(state / 3)
    const ben = state % 3
    const first = action < 2
    const own = if first { ada } else { ben }
    const other = if first { ben } else { ada }
    const decision = decide(own, other, action % 2 == 1)
    if decision.refund && own != 1 { 9 }
    else if first { 3 * decision.status + ben }
    else { 3 * ada + decision.status }
}

fn safe(state: number): boolean { state != 4 && state != 9 }

test "a stale cancellation cannot displace the new owner" {
    assert Model.replay(10, 4, 0, step, safe, [0, 1, 2, 1]) == 7
    assert Model.explore(10, 4, 0, step, safe) == 8
}
```

```sh
tangi test desk.test.tg
```

Expect two passing tests. Actions 0 and 1 book and cancel Ada; 2 and 3 do the same for Ben. The replay ends at `3 × 2 + 1 = 7`: Ada is cancelled, Ben is active. Eight safe pairs are reachable. The ninth pair, 4, means two active owners. That is precisely what the arithmetic proof alone cannot exclude.

## Break one promise at a time

1. In `desk.tg` change `cancel && status == 1` to `cancel && status != 0`. A cancelled booking issues another refund. The contract still passes because the new status is 2. The replay reaches 9. Run the exploration assertion first to see the shorter history `[0, 1, 1]`. Restore the guard.
2. Remove `other == 1 ||` from the free-seat calculation. The quantity proof still passes. The explorer now reaches 4 with `[0, 2]`: Ada books, then Ben books. Restore the ownership check.
3. In `capacity.tg` replace the final `else { 0 }` with `else { free }`. The venue never goes negative, but a group is split. The generated queue can trip `split party` and the proof rejects the changed policy. Restore the decline and rerun both commands.

## What still needs a real integration test?

The model serializes actions. In production, read ownership and commit the new booking plus a uniquely keyed refund request in one transaction. Race two actual booking attempts for the last seat. Require exactly one success. Retry the winner’s cancellation, then check for one durable refund request and one available seat. Reuse the same key with the provider if delivery is retried.

A different storage isolation level, a third booking ID or an expired hold changes the problem. Add those facts to the model before claiming coverage. The proof covers the quantity rule, the property tests sample queues, the model covers the stated event orders, and the contracts guard actual calls.
