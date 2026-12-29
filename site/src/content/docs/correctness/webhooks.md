---
title: Replay a payment webhook
description: Find the shortest sequence that queues a second refund after cancellation.
---

A buyer cancels while a card capture is in flight. Your worker sees the capture, queues a refund, then crashes before acknowledging the webhook. The provider sends the capture again. Your tests cover both cancellation orders. Neither delivers the same event twice.

## Decide what the system must remember

Model one payment and one full refund. Events are **cancel** (0), **capture confirmed** (1) and **refund confirmed** (2). The last event is meaningful only after we’ve requested the refund. Repeated notifications refer to the same payment.

| State | What the next worker knows                   |
| ----- | -------------------------------------------- |
| 0     | Waiting for capture                          |
| 1     | Captured, no cancellation                    |
| 2     | Cancelled, still watching for a late capture |
| 3     | One refund queued, awaiting confirmation     |
| 4     | Refund confirmed                             |
| 5     | A second refund was requested — a violation  |

A single “cancelled” flag erases the difference between 2 and 3. That difference decides whether to send money. In a TypeScript handler you might represent these cases as a discriminated union. The explorer uses consecutive integer IDs so it can enumerate all actions without manufacturing provider payloads.

```tg title="payment.test.tg"
fn payment(state: number, event: number): number {
    if event == 0 {
        if state == 0 { 2 } else if state == 1 { 3 } else { state }
    } else if event == 1 {
        if state == 0 { 1 } else if state == 2 { 3 } else { state }
    } else if state == 3 { 4 } else { state }
}

fn atMostOneRefund(state: number): boolean { state != 5 }

test "both cancellation orders settle" {
    assert Model.replay(6, 3, 0, payment, atMostOneRefund, [1, 0, 2]) == 4
    assert Model.replay(6, 3, 0, payment, atMostOneRefund, [0, 1, 2]) == 4
}

test "retries never queue a second refund" {
    assert Model.explore(6, 3, 0, payment, atMostOneRefund) == 5
}
```

```sh
tangi test payment.test.tg
```

Expect both tests to pass. Five reachable states means the four normal milestones and the alternate cancellation order were visited. State 5 must stay unreachable. Notice that an early refund confirmation in state 0 changes nothing. If your provider can legitimately confirm a refund before you record the request, you need a reconciliation state instead.

## Lose the acknowledgement

In the capture branch, immediately before the final `else { state }`, insert `else if state == 3 { 5 }`. This represents a worker issuing a fresh refund while one is already queued. Both hand-written histories still pass. The explorer reports `actions=[0,1,1] state=5`: cancel, late capture, repeated capture. It tries short histories first, so you get a small incident report rather than a log full of unrelated retries.

Remove the bad branch. Keep `assert Model.replay(6, 3, 0, payment, atMostOneRefund, [0, 1, 1, 2]) == 4` in the first test. The final confirmation matters: a worker that simply ignored every event could avoid duplicate refunds without ever completing one.

## Connect the model to the worker

Treat entry into state 3 as the decision to enqueue work. Persist that transition and the outgoing request atomically, reuse a stable refund key on retries and test the provider adapter separately. If two workers can read the same old row, a sequential model alone won’t protect you. Have an integration test race those writes and assert that only one outgoing request survives.

For this finite model, visiting a known state again cannot reveal a new next step. A hidden clock or retry counter would invalidate that reasoning. When the hard part is billions of possible balances rather than a handful of events, [ask a solver about the arithmetic](/correctness/escrow/).
